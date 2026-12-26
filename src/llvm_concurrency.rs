//! Conservative (sound) callgraph reachability on the monomorphized `CheckedModule` for
//! `tzroutine` scope boundaries, cooperative preemption checks, and stack probes (PR36).
//!
//! All sets and maps use `BTreeSet` / `BTreeMap` so analysis output and generated IR remain
//! strictly deterministic across builds and platforms.

use std::collections::{BTreeMap, BTreeSet};

use super::traps::callable;
use super::{Entry, codegen_identity, split};
use crate::check::{
    Builtin, BuiltinInstance, CheckedFunction, CheckedModule, CheckedRecord, DynType, FunctionRef,
    ModuleOrigin, Type, TypedExpr, TypedExprKind,
};
use crate::syntax::BinaryOp;

const MAX_TYPE_DEPTH: usize = 64;

/// Per-program conservative concurrency reachability plan produced from `CheckedModule`.
#[derive(Clone, Debug, Default)]
pub(crate) struct ConcurrencyPlan {
    /// Boundary wrappers (bare symbol names without `@`: `tz_<export>`, `tsuzuri_main`,
    /// `tsuzuri_test_run`, `tsuzuri_bench_sample`) that can conservatively reach a spawning
    /// primitive (or `Parallel.*` on native targets).
    pub(crate) scope_boundaries: BTreeSet<String>,
    /// Whether `module.entry` can conservatively reach a spawning primitive (used by `console_main`
    /// for `@main`'s `@tsuzuri_tz_scope_enter` / `@tsuzuri_tz_boundary_leave`).
    pub(crate) entry_reaches_spawn: bool,
    /// `CheckedFunction` IDs conservatively reachable from any spawned `tzroutine`,
    /// `Routine.scope` child, or `Parallel.*` worker (including host callbacks and exports when a
    /// `tzroutine` can invoke a blocking `HostCall` / `ObjC.call` / `COM` call).
    pub(crate) tzroutine_reachable_ids: BTreeSet<usize>,
    /// `CheckedFunction` IDs needing stack probes: `tzroutine_reachable_ids` union functions
    /// reachable from any boundary that enters a `tzroutine` scope.
    pub(crate) probe_reachable_ids: BTreeSet<usize>,
    /// Whether any function in `tzroutine_reachable_ids` can invoke a non-inline host call.
    pub(crate) tzroutine_calls_host: bool,
}

/// Strips leading `@` and surrounding quotes from an LLVM symbol (`@"tz.fn.M.f.cpu.avx2"` ->
/// `"tz.fn.M.f.cpu.avx2"`).
fn bare_symbol(symbol: &str) -> &str {
    let symbol = symbol.strip_prefix('@').unwrap_or(symbol);
    symbol
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(symbol)
}

/// Extracts the source `function_name` from `"tz.fn.<name>"`, its `@cpu` multiversion copy
/// `"tz.fn.<name>.cpu.<level>"`, or a closure apply adapter `"tz.apply.<name>.<digits>"`
/// (which may dispatch directly into a `@tz.specialized.<id>` clone without referencing
/// `"tz.fn.<name>"`).
fn source_fn_name(bare: &str) -> Option<&str> {
    if let Some(rest) = bare.strip_prefix("tz.fn.") {
        if let Some((prefix, level)) = rest.rsplit_once(".cpu.")
            && !level.is_empty()
            && level
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Some(prefix);
        }
        return Some(rest);
    }
    if let Some(rest) = bare.strip_prefix("tz.apply.")
        && let Some((prefix, count)) = rest.rsplit_once('.')
        && !prefix.is_empty()
        && !count.is_empty()
        && count.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(prefix);
    }
    None
}

fn is_ir_tzroutine_entry(bare: &str) -> bool {
    bare.starts_with("tz.tzroutine.start.")
        || bare == "tz.tzroutine.owned"
        || bare.starts_with("tz.waitgroup.go.")
        || bare == "tz.waitgroup.go"
        || bare.starts_with("tz.parallel.chunk.")
}

fn is_ir_host_callback(bare: &str) -> bool {
    bare.starts_with("tz.callback.") && bare != "tz.callback.after_main"
}

impl ConcurrencyPlan {
    /// Emitted LLVM IR symbols (with leading `@`, matching `definitions`) eligible for
    /// `@tz.preempt.poll()` insertion.
    pub(crate) fn preempt_ir_targets(
        &self,
        ir: &str,
        function_names: &[String],
        all_exports: &BTreeSet<String>,
    ) -> BTreeSet<String> {
        let reachable_names: BTreeSet<&str> = self
            .tzroutine_reachable_ids
            .iter()
            .filter_map(|&id| {
                let name = function_names.get(id).map(String::as_str).unwrap_or("");
                (!name.is_empty()).then_some(name)
            })
            .collect();
        ir_forward_closure(ir, |bare| {
            is_ir_tzroutine_entry(bare)
                || source_fn_name(bare).is_some_and(|name| reachable_names.contains(name))
                || (self.tzroutine_calls_host
                    && (is_ir_host_callback(bare) || all_exports.contains(bare)))
        })
    }

    /// Emitted LLVM IR symbols (with leading `@`) eligible for `with_stack_probes`.
    pub(crate) fn probe_ir_targets(
        &self,
        ir: &str,
        function_names: &[String],
        all_exports: &BTreeSet<String>,
    ) -> BTreeSet<String> {
        let reachable_names: BTreeSet<&str> = self
            .probe_reachable_ids
            .iter()
            .filter_map(|&id| {
                let name = function_names.get(id).map(String::as_str).unwrap_or("");
                (!name.is_empty()).then_some(name)
            })
            .collect();
        ir_forward_closure(ir, |bare| {
            is_ir_tzroutine_entry(bare)
                || self.scope_boundaries.contains(bare)
                || (bare == "main" && self.entry_reaches_spawn)
                || source_fn_name(bare).is_some_and(|name| reachable_names.contains(name))
                || (self.tzroutine_calls_host
                    && (is_ir_host_callback(bare) || all_exports.contains(bare)))
        })
    }

    /// Per-symbol concurrency reachability bitmask (`REACH_SCOPE_BOUNDARY`, `REACH_PREEMPT`,
    /// `REACH_STACK_PROBE`) keyed by bare LLVM symbol name (without `@`) for PB07 codegen-unit
    /// cache invalidation (`src/llvm_split.rs`).
    pub(crate) fn split_reachability_flags(
        &self,
        ir: &str,
        preempt_targets: &BTreeSet<String>,
        probe_targets: &BTreeSet<String>,
        all_exports: &BTreeSet<String>,
        record_preempt: bool,
    ) -> BTreeMap<String, u8> {
        let mut flags = BTreeMap::new();
        for line in ir.lines() {
            let header = line.trim_end();
            if !(header.starts_with("define ") && header.ends_with('{')) {
                continue;
            }
            let Some(call) = callable(header, true) else {
                continue;
            };
            let sym = call.name;
            let bare = bare_symbol(sym);
            let is_source = super::preempt::emitted_from_source(sym);
            let is_export = all_exports.contains(bare);
            let mut bits = 0u8;
            if self.scope_boundaries.contains(bare) || (bare == "main" && self.entry_reaches_spawn)
            {
                bits |= split::REACH_SCOPE_BOUNDARY;
            }
            if record_preempt && is_source && preempt_targets.contains(sym) {
                bits |= split::REACH_PREEMPT;
            }
            if (is_source || is_export || self.scope_boundaries.contains(bare))
                && probe_targets.contains(sym)
            {
                bits |= split::REACH_STACK_PROBE;
            }
            if bits != 0 {
                flags.insert(bare.to_owned(), bits);
            }
        }
        flags
    }
}

/// Forward closure over defined functions in `ir`: follows every direct reference (`@name` or
/// `@"name"`) inside a reached `define` body to another `define` in the module.
fn ir_forward_closure(ir: &str, is_seed: impl Fn(&str) -> bool) -> BTreeSet<String> {
    let lines: Vec<&str> = ir.split_inclusive('\n').collect();
    let mut defs: Vec<(&str, usize, usize)> = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let header = lines[index].trim_end();
        if header.starts_with("define ") && header.ends_with('{') {
            let close = (index + 1..lines.len())
                .find(|&line| lines[line].trim_end() == "}")
                .unwrap_or(lines.len() - 1);
            if let Some(call) = callable(lines[index], true) {
                defs.push((call.name, index, close));
            }
            index = close + 1;
        } else {
            index += 1;
        }
    }
    let sym_to_idx: BTreeMap<&str, usize> = defs
        .iter()
        .enumerate()
        .map(|(i, &(name, _, _))| (name, i))
        .collect();

    let mut reached = vec![false; defs.len()];
    let mut work = Vec::new();
    for (i, &(name, _, _)) in defs.iter().enumerate() {
        if is_seed(bare_symbol(name)) {
            reached[i] = true;
            work.push(i);
        }
    }

    while let Some(i) = work.pop() {
        let (_, header, close) = defs[i];
        for &line in &lines[header + 1..close] {
            let body = line.trim_start();
            if body.starts_with(';') {
                continue;
            }
            scan_defined_symbols(body, &sym_to_idx, |target| {
                if !reached[target] {
                    reached[target] = true;
                    work.push(target);
                }
            });
        }
    }

    defs.iter()
        .enumerate()
        .filter(|&(i, _)| reached[i])
        .map(|(_, &(name, _, _))| name.to_owned())
        .collect()
}

