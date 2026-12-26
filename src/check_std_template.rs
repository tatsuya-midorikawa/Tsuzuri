//! Process-wide pre-checked embedded `std` function templates (PB11 Phase 1).
//!
//! By GUIDE D-07 (`Names::tiers`), `std` modules form a closed dependency subgraph that never
//! resolves user declarations. Checking a `std` module tuple once in isolation produces the exact
//! finished `CheckedFunction` bodies, semantic `NameTarget` uses, borrow spans, compound-assign
//! metadata, and abstract `Copy` constraints that any user analysis with the same `std` suffix
//! needs, modulo deterministic remapping of `(source_id, record_id, union_id, class_id, fn_id)`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use super::*;

const MAX_STD_TEMPLATES: usize = 8;

pub(super) struct StdFunctionEntry {
    pub(super) key: (String, String, usize),
    pub(super) function: CheckedFunction,
    pub(super) name_uses: Vec<(Span, NameTarget)>,
    pub(super) reference_borrows: Vec<Span>,
    pub(super) compounds: CompoundOwnershipMeta,
    /// `None` when the body contains a polymorphic class or type-function call whose recursion
    /// targets depend on user instances or user types; recomputed against live `Classes`/`Names`.
    pub(super) call_targets: Option<Vec<usize>>,
    pub(super) copy_required: BTreeSet<String>,
}

pub(super) struct StdCheckedTemplate {
    pub(super) record_names: Vec<String>,
    /// Non-anonymous union names in template ID order; anonymous unions follow at `first_anon..`.
    pub(super) union_names: Vec<String>,
    pub(super) anonymous_union_count: usize,
    pub(super) class_names: Vec<String>,
    pub(super) functions: Vec<StdFunctionEntry>,
    pub(super) objc_object_used: bool,
    pub(super) objc_exception_used: bool,
    pub(super) com_iunknown_used: bool,
}

pub(super) struct StdRemap {
    pub(super) template: Arc<StdCheckedTemplate>,
    source_offset: usize,
    records: Vec<usize>,
    unions: Vec<usize>,
    classes: Vec<usize>,
    /// Maps template function index `0..template.functions.len()` -> target `declaration_id`.
    functions: Vec<usize>,
    /// Reverse map: target `declaration_id` -> template function index.
    pub(super) by_target_decl: BTreeMap<usize, usize>,
}

static TEMPLATES: Mutex<Vec<(Vec<String>, Arc<StdCheckedTemplate>)>> = Mutex::new(Vec::new());