/// Visits every `@name` / `@"name"` symbol token in `line` (outside string literals and `;`
/// comments) that matches a defined function in `sym_to_idx`.
fn scan_defined_symbols(
    line: &str,
    sym_to_idx: &BTreeMap<&str, usize>,
    mut visit: impl FnMut(usize),
) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        match bytes[i] {
            b';' => break,
            b'"' => {
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            b'@' => {
                let start = i;
                i += 1;
                if i < len && bytes[i] == b'"' {
                    i += 1;
                    while i < len {
                        if bytes[i] == b'\\' {
                            i += 2;
                        } else if bytes[i] == b'"' {
                            i += 1;
                            break;
                        } else {
                            i += 1;
                        }
                    }
                } else {
                    while i < len
                        && (bytes[i].is_ascii_alphanumeric()
                            || matches!(bytes[i], b'_' | b'.' | b'$' | b'-'))
                    {
                        i += 1;
                    }
                }
                if i > start + 1
                    && let Some(&target) = sym_to_idx.get(&line[start..i])
                {
                    visit(target);
                }
            }
            _ => i += 1,
        }
    }
}

/// Normalizes a type for callable signature matching: erases parameter conventions (`codegen_identity`),
/// strips `pure` on function types (a `pure` function value can flow to an impure function type),
/// and normalizes `dyn` types to their `vtable_key()`.
fn normalize_callable_inner(ty: &Type) -> Type {
    fn erase(ty: &mut Type) {
        match ty {
            Type::Function(parameters, result) => {
                let params = std::sync::Arc::make_mut(parameters);
                params.types.iter_mut().for_each(erase);
                let res = std::sync::Arc::make_mut(result);
                erase(res);
                let types = std::mem::take(&mut params.types);
                let result = std::mem::replace(res, Type::Unit);
                *ty = Type::function(types, result);
            }
            Type::Dyn(dyn_ty) => {
                let key = dyn_ty.vtable_key();
                **dyn_ty = key;
            }
            Type::Record(_, arguments) | Type::Union(_, arguments) => {
                arguments.iter_mut().for_each(erase);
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
            | Type::Handle(..) => {}
        }
    }
    let mut ty = codegen_identity(ty);
    erase(&mut ty);
    ty
}

/// Extracts the canonical callable signature key of `ty`, unwrapping references, `FnPtr`,
/// `Owned.Function<A, B>`, and `ObjC.Block<F>`.
pub(crate) fn canonical_callable_type(ty: &Type, module: &CheckedModule) -> Option<Type> {
    let mut current = ty;
    let mut depth = 0;
    while depth < MAX_TYPE_DEPTH {
        depth += 1;
        match current {
            Type::Reference(inner, _) => current = inner,
            Type::FnPtr(inner) => current = inner,
            Type::Function(..) | Type::Once(_) => return Some(normalize_callable_inner(current)),
            Type::Record(id, args) => {
                let record = &module.records[*id];
                if record.origin == ModuleOrigin::Std && record.name == "Owned.Function" {
                    if let [param, result] = &args[..] {
                        let fn_ty = Type::function(vec![param.clone()], result.clone());
                        return Some(normalize_callable_inner(&fn_ty));
                    }
                    return None;
                }
                if record.origin == ModuleOrigin::Std
                    && record.name == "ObjC.Block"
                    && let [inner] = &args[..]
                {
                    current = inner;
                    continue;
                }
                return None;
            }
            _ => return None,
        }
    }
    None
}

/// All suffix callable keys under which a function value of type `ty` may be called after zero or
/// more partial applications (including curried return functions).
fn callable_suffix_keys(ty: &Type, module: &CheckedModule) -> Vec<Type> {
    let mut keys = Vec::new();
    let mut current = canonical_callable_type(ty, module);
    let mut depth = 0;
    while let Some(key) = current
        && depth < MAX_TYPE_DEPTH
    {
        depth += 1;
        match &key {
            Type::Function(parameters, result) => {
                if parameters.types.is_empty() {
                    keys.push(key.clone());
                } else {
                    for start in 0..parameters.types.len() {
                        let suffix =
                            Type::function(parameters.types[start..].to_vec(), (**result).clone());
                        keys.push(normalize_callable_inner(&suffix));
                    }
                }
                current = canonical_callable_type(result, module);
            }
            Type::Once(_) => {
                keys.push(key);
                break;
            }
            _ => break,
        }
    }
    keys
}

/// Callable keys invoked when `arity` arguments are applied sequentially to a callable of type
/// `ty`, covering intermediate returned closures along curried applications.
fn callable_applied_keys(ty: &Type, mut arity: usize, module: &CheckedModule) -> Vec<Type> {
    let mut keys = Vec::new();
    let mut current = canonical_callable_type(ty, module);
    let mut depth = 0;
    while let Some(key) = current
        && depth < MAX_TYPE_DEPTH
    {
        depth += 1;
        match &key {
            Type::Function(parameters, result) => {
                if parameters.types.is_empty() {
                    keys.push(key.clone());
                    break;
                }
                let take = if arity == 0 {
                    1
                } else {
                    arity.min(parameters.types.len())
                };
                for start in 0..take {
                    let suffix =
                        Type::function(parameters.types[start..].to_vec(), (**result).clone());
                    keys.push(normalize_callable_inner(&suffix));
                }
                if arity > parameters.types.len() {
                    arity -= parameters.types.len();
                    current = canonical_callable_type(result, module);
                } else {
                    break;
                }
            }
            Type::Once(_) => {
                keys.push(key);
                break;
            }
            _ => break,
        }
    }
    keys
}

fn is_non_inline_host_call(import: &crate::check::HostImport) -> bool {
    !import.lowers_inline() || import.objc.is_some() || import.com.is_some()
}

fn is_interior_mutable_drop_container(record: &CheckedRecord) -> bool {
    record.origin == ModuleOrigin::Std
        && matches!(
            record.name.as_str(),
            "Mutex.Mutex"
                | "RwMutex.RwMutex"
                | "SyncMap.SyncMap"
                | "OnceValue.OnceValue"
                | "Channel.Channel"
                | "DataChannel.Sender"
                | "DataChannel.Receiver"
                | "SendOnly.SendOnly"
                | "ReceiveOnly.ReceiveOnly"
                | "Anchor.Anchor"
                | "Anchor.Shared"
        )
}

fn is_host_call_function(module: &CheckedModule, id: usize) -> bool {
    matches!(
        &module.functions[id].body.kind,
        TypedExprKind::HostCall(import, _) if is_non_inline_host_call(import)
    )
}

/// Synchronous higher-order builtins that invoke their callback argument(s) strictly locally
/// without storing, sending, or returning them for another unrelated call site.
fn is_sync_higher_order_builtin(builtin: Builtin) -> bool {
    matches!(
        builtin,
        Builtin::RoutineWithLockedThread
            | Builtin::ObjcWithAutoreleasePool
            | Builtin::MutexWith
            | Builtin::RwMutexWithRead
            | Builtin::RwMutexWithWrite
            | Builtin::OnceValueGet
            | Builtin::CondWaitWith
            | Builtin::AnchorRead
            | Builtin::AnchorReadShared
            | Builtin::AnchorUpdate
            | Builtin::BumpArenaInitSlice
            | Builtin::FixedArrayInit
            | Builtin::DomainRun
            | Builtin::RcNewCyclic
            | Builtin::ArcNewCyclic
            | Builtin::MainThreadPost
            | Builtin::MainThreadAfter
            | Builtin::OwnedCall
            | Builtin::ObjcCallBlock
            | Builtin::ArrayUpdate
            | Builtin::ArraySortBy
            | Builtin::ArraySortWith
            | Builtin::ListMap
            | Builtin::ListMapRef
            | Builtin::ListFoldRef
    )
}

/// Returns the vtable key targeted by a `DynDispatch` entry function's first parameter.
pub(crate) fn dyn_dispatch_vtable_key(function: &CheckedFunction) -> Option<DynType> {
    function.signature.parameters.first().and_then(|ty| {
        let mut inner = ty;
        while let Type::Reference(next, _) = inner {
            inner = next;
        }
        match inner {
            Type::Dyn(dyn_ty) => Some(dyn_ty.vtable_key()),
            _ => None,
        }
    })
}

struct GraphBuilder<'a> {
    module: &'a CheckedModule,
    reachable: &'a BTreeSet<usize>,
    identity_drops: BTreeMap<Type, usize>,
    /// Vtable key -> concrete types emitted for that `dyn` key (used for `Drop` through `dyn`).
    vtable_types: BTreeMap<DynType, Vec<Type>>,
    /// Vtable key -> slot-function lists for every active vtable of that `dyn` key.
    vtable_slots: BTreeMap<DynType, Vec<&'a [usize]>>,

    direct_edges: Vec<BTreeSet<usize>>,
    indirect_calls: Vec<BTreeSet<Type>>,
    indirect_spawns: Vec<BTreeSet<Type>>,
    direct_spawn_entries: BTreeSet<usize>,
    direct_spawns: Vec<bool>,
    direct_parallel: Vec<bool>,
    has_host_call: Vec<bool>,
    escaped_by_key: BTreeMap<Type, BTreeSet<usize>>,
    escaped_capture_drops: BTreeMap<Type, BTreeSet<usize>>,
    escaped_capture_callables: BTreeMap<Type, BTreeSet<Type>>,
    escaped_capture_host_call: BTreeSet<Type>,
    dropped_callable_keys: Vec<BTreeSet<Type>>,
    anchor_drop_fns: BTreeSet<usize>,
    anchor_drop_callables: BTreeSet<Type>,
    anchor_has_host_call: bool,
    calls_anchor_release: Vec<bool>,
    host_callbacks: BTreeSet<usize>,
}

impl<'a> GraphBuilder<'a> {
    fn new(
        module: &'a CheckedModule,
        reachable: &'a BTreeSet<usize>,
        reached_vtables: Option<&BTreeSet<(DynType, Type)>>,
    ) -> Self {
        let count = module.functions.len();
        let mut identity_drops = BTreeMap::new();
        for (ty, &drop_id) in &module.user_drops {
            if reachable.contains(&drop_id) {
                identity_drops
                    .entry(codegen_identity(ty))
                    .or_insert(drop_id);
            }
        }
        let mut vtable_types: BTreeMap<DynType, Vec<Type>> = BTreeMap::new();
        let mut vtable_slots: BTreeMap<DynType, Vec<&'a [usize]>> = BTreeMap::new();
        for ((key, ty), slots) in &module.vtables {
            if !slots.iter().all(|id| reachable.contains(id)) {
                continue;
            }
            let id_ty = codegen_identity(ty);
            if let Some(reached) = reached_vtables
                && !reached.contains(&(key.clone(), id_ty.clone()))
            {
                continue;
            }
            vtable_types.entry(key.clone()).or_default().push(id_ty);
            vtable_slots
                .entry(key.clone())
                .or_default()
                .push(slots.as_slice());
        }
        let mut host_callbacks: BTreeSet<usize> = module
            .objc
            .exported_implementations()
            .into_iter()
            .filter(|id| reachable.contains(id))
            .collect();
        // Keep deterministic ordering in case exported_implementations had duplicates.
        host_callbacks.retain(|&id| id < count);

        Self {
            module,
            reachable,
            identity_drops,
            vtable_types,
            vtable_slots,
            direct_edges: vec![BTreeSet::new(); count],
            indirect_calls: vec![BTreeSet::new(); count],
            indirect_spawns: vec![BTreeSet::new(); count],
            direct_spawn_entries: BTreeSet::new(),
            direct_spawns: vec![false; count],
            direct_parallel: vec![false; count],
            has_host_call: vec![false; count],
            escaped_by_key: BTreeMap::new(),
            escaped_capture_drops: BTreeMap::new(),
            escaped_capture_callables: BTreeMap::new(),
            escaped_capture_host_call: BTreeSet::new(),
            dropped_callable_keys: vec![BTreeSet::new(); count],
            anchor_drop_fns: BTreeSet::new(),
            anchor_drop_callables: BTreeSet::new(),
            anchor_has_host_call: false,
            calls_anchor_release: vec![false; count],
            host_callbacks,
        }
    }

    fn alloc_virtual_node(&mut self) -> usize {
        let id = self.direct_edges.len();
        self.direct_edges.push(BTreeSet::new());
        self.indirect_calls.push(BTreeSet::new());
        self.indirect_spawns.push(BTreeSet::new());
        self.direct_spawns.push(false);
        self.direct_parallel.push(false);
        self.has_host_call.push(false);
        self.dropped_callable_keys.push(BTreeSet::new());
        self.calls_anchor_release.push(false);
        id
    }

    fn is_active_node(&self, id: usize) -> bool {
        id >= self.module.functions.len() || self.reachable.contains(&id)
    }