pub(super) fn get_or_build(
    std_modules: &[ModuleInput<'_>],
    parallelism: Parallelism,
) -> Option<Arc<StdCheckedTemplate>> {
    if std_modules.is_empty() {
        return None;
    }
    let key: Vec<String> = std_modules.iter().map(|m| m.name.to_owned()).collect();
    if let Ok(mut guard) = TEMPLATES.lock()
        && let Some(pos) = guard.iter().position(|(k, _)| *k == key)
    {
        let (_, found) = guard.remove(pos);
        guard.push((key, Arc::clone(&found)));
        return Some(found);
    }
    let built = Arc::new(build_template(std_modules, parallelism)?);
    if let Ok(mut guard) = TEMPLATES.lock() {
        if let Some(pos) = guard.iter().position(|(k, _)| *k == key) {
            return Some(Arc::clone(&guard[pos].1));
        }
        if guard.len() >= MAX_STD_TEMPLATES {
            guard.remove(0);
        }
        guard.push((key, Arc::clone(&built)));
    }
    Some(built)
}

fn build_template(
    std_modules: &[ModuleInput<'_>],
    parallelism: Parallelism,
) -> Option<StdCheckedTemplate> {
    // Re-decode embedded std ASTs at 0..std_modules.len() so template spans are 0-based.
    let mut programs = Vec::with_capacity(std_modules.len());
    for (idx, module) in std_modules.iter().enumerate() {
        let std_idx = crate::stdlib::SOURCES
            .iter()
            .position(|&(path, _)| crate::stdlib::module_name(path) == Some(module.name))?;
        programs.push(crate::stdlib::cached_program(std_idx, idx)?);
    }
    let rebound: Vec<ModuleInput<'_>> = std_modules
        .iter()
        .zip(&programs)
        .map(|(orig, program)| ModuleInput {
            name: orig.name,
            program,
            origin: ModuleOrigin::Std,
            namespace: "",
            entry: false,
            edition: crate::syntax::Edition::LATEST,
            package: None,
            scope: None,
            orphan_as_dependency: false,
        })
        .collect();
    super::build_std_template_inner(&rebound, parallelism)
}

impl StdRemap {
    pub(super) fn try_new(
        template: Arc<StdCheckedTemplate>,
        names: &Names,
        classes: &Classes,
        function_declarations: &[(String, FunctionDecl)],
        first_std_source: usize,
    ) -> Option<Self> {
        let mut records = Vec::with_capacity(template.record_names.len());
        for name in &template.record_names {
            records.push(names.records.get(name)?.id);
        }
        let mut unions =
            Vec::with_capacity(template.union_names.len() + template.anonymous_union_count);
        for name in &template.union_names {
            unions.push(names.unions.get(name)?.id);
        }
        if template.anonymous_union_count > names.anonymous_unions.len() {
            return None;
        }
        for i in 0..template.anonymous_union_count {
            unions.push(*names.anonymous_unions.get(i)?);
        }
        let mut class_map = Vec::with_capacity(template.class_names.len());
        for name in &template.class_names {
            class_map.push(*classes.names.get(name)?);
        }
        // Build `(module, fn_name, occurrence)` -> `target_decl_id` index.
        let mut counts: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        let mut target_by_key: BTreeMap<(&str, &str, usize), usize> = BTreeMap::new();
        for (decl_id, (module, decl)) in function_declarations.iter().enumerate() {
            if names.origin(module) != ModuleOrigin::Std {
                continue;
            }
            let occ = *counts
                .entry((module.as_str(), decl.name.text.as_str()))
                .and_modify(|c| *c += 1)
                .or_insert(0);
            target_by_key.insert((module.as_str(), decl.name.text.as_str(), occ), decl_id);
        }
        if target_by_key.len() != template.functions.len() {
            return None;
        }
        let mut functions = Vec::with_capacity(template.functions.len());
        let mut by_target_decl = BTreeMap::new();
        for (tpl_idx, entry) in template.functions.iter().enumerate() {
            let (ref m, ref f, occ) = entry.key;
            let target_id = *target_by_key.get(&(m.as_str(), f.as_str(), occ))?;
            functions.push(target_id);
            by_target_decl.insert(target_id, tpl_idx);
        }
        Some(Self {
            template,
            source_offset: first_std_source,
            records,
            unions,
            classes: class_map,
            functions,
            by_target_decl,
        })
    }

    pub(super) fn apply_usage_flags(&self, names: &Names) {
        if self.template.objc_object_used {
            names
                .objc_object_used
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if self.template.objc_exception_used {
            names
                .objc_exception_used
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if self.template.com_iunknown_used {
            names
                .com_iunknown_used
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    #[allow(clippy::type_complexity)]
    pub(super) fn instantiate_entry(
        &self,
        tpl_idx: usize,
        indexing: bool,
    ) -> (
        CheckedFunction,
        Vec<(Span, NameTarget)>,
        Vec<Span>,
        CompoundOwnershipMeta,
    ) {
        let entry = &self.template.functions[tpl_idx];
        let mut function = entry.function.clone();
        self.remap_function(&mut function);
        let name_uses = if indexing {
            entry
                .name_uses
                .iter()
                .cloned()
                .map(|(mut span, mut target)| {
                    self.remap_span(&mut span);
                    self.remap_name_target(&mut target);
                    (span, target)
                })
                .collect()
        } else {
            Vec::new()
        };
        let reference_borrows = entry
            .reference_borrows
            .iter()
            .copied()
            .map(|mut span| {
                self.remap_span(&mut span);
                span
            })
            .collect();
        let compounds = self.remap_compounds(&entry.compounds);
        (function, name_uses, reference_borrows, compounds)
    }

    pub(super) fn call_targets_for(&self, tpl_idx: usize) -> Option<Vec<usize>> {
        self.template.functions[tpl_idx]
            .call_targets
            .as_ref()
            .map(|targets| targets.iter().map(|&id| self.functions[id]).collect())
    }

    pub(super) fn copy_required_for(&self, tpl_idx: usize) -> BTreeSet<String> {
        self.template.functions[tpl_idx].copy_required.clone()
    }

    fn remap_span(&self, span: &mut Span) {
        if let Some(source) = &mut span.source {
            *source += self.source_offset;
        }
    }

    fn remap_span_key(&self, key: CompoundSpanKey) -> CompoundSpanKey {
        (key.0.map(|s| s + self.source_offset), key.1, key.2)
    }

    fn remap_compounds(&self, meta: &CompoundOwnershipMeta) -> CompoundOwnershipMeta {
        CompoundOwnershipMeta {
            assigns: meta
                .assigns
                .iter()
                .map(|(&k, (op, s, n))| {
                    let mut s = *s;
                    self.remap_span(&mut s);
                    (self.remap_span_key(k), (*op, s, n.clone()))
                })
                .collect(),
            calls: meta
                .calls
                .iter()
                .map(|(&k, (op, s, n, h))| {
                    let mut s = *s;
                    self.remap_span(&mut s);
                    (self.remap_span_key(k), (*op, s, n.clone(), h.clone()))
                })
                .collect(),
            blocks: meta
                .blocks
                .iter()
                .map(|(&k, (op, s, n, h))| {
                    let mut s = *s;
                    self.remap_span(&mut s);
                    (self.remap_span_key(k), (*op, s, n.clone(), h.clone()))
                })
                .collect(),
            element_helps: meta
                .element_helps
                .iter()
                .map(|(&k, v)| (self.remap_span_key(k), v.clone()))
                .collect(),
            chained_window_helps: meta
                .chained_window_helps
                .iter()
                .map(|(&k, v)| (self.remap_span_key(k), v.clone()))
                .collect(),
            explicit_rvalue_borrows: meta
                .explicit_rvalue_borrows
                .iter()
                .map(|&k| self.remap_span_key(k))
                .collect(),
            arena_bracket_writes: meta
                .arena_bracket_writes
                .iter()
                .map(|&k| self.remap_span_key(k))
                .collect(),
            scoped_exclusive_lambdas: meta
                .scoped_exclusive_lambdas
                .iter()
                .map(|&k| self.remap_span_key(k))
                .collect(),
            exclusive_capture_borrows: meta
                .exclusive_capture_borrows
                .iter()
                .map(|&(k, id)| (self.remap_span_key(k), id))
                .collect(),
            tuple_assign_arms: meta
                .tuple_assign_arms
                .iter()
                .map(|(&k, leaves)| {
                    (
                        self.remap_span_key(k),
                        leaves.iter().map(|&lk| self.remap_span_key(lk)).collect(),
                    )
                })
                .collect(),
            local_refinements: BTreeMap::new(),
        }
    }

    fn remap_name_target(&self, target: &mut NameTarget) {
        match target {
            NameTarget::Function(id) => *id = self.functions[*id],
            NameTarget::Record(id) => *id = self.records[*id],
            NameTarget::Union(id) => *id = self.unions[*id],
            NameTarget::Field(rec_id, _, _) => *rec_id = self.records[*rec_id],
            NameTarget::Case(union_id, _) => *union_id = self.unions[*union_id],
            NameTarget::ElidedExpr(expr) => self.remap_expr(expr),
            NameTarget::PipeTopic { ty, .. } => self.remap_type(ty),
            NameTarget::Local(_) | NameTarget::Builtin(_) => {}
        }
    }

    fn remap_local(&self, local: &mut Local) {
        self.remap_type(&mut local.ty);
        self.remap_span(&mut local.span);
    }

    fn remap_type(&self, ty: &mut Type) {
        match ty {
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
            Type::Partial(partial) => {
                match &mut partial.constructor {
                    Constructor::Record(id, _) => *id = self.records[*id],
                    Constructor::Union(id, _) => *id = self.unions[*id],
                    Constructor::Array | Constructor::List | Constructor::Vec => {}
                }
                for item in &mut partial.trailing {
                    self.remap_type(item);
                }
            }
            Type::Application(head, args) => {
                self.remap_type(head);
                for arg in args {
                    self.remap_type(arg);
                }
            }
            Type::FixedPoint(_, scale)
            | Type::Array(scale)
            | Type::ArrayView(scale)
            | Type::List(scale)
            | Type::Vec(scale)
            | Type::Once(scale)
            | Type::Reference(scale, _)
            | Type::Shared(scale, _)
            | Type::FnPtr(scale) => self.remap_type(scale),
            Type::FixedArray(elem, len) => {
                self.remap_type(elem);
                self.remap_type(len);
            }
            Type::Record(id, args) => {
                *id = self.records[*id];
                for arg in args {
                    self.remap_type(arg);
                }
            }
            Type::Union(id, args) => {
                *id = self.unions[*id];
                for arg in args {
                    self.remap_type(arg);
                }
            }
            Type::Tuple(items) => {
                for item in items {
                    self.remap_type(item);
                }
            }
            Type::Function(params, result) => {
                for param in &mut std::sync::Arc::make_mut(params).types {
                    self.remap_type(param);
                }
                self.remap_type(std::sync::Arc::make_mut(result));
            }
        }
    }

    fn remap_function(&self, function: &mut CheckedFunction) {
        for param in &mut function.parameters {
            self.remap_local(param);
        }
        for param in &mut function.signature.parameters {
            self.remap_type(param);
        }
        self.remap_type(&mut function.signature.result);
        self.remap_expr(&mut function.body);
        self.remap_span(&mut function.span);
        for constraint in &mut function.constraints {
            constraint.class = self.classes[constraint.class];
            self.remap_type(&mut constraint.ty);
            self.remap_span(&mut constraint.span);
        }
        for constraint in &mut function.declared_captures {
            constraint.class = self.classes[constraint.class];
            self.remap_type(&mut constraint.ty);
            self.remap_span(&mut constraint.span);
        }
        for member in &mut function.members {
            self.remap_type(&mut member.receiver);
            if let Some(sig) = &mut member.signature {
                self.remap_type(sig);
            }
            self.remap_span(&mut member.span);
        }
    }

    fn remap_expr(&self, expr: &mut TypedExpr) {
        self.remap_type(&mut expr.ty);
        self.remap_span(&mut expr.span);
        match &mut expr.kind {
            TypedExprKind::Error
            | TypedExprKind::Int(_)
            | TypedExprKind::Float(_)
            | TypedExprKind::Rational(_)
            | TypedExprKind::String(_)
            | TypedExprKind::ByteString(_)
            | TypedExprKind::Bool(_)
            | TypedExprKind::Unit
            | TypedExprKind::Break
            | TypedExprKind::Continue
            | TypedExprKind::Local(_)
            | TypedExprKind::Static(_)
            | TypedExprKind::GenericInteger(..)
            | TypedExprKind::GenericFloat(_)
            | TypedExprKind::ConstParam(_)
            | TypedExprKind::RaisedException
            | TypedExprKind::Reraise
            | TypedExprKind::DynDispatch { .. } => {}
            TypedExprKind::Function(reference) => match reference {
                FunctionRef::User(id) => *id = self.functions[*id],
                FunctionRef::Builtin(instance) => {
                    for ty in &mut instance.types {
                        self.remap_type(ty);
                    }
                }
            },
            TypedExprKind::GenericFunction(id, args) => {
                *id = self.functions[*id];
                for arg in args {
                    self.remap_type(arg);
                }
            }
            TypedExprKind::Method(m) => {
                m.0 = self.classes[m.0];
                self.remap_type(&mut m.2);
            }
            TypedExprKind::TypeFunction(tf) => {
                self.remap_type(&mut tf.receiver);
            }
            TypedExprKind::Unary(_, inner)
            | TypedExprKind::RoutineGo(inner)
            | TypedExprKind::ListTail(inner, _)
            | TypedExprKind::NewLiteral(inner)
            | TypedExprKind::Field(inner, _)
            | TypedExprKind::Length(inner)
            | TypedExprKind::StringLength(inner)
            | TypedExprKind::Borrow(inner, _)
            | TypedExprKind::BorrowOperand(inner)
            | TypedExprKind::Dereference(inner)
            | TypedExprKind::ReferenceOperand(inner)
            | TypedExprKind::Cast(inner)
            | TypedExprKind::SaturatingIndex(inner)
            | TypedExprKind::FromEnd { offset: inner, .. }
            | TypedExprKind::UnionTag(inner)
            | TypedExprKind::UnionPayload { value: inner, .. }
            | TypedExprKind::Checked(inner)
            | TypedExprKind::Return(inner) => self.remap_expr(inner),
            TypedExprKind::Binary(_, left, right)
            | TypedExprKind::NewArray(left, right)
            | TypedExprKind::NewList(left, right)
            | TypedExprKind::Index(left, right)
            | TypedExprKind::Assign(left, right)
            | TypedExprKind::While {
                condition: left,
                body: right,
            } => {
                self.remap_expr(left);
                self.remap_expr(right);
            }
            TypedExprKind::Call(callee, args) => {
                self.remap_expr(callee);
                for arg in args {
                    self.remap_expr(arg);
                }
            }
            TypedExprKind::HostCall(_, args)
            | TypedExprKind::Parallel(_, args)
            | TypedExprKind::StructuralCompare(_, args)
            | TypedExprKind::StructuralHash(args)
            | TypedExprKind::StructuralDisplay(args)
            | TypedExprKind::Array(args)
            | TypedExprKind::List(args)
            | TypedExprKind::Tuple(args) => {
                for arg in args {
                    self.remap_expr(arg);
                }
            }
            TypedExprKind::Closure(id, args) => {
                *id = self.functions[*id];
                for arg in args {
                    self.remap_expr(arg);
                }
            }
            TypedExprKind::Lambda(lam) => {
                for local in lam
                    .parameters
                    .iter_mut()
                    .chain(lam.captures.iter_mut())
                    .chain(lam.recursive.iter_mut())
                {
                    self.remap_local(local);
                }
                self.remap_expr(&mut lam.body);
            }
            TypedExprKind::SelectWait(wait) => {
                for arm in &mut wait.arms {
                    if let Some(guard) = &mut arm.guard {
                        self.remap_expr(guard);
                    }
                    self.remap_expr(&mut arm.channel);
                    if let Some(send) = &mut arm.send {
                        self.remap_expr(send);
                    }
                    self.remap_type(&mut arm.item);
                }
            }
            TypedExprKind::Interpolated(interp) => {
                for hole in &mut interp.holes {
                    self.remap_expr(&mut hole.operand);
                    if let Some(method) = &mut hole.method {
                        self.remap_expr(method);
                    }
                }
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.remap_expr(condition);
                self.remap_expr(then_branch);
                self.remap_expr(else_branch);
            }
            TypedExprKind::ForRange(fr) => {
                self.remap_local(&mut fr.local);
                self.remap_expr(&mut fr.start);
                self.remap_expr(&mut fr.step);
                self.remap_expr(&mut fr.finish);
                self.remap_expr(&mut fr.body);
            }
            TypedExprKind::ForEach(fe) => {
                self.remap_local(&mut fe.owner);
                self.remap_local(&mut fe.local);
                self.remap_expr(&mut fe.source);
                self.remap_expr(&mut fe.body);
            }
            TypedExprKind::Match(m) => {
                self.remap_local(&mut m.local);
                self.remap_expr(&mut m.value);
                for arm in &mut m.arms {
                    for alt in &mut arm.alternatives {
                        for step in &mut alt.steps {
                            match step {
                                PatternStep::Test(e) => self.remap_expr(e),
                                PatternStep::Bind(l, e) => {
                                    self.remap_local(l);
                                    self.remap_expr(e);
                                }
                            }
                        }
                        for (l, e) in &mut alt.bindings {
                            self.remap_local(l);
                            self.remap_expr(e);
                        }
                    }
                    if let Some(guard) = &mut arm.guard {
                        self.remap_expr(guard);
                    }
                    self.remap_expr(&mut arm.body);
                }
            }
            TypedExprKind::Block { bindings, result } => {
                for (local, value) in bindings {
                    self.remap_local(local);
                    self.remap_expr(value);
                }
                self.remap_expr(result);
            }
            TypedExprKind::Record(fields) => {
                for (_, value) in fields {
                    self.remap_expr(value);
                }
            }
            TypedExprKind::RecordUpdate { base, fields } => {
                self.remap_expr(base);
                for (_, value) in fields {
                    self.remap_expr(value);
                }
            }
            TypedExprKind::Slice { value, start, end } => {
                self.remap_expr(value);
                if let Some(s) = start {
                    self.remap_expr(s);
                }
                if let Some(e) = end {
                    self.remap_expr(e);
                }
            }
            TypedExprKind::CaseConstructor { union_id, args, .. } => {
                *union_id = self.unions[*union_id];
                for arg in args {
                    self.remap_type(arg);
                }
            }
            TypedExprKind::Construct {
                union_id, payload, ..
            } => {
                *union_id = self.unions[*union_id];
                if let Some(p) = payload {
                    self.remap_expr(p);
                }
            }
            TypedExprKind::Try(tried) => {
                self.remap_expr(&mut tried.body);
                self.remap_expr(&mut tried.handler);
                if let Some(fin) = &mut tried.finally {
                    self.remap_expr(fin);
                }
            }
        }
    }
}