    fn all_active_nodes(&self) -> impl Iterator<Item = usize> + '_ {
        self.reachable
            .iter()
            .copied()
            .chain(self.module.functions.len()..self.direct_edges.len())
    }

    fn build(&mut self) {
        for &id in self.reachable {
            self.analyze_function(id);
        }
        // `llvm_io::entry` invokes `main`'s returned `IO.IO` thunk (`work: unit -> T`) inside
        // `@tsuzuri_main`, so `entry_id` implicitly calls `work` before `@tsuzuri_main` returns.
        if super::io_entry(self.module)
            && let Some(entry_id) = self.module.entry
            && self.reachable.contains(&entry_id)
            && let Type::Record(_, arguments) = &self.module.functions[entry_id].signature.result
            && let [payload] = &arguments[..]
        {
            let work_ty = Type::function(vec![Type::Unit], payload.clone());
            self.indirect_calls[entry_id].extend(callable_applied_keys(&work_ty, 1, self.module));
        }
    }

    fn analyze_function(&mut self, id: usize) {
        let function = &self.module.functions[id];

        // 1. Collect drop edges for every type owned/held by this function (signature, locals,
        //    subexpressions, and SelectWait dropped items).
        let mut drop_types = Vec::new();
        for ty in &function.signature.parameters {
            drop_types.push(ty.clone());
        }
        drop_types.push(function.signature.result.clone());
        collect_expr_types(&function.body, &mut drop_types);
        let mut drop_fns = BTreeSet::new();
        let mut callable_drops = BTreeSet::new();
        let mut foreign_release = false;
        self.collect_type_drops(
            &drop_types,
            &mut drop_fns,
            &mut callable_drops,
            &mut foreign_release,
        );
        self.direct_edges[id].extend(drop_fns);
        self.dropped_callable_keys[id].extend(callable_drops);
        if foreign_release {
            self.has_host_call[id] = true;
        }

        // 2. DynDispatch body: connect to all matching vtable slot implementations.
        if let TypedExprKind::DynDispatch { slot, slots } = function.body.kind {
            self.add_dyn_dispatch_edges(id, function, slot as usize, slots as usize);
            return;
        }

        // 3. Walk the expression tree.
        let mut local_known = BTreeMap::new();
        self.visit_expr(id, &function.body, &mut local_known, true);
    }

    fn add_dyn_dispatch_edges(
        &mut self,
        id: usize,
        function: &CheckedFunction,
        slot: usize,
        expected_slots: usize,
    ) {
        if let Some(key) = dyn_dispatch_vtable_key(function)
            && let Some(tables) = self.vtable_slots.get(&key)
        {
            for table in tables {
                if let Some(&target) = table.get(slot) {
                    self.direct_edges[id].insert(target);
                }
            }
            return;
        }
        // Conservative fallback if the receiver type was not a direct `dyn` type.
        for tables in self.vtable_slots.values() {
            for table in tables {
                if table.len() == expected_slots
                    && let Some(&target) = table.get(slot)
                {
                    self.direct_edges[id].insert(target);
                }
            }
        }
    }

    fn collect_type_drops(
        &self,
        roots: &[Type],
        drop_fns: &mut BTreeSet<usize>,
        callable_drops: &mut BTreeSet<Type>,
        foreign_release: &mut bool,
    ) {
        let types = self.module.types();
        let mut seen_full = BTreeSet::new();
        let mut seen_im = BTreeSet::new();
        let mut pending: Vec<(Type, bool)> = roots.iter().cloned().map(|t| (t, false)).collect();
        while let Some((ty, only_interior_mut)) = pending.pop() {
            let norm = codegen_identity(&ty);
            if only_interior_mut {
                if seen_full.contains(&norm) || !seen_im.insert(norm.clone()) {
                    continue;
                }
            } else if !seen_full.insert(norm.clone()) {
                continue;
            }
            if !only_interior_mut
                && !matches!(norm, Type::Reference(..))
                && let Some(key) = canonical_callable_type(&norm, self.module)
            {
                callable_drops.insert(key);
            }
            match &norm {
                Type::Record(rec_id, args) => {
                    let record = &self.module.records[*rec_id];
                    let next_im = only_interior_mut && !is_interior_mutable_drop_container(record);
                    if !next_im {
                        if let Some(&drop_id) = self.identity_drops.get(&norm) {
                            drop_fns.insert(drop_id);
                        }
                        if norm.is_objc_block(&types) {
                            *foreign_release = true;
                        }
                    }
                    // Visit both type arguments (phantom handle containers like `Channel<T>`,
                    // `Arc<T>`, `Mutex<T>`, `Owned.Function<A, B>`) and concrete fields.
                    for arg in args {
                        pending.push((arg.clone(), next_im));
                    }
                    for field in types.record_fields(*rec_id, args) {
                        pending.push((field, next_im));
                    }
                }
                Type::Union(union_id, args) => {
                    if !only_interior_mut && let Some(&drop_id) = self.identity_drops.get(&norm) {
                        drop_fns.insert(drop_id);
                    }
                    for arg in args {
                        pending.push((arg.clone(), only_interior_mut));
                    }
                    for payload in types.union_payloads(*union_id, args).into_iter().flatten() {
                        pending.push((payload, only_interior_mut));
                    }
                }
                Type::Dyn(dyn_ty) => {
                    if let Some(concrete) = self.vtable_types.get(&dyn_ty.vtable_key()) {
                        for item in concrete {
                            pending.push((item.clone(), only_interior_mut));
                        }
                    }
                }
                Type::Array(inner)
                | Type::ArrayView(inner)
                | Type::List(inner)
                | Type::Vec(inner)
                | Type::FixedArray(inner, _)
                | Type::Shared(inner, _) => {
                    pending.push(((**inner).clone(), only_interior_mut));
                }
                Type::Tuple(elements) => {
                    for elem in elements {
                        pending.push((elem.clone(), only_interior_mut));
                    }
                }
                // Exclusive borrows (`ref mut T`) can drop elements in place (`Vec.clear_mut`,
                // overwrites). Shared borrows (`ref T`) cannot mutate plain fields but can reach
                // interior-mutable containers (`Mutex`, `RwMutex`, `SyncMap`, `Anchor`, etc.).
                Type::Reference(inner, mutable) => {
                    pending.push(((**inner).clone(), !*mutable));
                }
                // Implicit COM `IUnknown::Release` and Objective-C `objc_release` (`dealloc`)
                // can invoke registered foreign/Tsuzuri callbacks.
                Type::Handle(_, kind)
                    if !only_interior_mut && (kind.objc() || kind.interface()) =>
                {
                    *foreign_release = true;
                }
                _ => {}
            }
        }
    }

    /// Collects all `Type::Function` callable keys nested inside a `Seq.Seq<T>` record (e.g.
    /// `step: Maybe<unit -> (Seq<'a> * Maybe<'a>)>`).
    fn collect_seq_callable_keys(&self, ty: &Type, out: &mut BTreeSet<Type>) {
        let mut current = ty;
        while let Type::Reference(inner, _) = current {
            current = inner;
        }
        let types = self.module.types();
        let mut seen = BTreeSet::new();
        let mut pending = vec![(current.clone(), 0usize)];
        while let Some((item, depth)) = pending.pop() {
            if depth > 8 || !seen.insert(item.clone()) {
                continue;
            }
            match &item {
                Type::Function(..) => {
                    if let Some(key) = canonical_callable_type(&item, self.module) {
                        out.insert(key);
                    }
                }
                Type::Record(id, args) => {
                    for field in types.record_fields(*id, args) {
                        pending.push((field, depth + 1));
                    }
                }
                Type::Union(id, args) => {
                    for payload in types.union_payloads(*id, args).into_iter().flatten() {
                        pending.push((payload, depth + 1));
                    }
                }
                Type::Tuple(elems) => {
                    for elem in elems {
                        pending.push((elem.clone(), depth + 1));
                    }
                }
                _ => {}
            }
        }
    }

    fn escape_function(&mut self, target_id: usize, exposed_ty: &Type, extra_captures: &[Type]) {
        if target_id >= self.module.functions.len() {
            return;
        }
        let keys = callable_suffix_keys(exposed_ty, self.module);
        if keys.is_empty() {
            return;
        }
        let target = &self.module.functions[target_id];
        let mut capture_types: Vec<Type> = target
            .signature
            .parameters
            .iter()
            .take(target.capture_count)
            .cloned()
            .collect();
        capture_types.extend_from_slice(extra_captures);
        let mut drop_fns = BTreeSet::new();
        let mut nested_callables = BTreeSet::new();
        let mut foreign_release = false;
        if !capture_types.is_empty() {
            self.collect_type_drops(
                &capture_types,
                &mut drop_fns,
                &mut nested_callables,
                &mut foreign_release,
            );
        }
        for key in keys {
            self.escaped_by_key
                .entry(key.clone())
                .or_default()
                .insert(target_id);
            if !drop_fns.is_empty() {
                self.escaped_capture_drops
                    .entry(key.clone())
                    .or_default()
                    .extend(drop_fns.iter().copied());
            }
            if !nested_callables.is_empty() {
                self.escaped_capture_callables
                    .entry(key.clone())
                    .or_default()
                    .extend(nested_callables.iter().cloned());
            }
            if foreign_release {
                self.escaped_capture_host_call.insert(key);
            }
        }
    }

    /// Resolves `expr` to a statically known target `CheckedFunction` id if it is a direct user
    /// function, closure, `Owned.function(...)` wrapper around one, or immutable local alias.
    fn resolve_known_fn(
        &self,
        expr: &TypedExpr,
        local_known: &BTreeMap<usize, usize>,
    ) -> Option<usize> {
        let mut current = expr;
        for _ in 0..MAX_TYPE_DEPTH {
            match &current.kind {
                TypedExprKind::Cast(inner)
                | TypedExprKind::Borrow(inner, false)
                | TypedExprKind::BorrowOperand(inner)
                | TypedExprKind::Dereference(inner) => current = inner,
                TypedExprKind::Function(FunctionRef::User(id)) | TypedExprKind::Closure(id, _) => {
                    return Some(*id);
                }
                TypedExprKind::Local(local_id) => return local_known.get(local_id).copied(),
                TypedExprKind::Call(callee, args)
                    if args.len() == 1
                        && matches!(
                            &callee.kind,
                            TypedExprKind::Function(FunctionRef::Builtin(instance))
                                if instance.builtin == Builtin::OwnedFunction
                        ) =>
                {
                    current = &args[0];
                }
                TypedExprKind::Binary(BinaryOp::Pipe, arg, callee)
                    if matches!(
                        &callee.kind,
                        TypedExprKind::Function(FunctionRef::Builtin(instance))
                            if instance.builtin == Builtin::OwnedFunction
                    ) =>
                {
                    current = arg;
                }
                _ => return None,
            }
        }
        None
    }

    /// Visits a callable argument directly consumed by a builtin or `RoutineGo` / `NewArray` /
    /// `NewList` / `Parallel`. If statically known, records a direct call (and spawn entry when
    /// `is_spawn` is true) without polluting `escaped_by_key`; otherwise falls back to indirect
    /// type-compatible resolution.
    fn visit_direct_callable(
        &mut self,
        caller: usize,
        arg: &TypedExpr,
        local_known: &mut BTreeMap<usize, usize>,
        is_spawn: bool,
    ) {
        let mut current = arg;
        for _ in 0..MAX_TYPE_DEPTH {
            match &current.kind {
                TypedExprKind::Cast(inner)
                | TypedExprKind::Borrow(inner, false)
                | TypedExprKind::BorrowOperand(inner)
                | TypedExprKind::Dereference(inner) => current = inner,
                TypedExprKind::Call(callee, inner_args)
                    if inner_args.len() == 1
                        && matches!(
                            &callee.kind,
                            TypedExprKind::Function(FunctionRef::Builtin(instance))
                                if instance.builtin == Builtin::OwnedFunction
                        ) =>
                {
                    current = &inner_args[0];
                }
                TypedExprKind::Binary(BinaryOp::Pipe, inner_arg, callee)
                    if matches!(
                        &callee.kind,
                        TypedExprKind::Function(FunctionRef::Builtin(instance))
                            if instance.builtin == Builtin::OwnedFunction
                    ) =>
                {
                    current = inner_arg;
                }
                _ => break,
            }
        }
        match &current.kind {
            TypedExprKind::Function(FunctionRef::User(target_id)) => {
                self.record_direct_callable_target(caller, *target_id, is_spawn);
            }
            TypedExprKind::Closure(target_id, captures) => {
                for capture in captures {
                    self.visit_expr(caller, capture, local_known, true);
                }
                self.record_direct_callable_target(caller, *target_id, is_spawn);
            }
            TypedExprKind::Local(local_id) if local_known.contains_key(local_id) => {
                let target_id = local_known[local_id];
                self.record_direct_callable_target(caller, target_id, is_spawn);
            }
            _ => {
                self.visit_expr(caller, arg, local_known, true);
                for key in callable_suffix_keys(&arg.ty, self.module) {
                    self.indirect_calls[caller].insert(key.clone());
                    if is_spawn {
                        self.indirect_spawns[caller].insert(key);
                    }
                }
            }
        }
    }

    fn record_direct_callable_target(&mut self, caller: usize, target_id: usize, is_spawn: bool) {
        self.direct_edges[caller].insert(target_id);
        if is_spawn {
            self.direct_spawn_entries.insert(target_id);
        }
        // If the outer callback takes fewer formal parameters than the higher-order builtin
        // supplies and returns a curried closure, the builtin invokes that returned closure with
        // the remaining arguments.
        let sig_result = &self.module.functions[target_id].signature.result;
        for key in callable_suffix_keys(sig_result, self.module) {
            self.indirect_calls[caller].insert(key.clone());
            if is_spawn {
                self.indirect_spawns[caller].insert(key);
            }
        }
    }

    fn record_anchor_builtin(&mut self, caller: usize, instance: &BuiltinInstance) {
        match instance.builtin {
            Builtin::AnchorCreate | Builtin::AnchorCreateShared => {
                if let Some(value_ty) = instance.types.first() {
                    let mut drop_fns = BTreeSet::new();
                    let mut callable_drops = BTreeSet::new();
                    let mut foreign_release = false;
                    self.collect_type_drops(
                        std::slice::from_ref(value_ty),
                        &mut drop_fns,
                        &mut callable_drops,
                        &mut foreign_release,
                    );
                    self.anchor_drop_fns.extend(drop_fns);
                    self.anchor_drop_callables.extend(callable_drops);
                    if foreign_release {
                        self.anchor_has_host_call = true;
                    }
                }
            }
            Builtin::AnchorRelease | Builtin::AnchorReleaseShared => {
                self.calls_anchor_release[caller] = true;
            }
            Builtin::AnchorRead | Builtin::AnchorReadShared | Builtin::AnchorUpdate => {
                if let Some(value_ty) = instance.types.first() {
                    let mut drop_fns = BTreeSet::new();
                    let mut callable_drops = BTreeSet::new();
                    let mut foreign_release = false;
                    self.collect_type_drops(
                        std::slice::from_ref(value_ty),
                        &mut drop_fns,
                        &mut callable_drops,
                        &mut foreign_release,
                    );
                    self.direct_edges[caller].extend(drop_fns);
                    self.dropped_callable_keys[caller].extend(callable_drops);
                    if foreign_release {
                        self.has_host_call[caller] = true;
                    }
                }
            }
            _ => {}
        }
    }

    fn apply_builtin_effects(
        &mut self,
        node: usize,
        instance: &BuiltinInstance,
        builtin_ty: &Type,
    ) {
        let builtin = instance.builtin;
        if builtin.spawns() {
            self.direct_spawns[node] = true;
        }
        if builtin.is_parallel() && !builtin.is_scope() {
            self.direct_parallel[node] = true;
        }
        if matches!(
            builtin,
            Builtin::ObjcCallBlock | Builtin::ComCreate | Builtin::ComCast | Builtin::ComClone
        ) {
            self.has_host_call[node] = true;
        }
        self.record_anchor_builtin(node, instance);
        let is_spawning = matches!(
            builtin,
            Builtin::RoutineGo
                | Builtin::WaitGroupGo
                | Builtin::TimeAfterFunc
                | Builtin::ContextAfterFunc
        ) || builtin.is_parallel();
        if let Type::Function(parameters, _) = builtin_ty {
            if is_spawning || is_sync_higher_order_builtin(builtin) {
                for param in &parameters.types {
                    for key in callable_suffix_keys(param, self.module) {
                        self.indirect_calls[node].insert(key.clone());
                        if is_spawning {
                            self.indirect_spawns[node].insert(key);
                        }
                    }
                }
            }
            if builtin == Builtin::SeqNext {
                for param in &parameters.types {
                    let mut seq_keys = BTreeSet::new();
                    self.collect_seq_callable_keys(param, &mut seq_keys);
                    self.indirect_calls[node].extend(seq_keys);
                }
            }
            if builtin == Builtin::SeqState {
                self.escape_sequence_state(builtin_ty);
            }
        }
    }

    /// Models the compiler-generated `@tz.seq.apply.<key>` and `@tz.seq.drop.<key>` helpers
    /// created by `Seq.__state` (GB04): they are stored in the sequence's `unit -> (Seq<'a> *
    /// Maybe<'a>)` step field, invoke `step`, and drop `(step, env, state)` on completion or
    /// early release.
    fn escape_sequence_state(&mut self, builtin_ty: &Type) {
        let Type::Function(parameters, _) = builtin_ty else {
            return;
        };
        let Some(step_ty) = parameters.types.first() else {
            return;
        };
        let sequence_ty = builtin_ty.after_arguments(3);
        let Type::Record(seq_id, seq_args) = &sequence_ty else {
            return;
        };
        let seq_fields = self.module.types().record_fields(*seq_id, seq_args);
        let Some(head_ty) = seq_fields.first() else {
            return;
        };
        let callback_ty = Type::function(
            vec![Type::Unit],
            Type::Tuple(vec![sequence_ty.clone(), head_ty.clone()]),
        );
        let keys = callable_suffix_keys(&callback_ty, self.module);
        if keys.is_empty() {
            return;
        }
        let vid = self.alloc_virtual_node();
        self.indirect_calls[vid].extend(callable_suffix_keys(step_ty, self.module));
        let mut drop_fns = BTreeSet::new();
        let mut nested_callables = BTreeSet::new();
        let mut foreign_release = false;
        self.collect_type_drops(
            &parameters.types,
            &mut drop_fns,
            &mut nested_callables,
            &mut foreign_release,
        );
        self.direct_edges[vid].extend(drop_fns.iter().copied());
        self.dropped_callable_keys[vid].extend(nested_callables.iter().cloned());
        if foreign_release {
            self.has_host_call[vid] = true;
        }
        for key in keys {
            self.escaped_by_key
                .entry(key.clone())
                .or_default()
                .insert(vid);
            if !drop_fns.is_empty() {
                self.escaped_capture_drops
                    .entry(key.clone())
                    .or_default()
                    .extend(drop_fns.iter().copied());
            }
            if !nested_callables.is_empty() {
                self.escaped_capture_callables
                    .entry(key.clone())
                    .or_default()
                    .extend(nested_callables.iter().cloned());
            }
            if foreign_release {
                self.escaped_capture_host_call.insert(key);
            }
        }
    }

    /// Registers a first-class or partially-applied builtin value as a virtual escaped node under
    /// every suffix key of `exposed_ty`, so indirect call sites anywhere in the program (even in
    /// another export after storing the builtin in an Anchor/record) observe its invocation effects.
    fn escape_builtin(
        &mut self,
        caller: usize,
        instance: &BuiltinInstance,
        builtin_ty: &Type,
        exposed_ty: &Type,
        extra_captures: &[Type],
    ) {
        let keys = callable_suffix_keys(exposed_ty, self.module);
        if keys.is_empty() {
            self.apply_builtin_effects(caller, instance, builtin_ty);
            return;
        }
        let vid = self.alloc_virtual_node();
        self.apply_builtin_effects(vid, instance, builtin_ty);
        let mut drop_fns = BTreeSet::new();
        let mut nested_callables = BTreeSet::new();
        let mut foreign_release = false;
        if !extra_captures.is_empty() {
            self.collect_type_drops(
                extra_captures,
                &mut drop_fns,
                &mut nested_callables,
                &mut foreign_release,
            );
        }
        for key in keys {
            self.escaped_by_key
                .entry(key.clone())
                .or_default()
                .insert(vid);
            if !drop_fns.is_empty() {
                self.escaped_capture_drops
                    .entry(key.clone())
                    .or_default()
                    .extend(drop_fns.iter().copied());
            }
            if !nested_callables.is_empty() {
                self.escaped_capture_callables
                    .entry(key.clone())
                    .or_default()
                    .extend(nested_callables.iter().cloned());
            }
            if foreign_release {
                self.escaped_capture_host_call.insert(key);
            }
        }
    }

    fn visit_builtin_value(&mut self, caller: usize, instance: &BuiltinInstance, ty: &Type) {
        self.escape_builtin(caller, instance, ty, ty, &[]);
    }

    fn visit_call(
        &mut self,
        caller: usize,
        call_ty: &Type,
        callee: &TypedExpr,
        args: &[&TypedExpr],
        local_known: &mut BTreeMap<usize, usize>,
        escaping_result: bool,
    ) {
        let mut unwrapped = callee;
        while let TypedExprKind::Cast(inner)
        | TypedExprKind::Borrow(inner, false)
        | TypedExprKind::BorrowOperand(inner)
        | TypedExprKind::Dereference(inner) = &unwrapped.kind
        {
            unwrapped = inner;
        }

        match &unwrapped.kind {
            TypedExprKind::Function(FunctionRef::User(target_id)) => {
                let target_id = *target_id;
                let param_count = self.module.functions[target_id].signature.parameters.len();
                let target_is_host = is_host_call_function(self.module, target_id);
                if args.len() >= param_count {
                    self.direct_edges[caller].insert(target_id);
                    if args.len() > param_count {
                        self.indirect_calls[caller].extend(callable_applied_keys(
                            &self.module.functions[target_id].signature.result,
                            args.len() - param_count,
                            self.module,
                        ));
                    }
                    for &arg in args {
                        if target_is_host && canonical_callable_type(&arg.ty, self.module).is_some()
                        {
                            if let Some(cb_id) = self.resolve_known_fn(arg, local_known) {
                                self.host_callbacks.insert(cb_id);
                            } else {
                                self.indirect_calls[caller]
                                    .extend(callable_suffix_keys(&arg.ty, self.module));
                            }
                        }
                        self.visit_expr(caller, arg, local_known, true);
                    }
                } else {
                    let arg_types: Vec<Type> = args.iter().map(|a| a.ty.clone()).collect();
                    if escaping_result {
                        self.escape_function(target_id, call_ty, &arg_types);
                    }
                    for &arg in args {
                        self.visit_expr(caller, arg, local_known, true);
                    }
                }
            }
            TypedExprKind::Closure(target_id, captures) => {
                let target_id = *target_id;
                for capture in captures {
                    self.visit_expr(caller, capture, local_known, true);
                }
                let remaining = self.module.functions[target_id]
                    .signature
                    .parameters
                    .len()
                    .saturating_sub(captures.len());
                if args.len() >= remaining {
                    self.direct_edges[caller].insert(target_id);
                    if args.len() > remaining {
                        self.indirect_calls[caller].extend(callable_applied_keys(
                            &self.module.functions[target_id].signature.result,
                            args.len() - remaining,
                            self.module,
                        ));
                    }
                } else if escaping_result {
                    let arg_types: Vec<Type> = args.iter().map(|a| a.ty.clone()).collect();
                    self.escape_function(target_id, call_ty, &arg_types);
                }
                for &arg in args {
                    self.visit_expr(caller, arg, local_known, true);
                }
            }
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                let builtin = instance.builtin;
                let builtin_arity = match &unwrapped.ty {
                    Type::Function(parameters, _) => parameters.types.len(),
                    _ => 0,
                };
                if builtin_arity > 0 && args.len() < builtin_arity {
                    let arg_types: Vec<Type> = args.iter().map(|a| a.ty.clone()).collect();
                    if escaping_result {
                        self.escape_builtin(caller, instance, &unwrapped.ty, call_ty, &arg_types);
                    }
                    for &arg in args {
                        self.visit_expr(caller, arg, local_known, true);
                    }
                    return;
                }
                if builtin.spawns() {
                    self.direct_spawns[caller] = true;
                }
                if builtin.is_parallel() && !builtin.is_scope() {
                    self.direct_parallel[caller] = true;
                }
                if matches!(
                    builtin,
                    Builtin::ObjcCallBlock
                        | Builtin::ComCreate
                        | Builtin::ComCast
                        | Builtin::ComClone
                ) {
                    self.has_host_call[caller] = true;
                }
                self.record_anchor_builtin(caller, instance);
                if builtin_arity > 0
                    && args.len() > builtin_arity
                    && let Type::Function(_, result) = &unwrapped.ty
                {
                    self.indirect_calls[caller].extend(callable_applied_keys(
                        result,
                        args.len() - builtin_arity,
                        self.module,
                    ));
                }
                match builtin {
                    Builtin::FnPtrOf => {
                        for &arg in args {
                            if let Some(cb_id) = self.resolve_known_fn(arg, local_known) {
                                self.host_callbacks.insert(cb_id);
                            }
                            self.visit_expr(caller, arg, local_known, true);
                        }
                    }
                    Builtin::ObjcBlock => {
                        if let Some(&first) = args.first()
                            && let Some(cb_id) = self.resolve_known_fn(first, local_known)
                        {
                            self.host_callbacks.insert(cb_id);
                        }
                        for &arg in args {
                            self.visit_expr(caller, arg, local_known, true);
                        }
                    }
                    Builtin::OwnedFunction => {
                        for &arg in args {
                            self.visit_expr(caller, arg, local_known, escaping_result);
                        }
                    }
                    Builtin::SeqState => {
                        self.escape_sequence_state(&unwrapped.ty);
                        for &arg in args {
                            self.visit_expr(caller, arg, local_known, true);
                        }
                    }
                    Builtin::OwnedDrop | Builtin::Ignore => {
                        for &arg in args {
                            self.visit_expr(caller, arg, local_known, true);
                        }
                    }
                    Builtin::SeqNext => {
                        for &arg in args {
                            let mut seq_keys = BTreeSet::new();
                            self.collect_seq_callable_keys(&arg.ty, &mut seq_keys);
                            self.indirect_calls[caller].extend(seq_keys);
                            self.visit_expr(caller, arg, local_known, true);
                        }
                    }
                    Builtin::RoutineGo
                    | Builtin::WaitGroupGo
                    | Builtin::TimeAfterFunc
                    | Builtin::ContextAfterFunc => {
                        for &arg in args {
                            if canonical_callable_type(&arg.ty, self.module).is_some() {
                                self.visit_direct_callable(caller, arg, local_known, true);
                            } else {
                                self.visit_expr(caller, arg, local_known, true);
                            }
                        }
                    }
                    b if b.is_parallel() => {
                        for (idx, &arg) in args.iter().enumerate() {
                            if b.is_parallel_callback(idx)
                                || canonical_callable_type(&arg.ty, self.module).is_some()
                            {
                                self.visit_direct_callable(caller, arg, local_known, true);
                            } else {
                                self.visit_expr(caller, arg, local_known, true);
                            }
                        }
                    }
                    b if is_sync_higher_order_builtin(b) => {
                        for &arg in args {
                            if canonical_callable_type(&arg.ty, self.module).is_some() {
                                self.visit_direct_callable(caller, arg, local_known, false);
                            } else {
                                self.visit_expr(caller, arg, local_known, true);
                            }
                        }
                    }
                    _ => {
                        // Storage, container, channel, and non-higher-order builtins: any
                        // function value passed in may be stored and invoked later elsewhere, so
                        // always treat arguments as escaping.
                        for &arg in args {
                            self.visit_expr(caller, arg, local_known, true);
                        }
                    }
                }
            }
            TypedExprKind::Local(local_id) if local_known.contains_key(local_id) => {
                let target_id = local_known[local_id];
                let target = &self.module.functions[target_id];
                let own_params = target
                    .signature
                    .parameters
                    .len()
                    .saturating_sub(target.capture_count);
                if args.len() >= own_params {
                    self.direct_edges[caller].insert(target_id);
                    if args.len() > own_params {
                        self.indirect_calls[caller].extend(callable_applied_keys(
                            &target.signature.result,
                            args.len() - own_params,
                            self.module,
                        ));
                    }
                } else if escaping_result {
                    let arg_types: Vec<Type> = args.iter().map(|a| a.ty.clone()).collect();
                    self.escape_function(target_id, call_ty, &arg_types);
                }
                for &arg in args {
                    self.visit_expr(caller, arg, local_known, true);
                }
            }
            _ => {
                self.visit_expr(caller, callee, local_known, true);
                for &arg in args {
                    self.visit_expr(caller, arg, local_known, true);
                }
                self.indirect_calls[caller].extend(callable_applied_keys(
                    &callee.ty,
                    args.len(),
                    self.module,
                ));
            }
        }
    }

    fn visit_expr(
        &mut self,
        caller: usize,
        expr: &TypedExpr,
        local_known: &mut BTreeMap<usize, usize>,
        escaping: bool,
    ) {
        match &expr.kind {
            TypedExprKind::Function(FunctionRef::User(target_id)) => {
                if escaping {
                    self.escape_function(*target_id, &expr.ty, &[]);
                }
            }
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                self.visit_builtin_value(caller, instance, &expr.ty);
            }
            TypedExprKind::GenericFunction(target_id, _) => {
                self.direct_edges[caller].insert(*target_id);
                if escaping {
                    self.escape_function(*target_id, &expr.ty, &[]);
                }
            }
            TypedExprKind::Closure(target_id, captures) => {
                for capture in captures {
                    self.visit_expr(caller, capture, local_known, true);
                }
                if escaping {
                    self.escape_function(*target_id, &expr.ty, &[]);
                }
            }
            TypedExprKind::Local(local_id) => {
                if escaping && let Some(&target_id) = local_known.get(local_id) {
                    self.escape_function(target_id, &expr.ty, &[]);
                }
            }
            TypedExprKind::Call(callee, args) => {
                let arg_refs: Vec<&TypedExpr> = args.iter().collect();
                self.visit_call(caller, &expr.ty, callee, &arg_refs, local_known, escaping);
            }
            TypedExprKind::Binary(BinaryOp::Pipe, arg, callee) => {
                if let TypedExprKind::Call(inner, partial) = &callee.kind {
                    let mut all_args: Vec<&TypedExpr> = partial.iter().collect();
                    all_args.push(arg);
                    self.visit_call(caller, &expr.ty, inner, &all_args, local_known, escaping);
                } else {
                    let single = [arg.as_ref()];
                    self.visit_call(caller, &expr.ty, callee, &single, local_known, escaping);
                }
            }
            TypedExprKind::RoutineGo(task) => {
                self.direct_spawns[caller] = true;
                self.visit_direct_callable(caller, task, local_known, true);
            }
            TypedExprKind::Parallel(builtin, args) => {
                if builtin.spawns() {
                    self.direct_spawns[caller] = true;
                } else if !builtin.is_scope() {
                    self.direct_parallel[caller] = true;
                }
                for (idx, arg) in args.iter().enumerate() {
                    if builtin.is_parallel_callback(idx)
                        || canonical_callable_type(&arg.ty, self.module).is_some()
                    {
                        self.visit_direct_callable(caller, arg, local_known, true);
                    } else {
                        self.visit_expr(caller, arg, local_known, true);
                    }
                }
            }
            TypedExprKind::HostCall(import, args) => {
                let host = is_non_inline_host_call(import);
                if host {
                    self.has_host_call[caller] = true;
                }
                for arg in args {
                    if host && canonical_callable_type(&arg.ty, self.module).is_some() {
                        if let Some(cb_id) = self.resolve_known_fn(arg, local_known) {
                            self.host_callbacks.insert(cb_id);
                        } else {
                            self.indirect_calls[caller]
                                .extend(callable_suffix_keys(&arg.ty, self.module));
                        }
                    }
                    self.visit_expr(caller, arg, local_known, true);
                }
            }
            TypedExprKind::NewArray(length, init) | TypedExprKind::NewList(length, init) => {
                self.visit_expr(caller, length, local_known, true);
                self.visit_direct_callable(caller, init, local_known, false);
            }
            TypedExprKind::StructuralCompare(_, args)
            | TypedExprKind::StructuralHash(args)
            | TypedExprKind::StructuralDisplay(args) => {
                for arg in args {
                    if let TypedExprKind::Function(FunctionRef::User(method_id)) = &arg.kind {
                        self.direct_edges[caller].insert(*method_id);
                    } else {
                        self.visit_expr(caller, arg, local_known, true);
                    }
                }
            }
            TypedExprKind::Interpolated(interp) => {
                for hole in &interp.holes {
                    self.visit_expr(caller, &hole.operand, local_known, true);
                    if let Some(method) = &hole.method {
                        if let TypedExprKind::Function(FunctionRef::User(method_id)) = &method.kind
                        {
                            self.direct_edges[caller].insert(*method_id);
                        } else {
                            self.visit_expr(caller, method, local_known, true);
                        }
                    }
                }
            }
            TypedExprKind::Block { bindings, result } => {
                let mut added = Vec::new();
                for (local, value) in bindings {
                    if !local.mutable
                        && let Some(target_id) = self.resolve_known_fn(value, local_known)
                    {
                        // Visit captures/children without eagerly marking this immutable local's
                        // target as globally escaped; if the local is later used in an escaping
                        // position, `TypedExprKind::Local` will escape `target_id`.
                        self.visit_expr(caller, value, local_known, false);
                        let previous = local_known.insert(local.id, target_id);
                        added.push((local.id, previous));
                    } else {
                        self.visit_expr(caller, value, local_known, true);
                    }
                }
                self.visit_expr(caller, result, local_known, escaping);
                for (local_id, previous) in added.into_iter().rev() {
                    match previous {
                        Some(old) => {
                            local_known.insert(local_id, old);
                        }
                        None => {
                            local_known.remove(&local_id);
                        }
                    }
                }
            }
            TypedExprKind::Cast(inner)
            | TypedExprKind::Borrow(inner, false)
            | TypedExprKind::BorrowOperand(inner)
            | TypedExprKind::Dereference(inner) => {
                self.visit_expr(caller, inner, local_known, escaping);
            }
            TypedExprKind::DynDispatch { .. } => {}
            _ => {
                for child in expr.children() {
                    self.visit_expr(caller, child, local_known, true);
                }
            }
        }
    }

    fn forward_closure(
        &self,
        seeds: &[usize],
        all_exports: &[usize],
        include_exports_on_host: bool,
    ) -> (BTreeSet<usize>, bool) {
        let mut reached = BTreeSet::new();
        let mut seen_keys = BTreeSet::new();
        let mut seen_drop_keys = BTreeSet::new();
        let mut seen_anchor_release = false;
        let mut reached_host = false;
        let mut work = Vec::new();
        for &seed in seeds {
            if self.is_active_node(seed) && reached.insert(seed) {
                work.push(seed);
            }
        }
        while let Some(id) = work.pop() {
            for &callee in &self.direct_edges[id] {
                if self.is_active_node(callee) && reached.insert(callee) {
                    work.push(callee);
                }
            }
            for key in self.indirect_calls[id]
                .iter()
                .chain(self.indirect_spawns[id].iter())
            {
                if seen_keys.insert(key.clone())
                    && let Some(targets) = self.escaped_by_key.get(key)
                {
                    for &target in targets {
                        if self.is_active_node(target) && reached.insert(target) {
                            work.push(target);
                        }
                    }
                }
            }
            let mut drop_key_queue: Vec<Type> = self.dropped_callable_keys[id]
                .iter()
                .filter(|k| seen_drop_keys.insert((*k).clone()))
                .cloned()
                .collect();
            let mut triggers_host = self.has_host_call[id];
            if self.calls_anchor_release[id] && !seen_anchor_release {
                seen_anchor_release = true;
                for &drop_fn in &self.anchor_drop_fns {
                    if self.is_active_node(drop_fn) && reached.insert(drop_fn) {
                        work.push(drop_fn);
                    }
                }
                for key in &self.anchor_drop_callables {
                    if seen_drop_keys.insert(key.clone()) {
                        drop_key_queue.push(key.clone());
                    }
                }
                if self.anchor_has_host_call {
                    triggers_host = true;
                }
            }
            while let Some(key) = drop_key_queue.pop() {
                if self.escaped_capture_host_call.contains(&key) {
                    triggers_host = true;
                }
                if let Some(drops) = self.escaped_capture_drops.get(&key) {
                    for &drop_fn in drops {
                        if self.is_active_node(drop_fn) && reached.insert(drop_fn) {
                            work.push(drop_fn);
                        }
                    }
                }
                if let Some(nested) = self.escaped_capture_callables.get(&key) {
                    for next_key in nested {
                        if seen_drop_keys.insert(next_key.clone()) {
                            drop_key_queue.push(next_key.clone());
                        }
                    }
                }
            }
            if triggers_host && !reached_host {
                reached_host = true;
                for &cb in &self.host_callbacks {
                    if self.is_active_node(cb) && reached.insert(cb) {
                        work.push(cb);
                    }
                }
                if include_exports_on_host {
                    for &exp in all_exports {
                        if self.is_active_node(exp) && reached.insert(exp) {
                            work.push(exp);
                        }
                    }
                }
            }
        }
        (reached, reached_host)
    }

    fn backward_closure(&self, targets: &[usize]) -> BTreeSet<usize> {
        let count = self.direct_edges.len();
        let mut rev_direct: Vec<Vec<usize>> = vec![Vec::new(); count];
        let mut rev_call_key: BTreeMap<Type, Vec<usize>> = BTreeMap::new();
        let mut rev_drop_key: BTreeMap<Type, Vec<usize>> = BTreeMap::new();
        let mut host_callers = Vec::new();
        let mut anchor_releasers = Vec::new();
        for caller in self.all_active_nodes() {
            for &callee in &self.direct_edges[caller] {
                rev_direct[callee].push(caller);
            }
            for key in self.indirect_calls[caller]
                .iter()
                .chain(self.indirect_spawns[caller].iter())
            {
                rev_call_key.entry(key.clone()).or_default().push(caller);
            }
            for key in &self.dropped_callable_keys[caller] {
                rev_drop_key.entry(key.clone()).or_default().push(caller);
            }
            if self.has_host_call[caller] {
                host_callers.push(caller);
            }
            if self.calls_anchor_release[caller] {
                anchor_releasers.push(caller);
            }
        }
        let mut rev_escaped: BTreeMap<usize, Vec<Type>> = BTreeMap::new();
        for (key, funcs) in &self.escaped_by_key {
            for &id in funcs {
                rev_escaped.entry(id).or_default().push(key.clone());
            }
        }
        let mut rev_capture_drop: BTreeMap<usize, Vec<Type>> = BTreeMap::new();
        for (key, drops) in &self.escaped_capture_drops {
            for &id in drops {
                rev_capture_drop.entry(id).or_default().push(key.clone());
            }
        }
        let mut rev_capture_callable: BTreeMap<Type, Vec<Type>> = BTreeMap::new();
        for (outer, inners) in &self.escaped_capture_callables {
            for inner in inners {
                rev_capture_callable
                    .entry(inner.clone())
                    .or_default()
                    .push(outer.clone());
            }
        }

        let mut reached = BTreeSet::new();
        let mut seen_keys = BTreeSet::new();
        let mut seen_drop_keys = BTreeSet::new();
        let mut seen_anchor_release = false;
        let mut seen_host = false;
        let mut work = Vec::new();
        for &target in targets {
            if reached.insert(target) {
                work.push(target);
            }
        }
        while let Some(id) = work.pop() {
            for &caller in &rev_direct[id] {
                if reached.insert(caller) {
                    work.push(caller);
                }
            }
            if let Some(keys) = rev_escaped.get(&id) {
                for key in keys {
                    if seen_keys.insert(key.clone())
                        && let Some(callers) = rev_call_key.get(key)
                    {
                        for &caller in callers {
                            if reached.insert(caller) {
                                work.push(caller);
                            }
                        }
                    }
                }
            }
            let mut drop_key_queue: Vec<Type> = Vec::new();
            if let Some(keys) = rev_capture_drop.get(&id) {
                for key in keys {
                    if seen_drop_keys.insert(key.clone()) {
                        drop_key_queue.push(key.clone());
                    }
                }
            }
            if self.anchor_drop_fns.contains(&id) && !seen_anchor_release {
                seen_anchor_release = true;
                for &caller in &anchor_releasers {
                    if reached.insert(caller) {
                        work.push(caller);
                    }
                }
            }
            if self.host_callbacks.contains(&id) && !seen_host {
                seen_host = true;
                for &caller in &host_callers {
                    if reached.insert(caller) {
                        work.push(caller);
                    }
                }
                if self.anchor_has_host_call && !seen_anchor_release {
                    seen_anchor_release = true;
                    for &caller in &anchor_releasers {
                        if reached.insert(caller) {
                            work.push(caller);
                        }
                    }
                }
                for key in &self.escaped_capture_host_call {
                    if seen_drop_keys.insert(key.clone()) {
                        drop_key_queue.push(key.clone());
                    }
                }
            }
            while let Some(key) = drop_key_queue.pop() {
                if let Some(callers) = rev_drop_key.get(&key) {
                    for &caller in callers {
                        if reached.insert(caller) {
                            work.push(caller);
                        }
                    }
                }
                if self.anchor_drop_callables.contains(&key) && !seen_anchor_release {
                    seen_anchor_release = true;
                    for &caller in &anchor_releasers {
                        if reached.insert(caller) {
                            work.push(caller);
                        }
                    }
                }
                if let Some(outers) = rev_capture_callable.get(&key) {
                    for outer in outers {
                        if seen_drop_keys.insert(outer.clone()) {
                            drop_key_queue.push(outer.clone());
                        }
                    }
                }
            }
        }
        reached
    }
}

fn collect_expr_types(expr: &TypedExpr, out: &mut Vec<Type>) {
    let mut stack = vec![expr];
    while let Some(node) = stack.pop() {
        out.push(node.ty.clone());
        match &node.kind {
            TypedExprKind::SelectWait(wait) => {
                for arm in &wait.arms {
                    out.push(arm.item.clone());
                }
            }
            TypedExprKind::Block { bindings, .. } => {
                for (local, _) in bindings {
                    out.push(local.ty.clone());
                }
            }
            TypedExprKind::ForEach(for_each) => {
                out.push(for_each.owner.ty.clone());
                out.push(for_each.local.ty.clone());
            }
            TypedExprKind::ForRange(for_range) => {
                out.push(for_range.local.ty.clone());
            }
            TypedExprKind::Match(matched) => {
                out.push(matched.local.ty.clone());
                for arm in &matched.arms {
                    for alt in &arm.alternatives {
                        for (bound, _) in &alt.bindings {
                            out.push(bound.ty.clone());
                        }
                    }
                }
            }
            _ => {}
        }
        stack.extend(node.children());
    }
}

/// Computes the conservative concurrency reachability plan for `module`.
pub(crate) fn analyze(
    module: &CheckedModule,
    reachable: &BTreeSet<usize>,
    reached_vtables: Option<&BTreeSet<(DynType, Type)>>,
    entry: Entry,
    tests: Option<&[usize]>,
    wasm: bool,
) -> ConcurrencyPlan {
    let mut builder = GraphBuilder::new(module, reachable, reached_vtables);
    builder.build();

    let spawn_roots: Vec<usize> = builder
        .all_active_nodes()
        .filter(|&id| builder.direct_spawns[id])
        .collect();
    let parallel_roots: Vec<usize> = builder
        .all_active_nodes()
        .filter(|&id| builder.direct_parallel[id])
        .collect();

    let reaches_spawn = if spawn_roots.is_empty() {
        BTreeSet::new()
    } else {
        builder.backward_closure(&spawn_roots)
    };
    let reaches_parallel = if wasm || parallel_roots.is_empty() {
        BTreeSet::new()
    } else {
        builder.backward_closure(&parallel_roots)
    };
    let needs_scope =
        |id: usize| reaches_spawn.contains(&id) || (!wasm && reaches_parallel.contains(&id));

    let mut scope_boundaries = BTreeSet::new();
    let mut spawning_boundary_roots = Vec::new();
    let mut all_exports = Vec::new();
    for (id, function) in module.functions.iter().enumerate() {
        if function.exported && reachable.contains(&id) {
            all_exports.push(id);
            if needs_scope(id) {
                scope_boundaries.insert(format!("tz_{}", function.name));
                spawning_boundary_roots.push(id);
            }
        }
    }
    let entry_reaches_spawn = module
        .entry
        .is_some_and(|id| reachable.contains(&id) && reaches_spawn.contains(&id));
    if let Some(entry_id) = module.entry
        && reachable.contains(&entry_id)
        && needs_scope(entry_id)
    {
        scope_boundaries.insert("tsuzuri_main".to_owned());
        spawning_boundary_roots.push(entry_id);
    }
    match entry {
        Entry::TestRunner => {
            let selected: Vec<usize> = match tests {
                Some(indices) => indices
                    .iter()
                    .map(|&idx| module.tests[idx].function)
                    .collect(),
                None => module.tests.iter().map(|t| t.function).collect(),
            };
            let mut any = false;
            for id in selected {
                if reachable.contains(&id) && needs_scope(id) {
                    any = true;
                    spawning_boundary_roots.push(id);
                }
            }
            if any {
                scope_boundaries.insert("tsuzuri_test_run".to_owned());
            }
        }
        Entry::BenchRunner => {
            let selected: Vec<usize> = match tests {
                Some(indices) => indices
                    .iter()
                    .map(|&idx| module.benches[idx].function)
                    .collect(),
                None => module.benches.iter().map(|b| b.function).collect(),
            };
            let mut any = false;
            for id in selected {
                if reachable.contains(&id) && needs_scope(id) {
                    any = true;
                    spawning_boundary_roots.push(id);
                }
            }
            if any {
                scope_boundaries.insert("tsuzuri_bench_sample".to_owned());
            }
        }
        Entry::Library | Entry::Console => {}
    }

    // Spawned tzroutine & worker entry seeds.
    let mut tz_seeds: Vec<usize> = builder.direct_spawn_entries.iter().copied().collect();
    for id in builder.all_active_nodes() {
        for key in &builder.indirect_spawns[id] {
            if let Some(targets) = builder.escaped_by_key.get(key) {
                tz_seeds.extend(targets.iter().copied());
            }
        }
    }
    let (mut tzroutine_reachable_ids, tzroutine_calls_host) =
        builder.forward_closure(&tz_seeds, &all_exports, true);
    tzroutine_reachable_ids.retain(|&id| id < module.functions.len());

    let mut probe_seeds: Vec<usize> = tzroutine_reachable_ids.iter().copied().collect();
    probe_seeds.extend(spawning_boundary_roots);
    let (mut probe_reachable_ids, _) =
        builder.forward_closure(&probe_seeds, &all_exports, tzroutine_calls_host);
    probe_reachable_ids.retain(|&id| id < module.functions.len());

    ConcurrencyPlan {
        scope_boundaries,
        entry_reaches_spawn,
        tzroutine_reachable_ids,
        probe_reachable_ids,
        tzroutine_calls_host,
    }
}
