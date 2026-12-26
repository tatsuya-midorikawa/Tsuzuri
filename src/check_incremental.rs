//! Resident incremental frontend snapshot (`PB11` Phase 2).
//!
//! Inside a persistent process (`serve`, `watch`, `lsp`, `mcp`), remembers the most recent clean
//! analysis of a project in `ResidentState`. When an edit leaves every module's `Mode::Interface`
//! hash and non-body declarations unchanged and modifies only monomorphic function or `test`
//! bodies, re-checks, specializes, closure-lowers, and ownership-checks only the edited modules'
//! functions in place while keeping cold-identical diagnostics, warnings, `SemanticIndex`, and IR.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::cache::Sha256;
use crate::syntax_codec::{self, Mode};

#[cfg(test)]
thread_local! {
    static LAST_FAST_HIT: std::cell::Cell<&'static str> = const { std::cell::Cell::new("none") };
}

#[cfg(test)]
fn note_hit(tag: &'static str) {
    LAST_FAST_HIT.with(|c| c.set(tag));
}

#[cfg(not(test))]
fn note_hit(_tag: &'static str) {}

pub(super) struct FastOutcome {
    pub(super) module: CheckedModule,
    pub(super) semantic: Option<semantic::SemanticIndex>,
    pub(super) copy_facts: Option<crate::ownership::CopyFacts>,
}

pub(super) struct SourceMeta {
    pub(super) input_key: [u8; 32],
    pub(super) module_identities: Vec<(String, String, bool)>,
    pub(super) user_text_hashes: Vec<[u8; 32]>,
}

impl SourceMeta {
    pub(super) fn build(
        inputs: &[crate::SourceInput<'_>],
        modules: &[ModuleInput<'_>],
        user_count: usize,
        warning_options: warnings::WarningOptions,
        opt_in_candidates: bool,
        contract_mode: contracts::ContractMode,
    ) -> Self {
        Self {
            input_key: inputs_key(inputs, warning_options, opt_in_candidates, contract_mode),
            module_identities: modules[..user_count]
                .iter()
                .map(|m| (m.name.to_owned(), m.namespace.to_owned(), m.entry))
                .collect(),
            user_text_hashes: inputs[..user_count]
                .iter()
                .map(|input| source_text_hash(input.text))
                .collect(),
        }
    }
}

pub(super) struct ResidentSnapshot {
    pub(super) module_hashes: Vec<([u8; 32], [u8; 32])>,
    pub(super) source_meta: Option<SourceMeta>,
    pub(super) user_programs: Vec<Program>,
    pub(super) user_count: usize,
    pub(super) decl_owner_source: Vec<usize>,
    pub(super) names: Names,
    pub(super) classes: Classes,
    pub(super) function_declarations: Vec<(String, FunctionDecl)>,
    pub(super) signatures: Vec<Scheme>,
    pub(super) default_reads: BTreeMap<usize, Vec<bool>>,
    pub(super) external_functions: BTreeMap<usize, HostImport>,
    pub(super) test_functions: BTreeMap<usize, usize>,
    pub(super) bench_functions: BTreeMap<usize, usize>,
    pub(super) cpu_levels: BTreeMap<usize, u8>,
    pub(super) inline_by_decl: BTreeMap<usize, crate::syntax::InlineHint>,
    pub(super) cold_by_decl: BTreeSet<usize>,
    pub(super) asserts_by_decl: BTreeMap<usize, Asserts>,
    pub(super) trusted_by_id: BTreeMap<usize, u8>,
    pub(super) abstract_fns: Vec<CheckedFunction>,
    /// Pre-`constants::fold` copies of `ModuleOrigin::User` functions so incremental
    /// `semantic::collect` preserves `const` and `const def` references (PB40).
    pub(super) semantic_user_fns: Vec<Option<CheckedFunction>>,
    pub(super) name_uses: Vec<Vec<(Span, NameTarget)>>,
    pub(super) fn_warnings: Vec<Vec<Diagnostic>>,
    pub(super) fn_borrows: Vec<Vec<Span>>,
    pub(super) fn_compounds: Vec<CompoundOwnershipMeta>,
    pub(super) call_targets: Vec<Vec<usize>>,
    pub(super) unused_private_by_source: BTreeMap<usize, Vec<Diagnostic>>,
    pub(super) copy_constraints: Vec<BTreeSet<String>>,
    pub(super) infer_facts: crate::ownership::CopyFacts,
    pub(super) saved_constants: constants::SavedConstants,
    pub(super) saved_spec: polymorph::SavedSpecializer,
    pub(super) saved_closures: closures::SavedClosures,
    pub(super) final_module: CheckedModule,
    pub(super) final_semantic: Option<semantic::SemanticIndex>,
    pub(super) ownership_facts: crate::ownership::CopyFacts,
    pub(super) summary_counts: [u64; crate::package_summary::COUNTERS],
}

impl ResidentSnapshot {
    pub(super) fn approx_bytes(&self) -> u64 {
        // Conservative upper-bound estimate per function (~3 KiB AST + metadata) for 1 GiB cap.
        (self.abstract_fns.len() as u64 + self.final_module.functions.len() as u64) * 3072
            + (self.user_programs.len() as u64) * 8192
    }

    pub(super) fn check_only_shell(&self) -> CheckedModule {
        CheckedModule {
            records: Vec::new(),
            unions: Vec::new(),
            functions: Vec::new(),
            entry: self.final_module.entry,
            tests: Vec::new(),
            benches: Vec::new(),
            warnings: self.final_module.warnings.clone(),
            user_drops: BTreeMap::new(),
            bench_drops: BTreeSet::new(),
            vtables: BTreeMap::new(),
            dyn_layouts: BTreeMap::new(),
            uses_dyn: self.final_module.uses_dyn,
            thread_bound: self.final_module.thread_bound,
            main_bound: self.final_module.main_bound,
            gpu: Default::default(),
            statics: BTreeMap::new(),
            effects: None,
            noncanonical: self.final_module.noncanonical.clone(),
            unchecked_unwraps: Vec::new(),
            generic_declarations: Vec::new(),
            extern_abis: BTreeMap::new(),
            link_libraries: BTreeMap::new(),
            link_frameworks: BTreeMap::new(),
            weak_symbols: BTreeSet::new(),
            compound_assigns: CompoundOwnershipMeta::default(),
            method_instances: BTreeMap::new(),
            objc: Default::default(),
            com: Default::default(),
            generic_recursive_children: std::sync::OnceLock::new(),
            refinement_entries: BTreeMap::new(),
        }
    }
}

pub(super) fn options_key(
    modules: &[ModuleInput<'_>],
    warning_options: warnings::WarningOptions,
    opt_in_candidates: bool,
    contract_mode: contracts::ContractMode,
) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.field("pb11-v2", &[2]);
    hash.field(
        "warnings",
        &[
            u8::from(warning_options.shadowing),
            u8::from(opt_in_candidates),
            contract_mode as u8,
        ],
    );
    match crate::package_summary::active_plan_digest() {
        Some(plan_digest) => hash.field("plan-reduced", &plan_digest),
        None => hash.field("plan-full", &[]),
    }
    hash.field("module-count", &(modules.len() as u64).to_le_bytes());
    for m in modules {
        hash.field("name", m.name.as_bytes());
        hash.field(
            "origin",
            &[match m.origin {
                ModuleOrigin::User => 0,
                ModuleOrigin::Std => 1,
            }],
        );
        hash.field("namespace", m.namespace.as_bytes());
        hash.field("entry", &[u8::from(m.entry)]);
        hash.field("edition", &m.edition.0.to_le_bytes());
        if let Some(pkg) = m.package {
            hash.field("pkg-name", pkg.name.as_bytes());
            hash.field("pkg-root", pkg.root.as_os_str().as_encoded_bytes());
        } else {
            hash.field("pkg-none", &[]);
        }
        if let Some(scope) = m.scope {
            scope.hash(&mut hash);
        }
        hash.field("orphan-dep", &[u8::from(m.orphan_as_dependency)]);
    }
    hash.finalize()
}

fn source_text_hash(text: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.field("source", text.as_bytes());
    hash.finalize()
}

fn inputs_key(
    inputs: &[crate::SourceInput<'_>],
    warning_options: warnings::WarningOptions,
    opt_in_candidates: bool,
    contract_mode: contracts::ContractMode,
) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.field("pb40-inputs-v1", &[1]);
    hash.field(
        "warnings",
        &[
            u8::from(warning_options.shadowing),
            u8::from(opt_in_candidates),
            contract_mode as u8,
        ],
    );
    match crate::package_summary::active_plan_digest() {
        Some(plan_digest) => hash.field("plan-reduced", &plan_digest),
        None => hash.field("plan-full", &[]),
    }
    hash.field("input-count", &(inputs.len() as u64).to_le_bytes());
    for input in inputs {
        hash.field("path", input.path.as_bytes());
        hash.field(
            "origin",
            &[match input.origin {
                ModuleOrigin::User => 0,
                ModuleOrigin::Std => 1,
            }],
        );
        hash.field("namespace", input.namespace.as_bytes());
        hash.field("edition", &input.edition.0.to_le_bytes());
        // E32: the target decides which declarations under `@cfg` the parse keeps.
        hash.field("target", input.target.cache_key().as_bytes());
        hash.field("orphan-dep", &[u8::from(input.orphan_as_dependency)]);
        if let Some(pkg) = input.package {
            hash.field("pkg-name", pkg.name.as_bytes());
            hash.field("pkg-root", pkg.root.as_os_str().as_encoded_bytes());
        } else {
            hash.field("pkg-none", &[]);
        }
        if let Some(scope) = input.scope {
            scope.hash(&mut hash);
        }
    }
    hash.finalize()
}

fn hash_user_program(prog: &Program, idx: usize) -> Option<([u8; 32], [u8; 32])> {
    let full = syntax_codec::encode(prog, idx, Mode::Full).ok()?;
    let iface = syntax_codec::encode(prog, idx, Mode::Interface).ok()?;
    let mut fh = Sha256::new();
    fh.field("full", &full);
    let mut ih = Sha256::new();
    ih.field("iface", &iface);
    Some((fh.finalize(), ih.finalize()))
}

pub(super) fn compute_module_hashes(
    modules: &[ModuleInput<'_>],
    user_count: usize,
    parallelism: Parallelism,
) -> Option<Vec<([u8; 32], [u8; 32])>> {
    let mut out = Vec::with_capacity(modules.len());
    let mut failed = false;
    let workers = parallelism.workers(user_count.max(1), 32);
    crate::parallel::ordered_for_each(
        user_count,
        workers,
        8,
        None,
        |idx| hash_user_program(modules[idx].program, idx),
        |_, outcome| {
            match outcome.get() {
                Some(pair) => out.push(pair),
                None => {
                    failed = true;
                    return ControlFlow::Break(());
                }
            }
            ControlFlow::Continue(())
        },
    );
    if failed {
        return None;
    }
    for (idx, module) in modules.iter().enumerate().skip(user_count) {
        let mut h = Sha256::new();
        h.field("std-idx", &(idx as u64).to_le_bytes());
        h.field("std-name", module.name.as_bytes());
        let d = h.finalize();
        out.push((d, d));
    }
    Some(out)
}

fn encoded_eq<T: syntax_codec::Wire>(a: &T, b: &T, source: usize, mode: Mode) -> bool {
    match (
        syntax_codec::encode_value(a, source, mode),
        syntax_codec::encode_value(b, source, mode),
    ) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

fn snapshot_has_refinements(snap: &ResidentSnapshot) -> bool {
    !snap.names.function_refinements.is_empty()
        || !snap.names.record_field_refinements.is_empty()
        || !snap.names.union_case_refinements.is_empty()
        || !snap.names.alias_try_make_specs.is_empty()
        || !snap.names.newtype_try_make_specs.is_empty()
        || !snap.names.newtype_containers.is_empty()
        || !snap.final_module.refinement_entries.is_empty()
        || snap
            .final_module
            .records
            .iter()
            .any(|r| r.newtype.is_some())
        || snap
            .fn_compounds
            .iter()
            .any(|c| !c.local_refinements.is_empty())
}

fn type_expr_has_refinement(ty: &crate::syntax::TypeExpr) -> bool {
    use crate::syntax::TypeExprKind;
    match &ty.kind {
        TypeExprKind::Refined(_) => true,
        TypeExprKind::Apply(_, args) => args.iter().any(type_expr_has_refinement),
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::List(inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner) => type_expr_has_refinement(inner),
        TypeExprKind::FixedArray(elem, _) => type_expr_has_refinement(elem),
        TypeExprKind::Tuple(items) => items.iter().any(type_expr_has_refinement),
        TypeExprKind::AnonymousUnion(items) => items.iter().any(type_expr_has_refinement),
        TypeExprKind::Function(params, ret) => {
            params.iter().any(type_expr_has_refinement) || type_expr_has_refinement(ret)
        }
        TypeExprKind::Named(_)
        | TypeExprKind::Variable(_)
        | TypeExprKind::Length(_)
        | TypeExprKind::ConstExpr(_)
        | TypeExprKind::Dyn(_) => false,
    }
}

fn expr_has_refinement_annotation(expr: &crate::syntax::Expr) -> bool {
    use crate::syntax::ExprKind;
    match &expr.kind {
        ExprKind::Block { bindings, result } => {
            bindings.iter().any(|b| {
                b.annotation.as_ref().is_some_and(type_expr_has_refinement)
                    || expr_has_refinement_annotation(&b.value)
                    || b.else_branch
                        .as_ref()
                        .is_some_and(|le| expr_has_refinement_annotation(&le.body))
            }) || expr_has_refinement_annotation(result)
        }
        ExprKind::Lambda(_, body) => expr_has_refinement_annotation(body),
        ExprKind::Cast(inner, ty) => {
            type_expr_has_refinement(ty) || expr_has_refinement_annotation(inner)
        }
        ExprKind::NewArray(ty, a, b) | ExprKind::NewList(ty, a, b) => {
            type_expr_has_refinement(ty)
                || expr_has_refinement_annotation(a)
                || expr_has_refinement_annotation(b)
        }
        ExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            expr_has_refinement_annotation(condition)
                || expr_has_refinement_annotation(then_branch)
                || expr_has_refinement_annotation(else_branch)
        }
        ExprKind::IfLet(il) => {
            expr_has_refinement_annotation(&il.value)
                || il
                    .guard
                    .as_ref()
                    .is_some_and(expr_has_refinement_annotation)
                || expr_has_refinement_annotation(&il.then_branch)
                || expr_has_refinement_annotation(&il.else_branch)
        }
        ExprKind::Match { value, arms, .. } => {
            expr_has_refinement_annotation(value)
                || arms.iter().any(|a| {
                    a.guard.as_ref().is_some_and(expr_has_refinement_annotation)
                        || expr_has_refinement_annotation(&a.body)
                })
        }
        ExprKind::Try(t) => {
            expr_has_refinement_annotation(&t.body)
                || t.arms.iter().any(|a| {
                    a.guard.as_ref().is_some_and(expr_has_refinement_annotation)
                        || expr_has_refinement_annotation(&a.body)
                })
                || t.finally
                    .as_ref()
                    .is_some_and(expr_has_refinement_annotation)
        }
        ExprKind::Call(callee, args) => {
            expr_has_refinement_annotation(callee)
                || args.iter().any(expr_has_refinement_annotation)
        }
        ExprKind::Binary(_, l, r)
        | ExprKind::Assign(l, r)
        | ExprKind::Index(l, r)
        | ExprKind::OptionalIndex(l, r)
        | ExprKind::PostfixAt(l, r)
        | ExprKind::OptionalPostfixAt(l, r)
        | ExprKind::OptionalPipe(l, r)
        | ExprKind::CompoundAssign {
            target: l,
            value: r,
            ..
        } => expr_has_refinement_annotation(l) || expr_has_refinement_annotation(r),
        ExprKind::Unary(_, e)
        | ExprKind::Field(e, _)
        | ExprKind::OptionalField(e, _)
        | ExprKind::Borrow(e, _, _)
        | ExprKind::Dereference(e, _)
        | ExprKind::Checked(e)
        | ExprKind::NewLiteral(e)
        | ExprKind::FromEnd(e)
        | ExprKind::ComputationBoundary(e) => expr_has_refinement_annotation(e),
        ExprKind::Return(opt) => opt.as_deref().is_some_and(expr_has_refinement_annotation),
        ExprKind::Array(es) | ExprKind::List(es) | ExprKind::Tuple(es) => {
            es.iter().any(expr_has_refinement_annotation)
        }
        ExprKind::Record { fields, .. } => fields
            .iter()
            .any(|f| expr_has_refinement_annotation(&f.value)),
        ExprKind::RecordUpdate { base, fields } => {
            expr_has_refinement_annotation(base)
                || fields
                    .iter()
                    .any(|f| expr_has_refinement_annotation(&f.value))
        }
        ExprKind::While { condition, body } => {
            expr_has_refinement_annotation(condition) || expr_has_refinement_annotation(body)
        }
        ExprKind::WhileLet(wl) => {
            expr_has_refinement_annotation(&wl.value)
                || wl
                    .guard
                    .as_ref()
                    .is_some_and(expr_has_refinement_annotation)
                || expr_has_refinement_annotation(&wl.body)
        }
        ExprKind::For { source, body, .. } => {
            expr_has_refinement_annotation(source) || expr_has_refinement_annotation(body)
        }
        ExprKind::Range {
            start,
            step,
            finish,
            ..
        } => {
            expr_has_refinement_annotation(start)
                || step.as_deref().is_some_and(expr_has_refinement_annotation)
                || expr_has_refinement_annotation(finish)
        }
        ExprKind::Slice { value, .. } | ExprKind::MultiIndex { value, .. } => {
            expr_has_refinement_annotation(value)
        }
        ExprKind::ArenaCyclic(ac) => {
            expr_has_refinement_annotation(&ac.arena)
                || ac.bindings.iter().any(|(_, ty, val)| {
                    ty.as_ref().is_some_and(type_expr_has_refinement)
                        || expr_has_refinement_annotation(val)
                })
                || ac
                    .result
                    .as_ref()
                    .is_some_and(expr_has_refinement_annotation)
        }
        ExprKind::TypeApply(callee, type_args) => {
            expr_has_refinement_annotation(callee) || type_args.iter().any(type_expr_has_refinement)
        }
        ExprKind::Routine(body) => expr_has_refinement_annotation(body),
        ExprKind::Select(arms) => arms.iter().any(|arm| {
            expr_has_refinement_annotation(&arm.body)
                || arm
                    .guard
                    .as_ref()
                    .is_some_and(expr_has_refinement_annotation)
                || match &arm.head {
                    crate::syntax::SelectHead::Recv { channel, .. } => {
                        expr_has_refinement_annotation(channel)
                    }
                    crate::syntax::SelectHead::Send { value, channel } => {
                        expr_has_refinement_annotation(value)
                            || expr_has_refinement_annotation(channel)
                    }
                    crate::syntax::SelectHead::Default => false,
                }
        }),
        ExprKind::Computation(_, block) => computation_block_has_refinement(block),
        ExprKind::Interpolated(interp) => interp
            .holes
            .iter()
            .any(|h| expr_has_refinement_annotation(&h.value)),
        _ => false,
    }
}

fn computation_block_has_refinement(block: &crate::syntax::ComputationBlock) -> bool {
    use crate::syntax::ComputationStatementKind;
    let binding_has = |b: &crate::syntax::Binding| {
        b.annotation.as_ref().is_some_and(type_expr_has_refinement)
            || expr_has_refinement_annotation(&b.value)
            || b.else_branch
                .as_ref()
                .is_some_and(|le| expr_has_refinement_annotation(&le.body))
    };
    block.statements.iter().any(|stmt| match &stmt.kind {
        ComputationStatementKind::Let(binding, _) => binding_has(binding),
        ComputationStatementKind::LetAnd(bindings) => bindings.iter().any(binding_has),
        ComputationStatementKind::Match(val, arms) => {
            expr_has_refinement_annotation(val)
                || arms.iter().any(|arm| {
                    arm.guard
                        .as_ref()
                        .is_some_and(expr_has_refinement_annotation)
                        || computation_block_has_refinement(&arm.body)
                })
        }
        ComputationStatementKind::Do(e)
        | ComputationStatementKind::Operation(_, e)
        | ComputationStatementKind::Expression(e) => expr_has_refinement_annotation(e),
        ComputationStatementKind::If(cond, yes, no) => {
            expr_has_refinement_annotation(cond)
                || computation_block_has_refinement(yes)
                || no.as_ref().is_some_and(computation_block_has_refinement)
        }
        ComputationStatementKind::IfLet(il) => {
            expr_has_refinement_annotation(&il.value)
                || il
                    .guard
                    .as_ref()
                    .is_some_and(expr_has_refinement_annotation)
                || computation_block_has_refinement(&il.then_branch)
                || il
                    .else_branch
                    .as_ref()
                    .is_some_and(computation_block_has_refinement)
        }
        ComputationStatementKind::For(_, src, body) => {
            expr_has_refinement_annotation(src) || computation_block_has_refinement(body)
        }
        ComputationStatementKind::While(cond, body) => {
            expr_has_refinement_annotation(cond) || computation_block_has_refinement(body)
        }
        ComputationStatementKind::WhileLet(wl) => {
            expr_has_refinement_annotation(&wl.value)
                || wl
                    .guard
                    .as_ref()
                    .is_some_and(expr_has_refinement_annotation)
                || computation_block_has_refinement(&wl.body)
        }
    })
}

fn program_has_refinements(prog: &Program) -> bool {
    prog.type_aliases
        .iter()
        .any(|a| a.newtype.is_some() || type_expr_has_refinement(&a.target))
        || prog
            .records
            .iter()
            .any(|r| r.fields.iter().any(|f| type_expr_has_refinement(&f.ty)))
        || prog.unions.iter().any(|u| {
            u.cases
                .iter()
                .any(|c| c.payload.as_ref().is_some_and(type_expr_has_refinement))
        })
        || prog.functions.iter().any(|f| {
            f.contracts.iter().any(|c| c.kind.is_static())
                || f.parameters.iter().any(|p| type_expr_has_refinement(&p.ty))
                || type_expr_has_refinement(&f.result)
                || expr_has_refinement_annotation(&f.body)
        })
        || prog
            .constants
            .iter()
            .any(|c| type_expr_has_refinement(&c.ty) || expr_has_refinement_annotation(&c.value))
        || prog
            .tests
            .iter()
            .any(|t| expr_has_refinement_annotation(&t.body))
}

fn module_body_only_eligible(new_prog: &Program, old_prog: &Program, source: usize) -> bool {
    new_prog.source_kind == old_prog.source_kind
        && !program_has_refinements(new_prog)
        && !program_has_refinements(old_prog)
        && new_prog.classes.is_empty()
        && old_prog.classes.is_empty()
        && new_prog.instances.is_empty()
        && old_prog.instances.is_empty()
        && new_prog.extern_classes.is_empty()
        && old_prog.extern_classes.is_empty()
        && new_prog.extern_protocols.is_empty()
        && old_prog.extern_protocols.is_empty()
        && new_prog.extern_interfaces.is_empty()
        && old_prog.extern_interfaces.is_empty()
        && new_prog.records.iter().all(|r| r.soa.is_none())
        && old_prog.records.iter().all(|r| r.soa.is_none())
        && new_prog.active_patterns.is_empty()
        && old_prog.active_patterns.is_empty()
        && new_prog.effect_attributes.is_empty()
        && old_prog.effect_attributes.is_empty()
        && new_prog.entry.is_none()
        && old_prog.entry.is_none()
        && encoded_eq(&new_prog.constants, &old_prog.constants, source, Mode::Full)
        && new_prog.functions.len() == old_prog.functions.len()
        && new_prog.tests.len() == old_prog.tests.len()
        && new_prog
            .tests
            .iter()
            .zip(&old_prog.tests)
            .all(|(a, b)| a.name == b.name)
        && new_prog
            .functions
            .iter()
            .zip(&old_prog.functions)
            .all(|(nf, of)| {
                nf.constant == of.constant
                    && (!nf.constant || encoded_eq(nf, of, source, Mode::Full))
                    && nf.contracts.is_empty()
                    && of.contracts.is_empty()
                    && nf.name.text == of.name.text
                    && nf.recursion.is_some() == of.recursion.is_some()
            })
        && encoded_eq(&new_prog.records, &old_prog.records, source, Mode::Full)
        && encoded_eq(&new_prog.unions, &old_prog.unions, source, Mode::Full)
        && encoded_eq(
            &new_prog.type_aliases,
            &old_prog.type_aliases,
            source,
            Mode::Full,
        )
        && encoded_eq(
            &new_prog.extern_types,
            &old_prog.extern_types,
            source,
            Mode::Full,
        )
        && encoded_eq(&new_prog.externs, &old_prog.externs, source, Mode::Full)
        && encoded_eq(&new_prog.benches, &old_prog.benches, source, Mode::Full)
        && encoded_eq(
            &new_prog.cpu_attributes,
            &old_prog.cpu_attributes,
            source,
            Mode::Full,
        )
        && encoded_eq(
            &new_prog.codegen_attributes,
            &old_prog.codegen_attributes,
            source,
            Mode::Full,
        )
        && new_prog.extern_categories.is_empty()
        && old_prog.extern_categories.is_empty()
        && new_prog.dyn_types.is_empty()
        && old_prog.dyn_types.is_empty()
        && new_prog.uses_anonymous_unions == old_prog.uses_anonymous_unions
}

/// Whether `new_prog`'s `Mode::Interface` differs from `old_prog` (`old_iface`) solely in
/// source-written parameter names of non-pure, non-const, region-free functions without duplicate
/// parameter names (e.g. prefixing an unused parameter `b` with `_b`, PB40). Parameter names are
/// not part of `Scheme` or cross-module calls, so re-checking the edited monomorphic function
/// preserves cold-identical diagnostics, semantics, and IR.
fn param_names_only_iface_match(
    new_prog: &Program,
    old_prog: &Program,
    source: usize,
    old_iface: [u8; 32],
) -> bool {
    if new_prog.functions.len() != old_prog.functions.len() {
        return false;
    }
    let mut normalized = new_prog.clone();
    for (nf, of) in normalized.functions.iter_mut().zip(&old_prog.functions) {
        if nf.parameters.len() != of.parameters.len() {
            return false;
        }
        let mut user_renamed = false;
        for (np, op) in nf.parameters.iter().zip(&of.parameters) {
            match (np.name.provenance, op.name.provenance) {
                (Provenance::Generated, Provenance::Generated) => {}
                (Provenance::User, Provenance::User) => {
                    if np.name.text != op.name.text {
                        user_renamed = true;
                    }
                }
                _ => return false,
            }
        }
        if !user_renamed {
            continue;
        }
        if nf.pure
            || of.pure
            || nf.constant
            || of.constant
            || !nf.regions.is_empty()
            || !of.regions.is_empty()
        {
            return false;
        }
        let mut seen = BTreeSet::new();
        for np in &nf.parameters {
            if np.name.text != "_" && !seen.insert(np.name.text.as_str()) {
                return false;
            }
        }
        for (np, op) in nf.parameters.iter_mut().zip(&of.parameters) {
            if np.name.provenance == Provenance::User {
                np.name = op.name.clone();
            }
        }
    }
    let Ok(iface) = syntax_codec::encode(&normalized, source, Mode::Interface) else {
        return false;
    };
    let mut ih = Sha256::new();
    ih.field("iface", &iface);
    ih.finalize() == old_iface
}

const MAX_CHANGED_MODULES: usize = 8;

#[allow(clippy::too_many_arguments)]
pub(super) fn try_reuse_or_update(
    modules: &[ModuleInput<'_>],
    source_inputs: Option<&[crate::SourceInput<'_>]>,
    warning_options: warnings::WarningOptions,
    wants_semantic: bool,
    capture: Option<&mut kg_capture::Capture>,
    opt_in_candidates: bool,
    wants_copy_facts: bool,
    contract_mode: contracts::ContractMode,
    embedded_std_from: Option<usize>,
    parallelism: Parallelism,
) -> Option<FastOutcome> {
    if contract_mode != contracts::ContractMode::Check {
        return None;
    }
    let user_count = embedded_std_from.unwrap_or_else(|| {
        modules
            .iter()
            .position(|m| m.origin == ModuleOrigin::Std)
            .unwrap_or(modules.len())
    });
    if !modules[..user_count]
        .iter()
        .all(|m| m.origin == ModuleOrigin::User)
        || !modules[user_count..]
            .iter()
            .all(|m| m.origin == ModuleOrigin::Std)
    {
        return None;
    }
    let key = options_key(modules, warning_options, opt_in_candidates, contract_mode);
    let mut snap: Box<ResidentSnapshot> = crate::resident::take_analysis_snapshot(&key)?;
    let restore = |snap: Box<ResidentSnapshot>| {
        let bytes = snap.approx_bytes();
        crate::resident::put_analysis_snapshot(key, bytes, snap);
    };
    let Some(hashes) = compute_module_hashes(modules, user_count, parallelism) else {
        restore(snap);
        return None;
    };
    if hashes.len() != snap.module_hashes.len() || user_count != snap.user_count {
        restore(snap);
        return None;
    }
    let mut changed_sources = Vec::new();
    let mut iface_changed = Vec::new();
    for (idx, &(full, iface)) in hashes.iter().enumerate() {
        let (old_full, old_iface) = snap.module_hashes[idx];
        if iface != old_iface {
            iface_changed.push((idx, old_iface));
            changed_sources.push(idx);
        } else if full != old_full {
            changed_sources.push(idx);
        }
    }
    let wants_capture = capture.is_some();
    // Zero-edit exact match!
    if changed_sources.is_empty() {
        if wants_semantic && snap.final_semantic.is_none() {
            snap.final_semantic = Some(collect_snapshot_semantic(&mut snap, modules));
        }
        if let Some(cap) = capture {
            fill_capture_from_snapshot(&mut snap, modules, cap);
        }
        crate::package_summary::set_counts(snap.summary_counts);
        note_hit("warm-zero-edit");
        let out = build_fast_outcome(&snap, wants_semantic, wants_copy_facts);
        restore(snap);
        return Some(out);
    }
    if changed_sources.len() > MAX_CHANGED_MODULES
        || changed_sources.iter().any(|&idx| idx >= user_count)
    {
        note_hit("miss-too-many-modules");
        restore(snap);
        return None;
    }
    for (src, old_iface) in iface_changed {
        if !param_names_only_iface_match(
            modules[src].program,
            &snap.user_programs[src],
            src,
            old_iface,
        ) {
            restore(snap);
            return None;
        }
    }
    if snapshot_has_refinements(&snap) {
        note_hit("miss-refinement-snapshot");
        restore(snap);
        return None;
    }
    for &src in &changed_sources {
        if !module_body_only_eligible(modules[src].program, &snap.user_programs[src], src) {
            note_hit("miss-module-not-body-only");
            restore(snap);
            return None;
        }
    }
    // Attempt in-place monomorphic body update; if any check declines, `snap` is dropped and
    // caller runs the full cold path (which will record a fresh snapshot).
    let mut old_user_programs = std::mem::take(&mut snap.user_programs);
    let updated = update_in_place(
        &mut snap,
        &old_user_programs,
        modules,
        &hashes,
        &changed_sources,
        wants_semantic || wants_capture,
    );
    if updated.is_none() {
        crate::package_summary::reset_counts();
        return None;
    }
    for &src in &changed_sources {
        old_user_programs[src] = modules[src].program.clone();
    }
    snap.user_programs = old_user_programs;
    snap.source_meta = source_inputs.map(|inputs| {
        SourceMeta::build(
            inputs,
            modules,
            user_count,
            warning_options,
            opt_in_candidates,
            contract_mode,
        )
    });
    crate::package_summary::reset_counts();
    note_snapshot_counts(&mut snap);
    snap.summary_counts = crate::package_summary::counts();
    note_hit("incremental-body-edit");
    if let Some(cap) = capture {
        fill_capture_from_snapshot(&mut snap, modules, cap);
    }
    let out = build_fast_outcome(&snap, wants_semantic, wants_copy_facts);
    let bytes = snap.approx_bytes();
    crate::resident::put_analysis_snapshot(key, bytes, snap);
    Some(out)
}

/// Source-hash-driven diagnostics-only fast path for LSP quick-fix and `source.fixAll`
/// verification (PB40): parses and hashes only user files whose text changed, skips decoding
/// unchanged user and std ASTs, and skips building `SemanticIndex`, `CopyFacts`, or cloning
/// `CheckedModule`. Returns `None` when no matching snapshot exists or the edit requires full
/// cold analysis.
#[allow(clippy::type_complexity)]
pub(super) fn try_reuse_or_update_inputs(
    inputs: &[crate::SourceInput<'_>],
    opt_in_candidates: bool,
    embedded_std_from: Option<usize>,
    mut parse_one: impl FnMut(
        usize,
        &crate::SourceInput<'_>,
    ) -> Result<((String, String, bool), Program), Vec<Diagnostic>>,
) -> Option<Result<Vec<Diagnostic>, DiagnosticSet>> {
    if !crate::resident::is_active() || crate::resident::is_reduced() {
        return None;
    }
    let user_count = embedded_std_from.unwrap_or_else(|| {
        inputs
            .iter()
            .position(|input| input.origin == ModuleOrigin::Std)
            .unwrap_or(inputs.len())
    });
    if !inputs[..user_count]
        .iter()
        .all(|input| input.origin == ModuleOrigin::User)
        || !inputs[user_count..]
            .iter()
            .all(|input| input.origin == ModuleOrigin::Std)
    {
        return None;
    }
    let warning_options = warnings::WarningOptions::default();
    let contract_mode = contracts::ContractMode::Check;
    let want_key = inputs_key(inputs, warning_options, opt_in_candidates, contract_mode);
    let (snap_key, mut snap) =
        crate::resident::take_analysis_snapshot_matching::<ResidentSnapshot>(|snap| {
            snap.source_meta
                .as_ref()
                .is_some_and(|meta| meta.input_key == want_key)
        })?;
    let restore = |snap: Box<ResidentSnapshot>| {
        let bytes = snap.approx_bytes();
        crate::resident::put_analysis_snapshot(snap_key, bytes, snap);
    };
    if snap.user_count != user_count || snap.module_hashes.len() != inputs.len() {
        restore(snap);
        return None;
    }
    let new_text_hashes: Vec<[u8; 32]> = inputs[..user_count]
        .iter()
        .map(|input| source_text_hash(input.text))
        .collect();
    let changed_sources: Vec<usize> = {
        let meta = snap.source_meta.as_ref().expect("matched source_meta");
        if meta.user_text_hashes.len() != user_count || meta.module_identities.len() != user_count {
            restore(snap);
            return None;
        }
        new_text_hashes
            .iter()
            .zip(&meta.user_text_hashes)
            .enumerate()
            .filter_map(|(idx, (new_h, old_h))| (new_h != old_h).then_some(idx))
            .collect()
    };
    if changed_sources.is_empty() {
        crate::package_summary::set_counts(snap.summary_counts);
        note_hit("warm-zero-edit");
        let warnings = snap.final_module.warnings.clone();
        restore(snap);
        return Some(Ok(warnings));
    }
    if changed_sources.len() > MAX_CHANGED_MODULES {
        note_hit("miss-too-many-modules");
        restore(snap);
        return None;
    }
    // Parse only the modified user sources in source order. Every unchanged source already parsed
    // cleanly when `snap` was recorded, so any parse error here is identical to a full parse.
    let mut parsed_changed: BTreeMap<usize, Program> = BTreeMap::new();
    let mut parse_diagnostics = Diagnostics::new(0);
    for &src in &changed_sources {
        if parse_diagnostics.is_full() {
            break;
        }
        match parse_one(src, &inputs[src]) {
            Ok((identity, program)) => {
                let meta = snap.source_meta.as_ref().expect("matched source_meta");
                if identity != meta.module_identities[src] {
                    restore(snap);
                    return None;
                }
                parsed_changed.insert(src, program);
            }
            Err(errors) => parse_diagnostics.extend(errors),
        }
    }
    if !parse_diagnostics.is_empty() {
        restore(snap);
        let mut set = parse_diagnostics.finish();
        crate::hints::annotate(&mut set, inputs);
        return Some(Err(set));
    }
    // Compute AST hashes and check body/parameter-name eligibility only for changed sources.
    let mut new_hashes = snap.module_hashes.clone();
    let mut ast_changed = Vec::new();
    for &src in &changed_sources {
        let prog = &parsed_changed[&src];
        let meta = snap.source_meta.as_ref().expect("matched source_meta");
        let (ref name, ref namespace, entry) = meta.module_identities[src];
        let single = ModuleInput {
            name,
            program: prog,
            origin: inputs[src].origin,
            namespace,
            entry,
            edition: inputs[src].edition,
            package: inputs[src].package,
            scope: inputs[src].scope,
            orphan_as_dependency: false,
        };
        if !warnings::deprecations(std::slice::from_ref(&single)).is_empty() {
            restore(snap);
            return None;
        }
        let Some((full, iface)) = hash_user_program(prog, src) else {
            restore(snap);
            return None;
        };
        let (old_full, old_iface) = snap.module_hashes[src];
        if iface != old_iface
            && !param_names_only_iface_match(prog, &snap.user_programs[src], src, old_iface)
        {
            restore(snap);
            return None;
        }
        if iface != old_iface || full != old_full {
            if !module_body_only_eligible(prog, &snap.user_programs[src], src) {
                note_hit("miss-module-not-body-only");
                restore(snap);
                return None;
            }
            new_hashes[src] = (full, iface);
            ast_changed.push(src);
        }
    }
    if ast_changed.is_empty() {
        if let Some(meta) = snap.source_meta.as_mut() {
            meta.user_text_hashes = new_text_hashes;
        }
        crate::package_summary::set_counts(snap.summary_counts);
        note_hit("warm-zero-edit");
        let warnings = snap.final_module.warnings.clone();
        restore(snap);
        return Some(Ok(warnings));
    }
    if snapshot_has_refinements(&snap) {
        note_hit("miss-refinement-snapshot");
        restore(snap);
        return None;
    }
    let mut meta = snap.source_meta.take().expect("matched source_meta");
    let mut old_user_programs = std::mem::take(&mut snap.user_programs);
    let updated = {
        let user_modules: Vec<ModuleInput<'_>> = (0..user_count)
            .map(|idx| {
                let (ref name, ref namespace, entry) = meta.module_identities[idx];
                let program = parsed_changed.get(&idx).unwrap_or(&old_user_programs[idx]);
                ModuleInput {
                    name,
                    program,
                    origin: inputs[idx].origin,
                    namespace,
                    entry,
                    edition: inputs[idx].edition,
                    package: inputs[idx].package,
                    scope: inputs[idx].scope,
                    orphan_as_dependency: false,
                }
            })
            .collect();
        update_in_place(
            &mut snap,
            &old_user_programs,
            &user_modules,
            &new_hashes,
            &ast_changed,
            false,
        )
    };
    if updated.is_none() {
        crate::package_summary::reset_counts();
        return None;
    }
    for (src, prog) in parsed_changed {
        old_user_programs[src] = prog;
    }
    meta.user_text_hashes = new_text_hashes;
    snap.user_programs = old_user_programs;
    snap.source_meta = Some(meta);
    crate::package_summary::reset_counts();
    note_snapshot_counts(&mut snap);
    snap.summary_counts = crate::package_summary::counts();
    note_hit("incremental-body-edit");
    let warnings = snap.final_module.warnings.clone();
    restore(snap);
    Some(Ok(warnings))
}

/// Computes and notes the exact whole-program `package_summary::Counter` values for `snap` so a
/// resident incremental hit on a reduced program validates `Summary::accept` soundly (PB29 Phase 4).
fn note_snapshot_counts(snap: &mut ResidentSnapshot) {
    use crate::package_summary::{Counter, note};
    note(
        Counter::Specializations,
        snap.saved_spec
            .requests
            .len()
            .saturating_sub(snap.saved_spec.base_count),
    );
    note(
        Counter::StaticBytes,
        constants::total_static_bytes(&snap.final_module.statics, &snap.final_module.types()),
    );
    if crate::gpu_devices::uses_devices(&snap.final_module) {
        note(Counter::DeviceBackends, 1);
    }
    if snap
        .abstract_fns
        .iter()
        .any(|f| f.origin.pure || f.origin.pure_values || !f.contracts.is_empty())
    {
        let mut full_abstract = CheckedModule {
            records: std::mem::take(&mut snap.final_module.records),
            unions: std::mem::take(&mut snap.final_module.unions),
            functions: std::mem::take(&mut snap.abstract_fns),
            ..snap.check_only_shell()
        };
        if full_abstract
            .functions
            .iter()
            .any(|f| f.origin.pure || f.origin.pure_values)
        {
            let _ = pure_rules::validate_templates(&full_abstract);
        }
        if full_abstract
            .functions
            .iter()
            .any(|f| !f.contracts.is_empty())
        {
            let _ = contracts::validate_templates(&full_abstract);
        }
        snap.final_module.records = std::mem::take(&mut full_abstract.records);
        snap.final_module.unions = std::mem::take(&mut full_abstract.unions);
        snap.abstract_fns = std::mem::take(&mut full_abstract.functions);
    }
    if snap
        .final_module
        .functions
        .iter()
        .any(|f| f.origin.pure || f.origin.pure_values)
    {
        let _ = pure_rules::validate(&snap.final_module);
    }
    if snap
        .final_module
        .functions
        .iter()
        .any(|f| !f.contracts.is_empty())
    {
        let _ = contracts::validate_purity(&snap.final_module);
        let _ = contracts::validate_writes(&snap.final_module);
    }
    let _ = domain_rules::validate(&snap.final_module);
    note(Counter::EffectChecks, 1);
    let _ = pinned_rules::validate(&snap.final_module);
}

fn fill_capture_from_snapshot(
    snap: &mut ResidentSnapshot,
    modules: &[ModuleInput<'_>],
    capture: &mut kg_capture::Capture,
) {
    let types = TypeContext {
        records: &snap.final_module.records,
        unions: &snap.final_module.unions,
    };
    capture.type_uses = match snap.final_semantic.as_ref() {
        Some(sem) => semantic::type_uses_from_index(sem),
        None => semantic::collect_type_uses(
            modules,
            &snap.abstract_fns,
            &snap.name_uses,
            &snap.names,
            types,
            None,
        ),
    };
    let tests = snap
        .test_functions
        .iter()
        .map(|(&function, &index)| CheckedTest {
            function,
            ..snap.final_module.tests[index].clone()
        })
        .collect();
    let benches = snap
        .bench_functions
        .iter()
        .map(|(&function, &index)| CheckedBench {
            function,
            ..snap.final_module.benches[index].clone()
        })
        .collect();
    let mut temp_mod = CheckedModule {
        records: std::mem::take(&mut snap.final_module.records),
        unions: std::mem::take(&mut snap.final_module.unions),
        functions: std::mem::take(&mut snap.abstract_fns),
        tests,
        benches,
        ..snap.check_only_shell()
    };
    kg_capture::collect_abstract(
        capture,
        &kg_capture::Abstract {
            modules,
            module: &temp_mod,
            names: &snap.names,
            classes: &snap.classes,
            references: &snap.call_targets,
        },
    );
    snap.final_module.records = std::mem::take(&mut temp_mod.records);
    snap.final_module.unions = std::mem::take(&mut temp_mod.unions);
    snap.abstract_fns = std::mem::take(&mut temp_mod.functions);
}

fn build_fast_outcome(
    snap: &ResidentSnapshot,
    indexing: bool,
    wants_copy_facts: bool,
) -> FastOutcome {
    let module = if crate::resident::is_check_only() {
        snap.check_only_shell()
    } else {
        snap.final_module.clone()
    };
    FastOutcome {
        module,
        semantic: indexing.then(|| snap.final_semantic.clone()).flatten(),
        copy_facts: wants_copy_facts.then(|| snap.ownership_facts.clone()),
    }
}

fn update_in_place(
    snap: &mut ResidentSnapshot,
    old_user_programs: &[Program],
    modules: &[ModuleInput<'_>],
    new_hashes: &[([u8; 32], [u8; 32])],
    changed_sources: &[usize],
    indexing: bool,
) -> Option<()> {
    // Collect declaration IDs owned by each changed source, updating `function_declarations` and
    // span-bearing metadata (`names.declared`, `names.functions`, `tests`).
    let mut changed_decls = Vec::new();
    let mut mono_updates_decls = Vec::new();
    for &src in changed_sources {
        let new_prog = modules[src].program;
        let old_prog = &old_user_programs[src];
        let mut fn_cursor = 0usize;
        let mut test_cursor = 0usize;
        for (decl_id, &owner_src) in snap.decl_owner_source.iter().enumerate() {
            if owner_src != src {
                continue;
            }
            if let Some(&test_idx) = snap.test_functions.get(&decl_id) {
                let test = new_prog.tests.get(test_cursor)?;
                test_cursor += 1;
                snap.final_module.tests[test_idx].span = test.name_span;
                snap.function_declarations[decl_id].1 = FunctionDecl {
                    doc: None,
                    name: Ident {
                        text: format!("$test.{test_idx}"),
                        span: test.name_span,
                        provenance: Provenance::Generated,
                    },
                    type_parameters: Vec::new(),
                    regions: Vec::new(),
                    recursion: None,
                    visibility: Visibility::Private,
                    exported: false,
                    constant: false,
                    pure: false,
                    parameters: Vec::new(),
                    result: TypeExpr {
                        kind: TypeExprKind::Named("unit".into()),
                        span: test.body.span,
                    },
                    constraints: Vec::new(),
                    body: test.body.clone(),
                    contracts: Vec::new(),
                };
                changed_decls.push(decl_id);
                mono_updates_decls.push(decl_id);
            } else if !snap.bench_functions.contains_key(&decl_id)
                && !snap.external_functions.contains_key(&decl_id)
                && !snap.names.constants.contains(&decl_id)
            {
                let new_fn = new_prog.functions.get(fn_cursor)?;
                let old_fn = old_prog.functions.get(fn_cursor)?;
                fn_cursor += 1;
                let is_generic = !snap.signatures[decl_id].variables.is_empty()
                    || !snap.signatures[decl_id].constraints.is_empty()
                    || !snap.signatures[decl_id].members.is_empty();
                // Generic functions cannot change their bodies on the fast path; if a generic
                // function sits above the edit (e.g. `twice`), `Mode::Full` is identical and we
                // skip touching it completely! If its spans shifted or body changed, fall back.
                if is_generic {
                    if !encoded_eq(new_fn, old_fn, src, Mode::Full) {
                        return None;
                    }
                    continue;
                }
                // If an ordinary monomorphic function is completely identical in `Mode::Full`
                // (e.g. functions above the edited one in the same file!), skip re-checking it too!
                if encoded_eq(new_fn, old_fn, src, Mode::Full) {
                    continue;
                }
                snap.names.declared[decl_id].parameters =
                    new_fn.parameters.iter().map(|p| p.ty.span).collect();
                snap.function_declarations[decl_id].1 = new_fn.clone();
                changed_decls.push(decl_id);
                mono_updates_decls.push(decl_id);
            }
        }
    }

    // Re-check and `finish` ONLY `changed_decls`!
    let types = TypeContext {
        records: &snap.final_module.records,
        unions: &snap.final_module.unions,
    };
    let function_names = warnings::function_names(&snap.names);
    let active_empty = BTreeMap::new();
    let ctx = BodyCheckContext {
        signatures: &snap.signatures,
        names: &snap.names,
        types,
        classes: &snap.classes,
        indexing: true,
        active_results: &active_empty,
        default_reads: &snap.default_reads,
        external_functions: &snap.external_functions,
        test_functions: &snap.test_functions,
        bench_functions: &snap.bench_functions,
        cpu_levels: &snap.cpu_levels,
        inline_by_decl: &snap.inline_by_decl,
        cold_by_decl: &snap.cold_by_decl,
        asserts_by_decl: &snap.asserts_by_decl,
        trusted_by_id: &snap.trusted_by_id,
    };
    let zstring_present = snap.names.records.contains_key("ZString.ZString");
    let zutf8_present = snap.names.records.contains_key("ZUtf8String.ZUtf8String");
    if snap
        .names
        .objc_object_used
        .load(std::sync::atomic::Ordering::Relaxed)
        || snap
            .names
            .com_iunknown_used
            .load(std::sync::atomic::Ordering::Relaxed)
    {
        return None;
    }
    for &decl_id in &changed_decls {
        let (recovered, checked, checker) =
            ctx.check_one(decl_id, &mut snap.function_declarations[decl_id])?;
        if snap
            .names
            .objc_object_used
            .load(std::sync::atomic::Ordering::Relaxed)
            || snap
                .names
                .com_iunknown_used
                .load(std::sync::atomic::Ordering::Relaxed)
        {
            return None;
        }
        if !recovered.is_empty() || checker.poisoned || !checker.members.is_empty() {
            return None;
        }
        let Ok(func) = checked else {
            return None;
        };
        let (mut finished_fn, name_use, warns, finish_err, borrows, comps) =
            ctx.finish_one(func, checker, &function_names);
        if finish_err.is_some() {
            return None;
        }
        if (zstring_present
            && validate_zstring_literals(std::slice::from_ref(&finished_fn)).is_err())
            || validate_objc_literals(std::slice::from_ref(&finished_fn)).is_err()
            || (zutf8_present
                && validate_zutf8string_literals(std::slice::from_ref(&finished_fn)).is_err())
        {
            return None;
        }
        let pre_fold_fn =
            (finished_fn.origin.module == ModuleOrigin::User).then(|| finished_fn.clone());
        constants::fold_single_in_place(
            &mut finished_fn,
            &snap.saved_constants,
            &snap.final_module.statics,
        )?;
        // Reject if a new `ZString`/`ZUtf8String` literal lowering into `statics` would be needed.
        if (zstring_present || zutf8_present) && mentions_zstring_literal(&finished_fn.body) {
            return None;
        }
        let call_edges = recursion::single_references(
            &finished_fn.body,
            &snap.classes,
            &snap.names,
            &types,
            decl_id,
        )
        .ok()?;
        snap.abstract_fns[decl_id] = finished_fn;
        if let Some(slot) = snap.semantic_user_fns.get_mut(decl_id) {
            *slot = pre_fold_fn;
        }
        snap.name_uses[decl_id] = name_use;
        snap.fn_warnings[decl_id] = warns;
        snap.fn_borrows[decl_id] = borrows;
        snap.fn_compounds[decl_id] = comps;
        snap.call_targets[decl_id] = call_edges;
    }

    if !changed_decls.is_empty() {
        recursion::check_graph_only(
            &snap.abstract_fns,
            &snap.function_declarations,
            &snap.call_targets,
        )
        .ok()?;
    }

    // Recompute module-local `unused_private` for `changed_sources`.
    for &src in changed_sources {
        let mod_fns = snap
            .decl_owner_source
            .iter()
            .enumerate()
            .filter(|&(_, &owner)| owner == src)
            .map(|(id, _)| (id, &snap.abstract_fns[id]));
        let unused = warnings::unused_private_subset(
            mod_fns,
            &snap.function_declarations,
            std::slice::from_ref(&modules[src]),
            &snap.names,
            types,
            &snap.call_targets,
            snap.abstract_fns
                .iter()
                .position(|f| f.module == modules[src].name && f.name == "main")
                .filter(|_| modules[src].entry),
        );
        snap.unused_private_by_source.insert(src, unused);
    }

    // Rebuild compound_assigns, noncanonical, unchecked_unwraps on abstract module view.
    let mut compound_assigns = CompoundOwnershipMeta::default();
    for comps in &snap.fn_compounds {
        compound_assigns.extend(comps.clone());
    }
    let all_borrows: Vec<Span> = snap.fn_borrows.iter().flatten().copied().collect();
    let root_source_editions: BTreeMap<usize, Edition> = modules
        .iter()
        .enumerate()
        .filter(|(_, input)| input.origin == ModuleOrigin::User && input.package.is_none())
        .map(|(source, input)| (source, input.edition))
        .collect();
    let root_sources: BTreeSet<usize> = root_source_editions.keys().copied().collect();
    let noncanonical = root_noncanonical(modules, &all_borrows);
    let abstract_entry = modules
        .iter()
        .find(|m| {
            m.origin == ModuleOrigin::User
                && m.entry
                && matches!(m.program.source_kind, None | Some(SourceKind::Code))
        })
        .and_then(|m| snap.names.local_function(m.name, "main"));
    let unchecked_unwraps = warnings::collect_unchecked_unwraps(
        &snap.abstract_fns,
        &root_sources,
        &snap.names.constants,
        abstract_entry,
    );

    if !changed_decls.is_empty() {
        // Check template-level rules and abstract ownership (`infer = true`) on `changed_decls`.
        let mut full_abstract = CheckedModule {
            records: std::mem::take(&mut snap.final_module.records),
            unions: std::mem::take(&mut snap.final_module.unions),
            functions: std::mem::take(&mut snap.abstract_fns),
            compound_assigns: compound_assigns.clone(),
            ..snap.check_only_shell()
        };
        full_abstract.method_instances = snap.classes.method_instances(
            changed_decls.iter().map(|&id| &full_abstract.functions[id]),
            &full_abstract.types(),
        );
        let template_ok = validate_callbacks(&full_abstract).is_ok()
            && !crate::gpu_devices::uses_devices(&full_abstract)
            && (!full_abstract
                .functions
                .iter()
                .any(|f| f.origin.pure || f.origin.pure_values)
                || pure_rules::validate_templates(&full_abstract).is_empty())
            && (!full_abstract
                .functions
                .iter()
                .any(|f| !f.contracts.is_empty())
                || contracts::validate_templates(&full_abstract).is_empty())
            && regions::validate_contract_calls(&full_abstract).is_ok();
        let inferred = if template_ok {
            Some(crate::ownership::check_subset_with_facts(
                &full_abstract,
                &changed_decls,
                true,
                &snap.infer_facts,
            ))
        } else {
            None
        };
        snap.final_module.records = std::mem::take(&mut full_abstract.records);
        snap.final_module.unions = std::mem::take(&mut full_abstract.unions);
        snap.abstract_fns = std::mem::take(&mut full_abstract.functions);
        let (inferred, _) = inferred?.ok()?;
        for (id, set) in inferred {
            if set != snap.copy_constraints[id] {
                return None;
            }
        }
    }

    // Incremental `specialize` + `closures::lower` for `mono_updates_decls`.
    if !mono_updates_decls.is_empty() {
        let spec_count = snap.saved_spec.requests.len();
        let mut updates = Vec::with_capacity(mono_updates_decls.len());
        for &decl_id in &mono_updates_decls {
            let &spec_id = snap.saved_spec.keys.get(&(decl_id, Vec::new()))?;
            let old_generic = polymorph::generic_callees_in_order(
                &snap.final_module.functions[spec_id].body,
                snap.saved_spec.base_count,
                spec_count,
            );
            updates.push((decl_id, snap.abstract_fns[decl_id].clone(), old_generic));
        }
        let specialized = polymorph::reinstantiate_monomorphic(
            &mut snap.saved_spec,
            &snap.classes,
            &snap.names,
            &snap.final_module.records,
            &snap.final_module.unions,
            &snap.final_module.user_drops,
            &compound_assigns.scoped_exclusive_lambdas,
            &updates,
        )?;
        let types = TypeContext {
            records: &snap.final_module.records,
            unions: &snap.final_module.unions,
        };
        let mut post_updates: Vec<(usize, CheckedFunction)> = Vec::new();
        for (spec_id, mut spec_fn) in specialized {
            snap.saved_spec.call_graph[spec_id] =
                recursion::specialized_edges(&spec_fn, spec_count);
            let lifted = closures::relower_function_in_place(
                &snap.saved_closures,
                spec_id,
                &mut spec_fn,
                &types,
                &compound_assigns.exclusive_capture_borrows,
            )?;
            post_updates.push((spec_id, spec_fn));
            post_updates.extend(lifted);
        }
        // Verify fact-neutrality BEFORE committing, then install and run concrete ownership check!
        for &(fid, ref new_fn) in &post_updates {
            let old_fn = &snap.final_module.functions[fid];
            if !crate::ownership::is_fact_neutral_pair(
                &snap.final_module,
                fid,
                old_fn,
                new_fn,
                &compound_assigns,
                &snap.ownership_facts,
            ) {
                return None;
            }
        }
        let mut changed_post_ids = Vec::with_capacity(post_updates.len());
        for (fid, new_fn) in post_updates {
            snap.final_module.functions[fid] = new_fn;
            changed_post_ids.push(fid);
        }
        // Check specialized recursion if any updated spec function requires `rec`.
        if changed_post_ids
            .iter()
            .any(|&fid| fid < spec_count && snap.saved_spec.requires_rec[fid])
            && recursion::check_specialized_graph(
                &snap.final_module.functions[..spec_count],
                &snap.saved_spec.call_graph,
                &snap.saved_spec.requires_rec,
            )
            .is_err()
        {
            return None;
        }
        if !crate::ownership::drop_environments_match(&snap.final_module, &snap.ownership_facts) {
            return None;
        }
        snap.final_module.compound_assigns = compound_assigns;
        let (_, consuming_list) = crate::ownership::check_subset_with_facts(
            &snap.final_module,
            &changed_post_ids,
            false,
            &snap.ownership_facts,
        )
        .ok()?;
        for (fn_id, ids) in consuming_list {
            strip_borrowed_bindings(&mut snap.final_module.functions[fn_id].body, &ids);
        }
        if crate::gpu::validate_calls(&snap.final_module).is_err()
            || !pure_rules::validate(&snap.final_module).is_empty()
            || (snap
                .final_module
                .functions
                .iter()
                .any(|f| !f.contracts.is_empty())
                && (!contracts::validate_purity(&snap.final_module).is_empty()
                    || !contracts::validate_writes(&snap.final_module).is_empty()))
            || validate_cpu_functions(&snap.final_module).is_err()
            || !domain_rules::validate(&snap.final_module).is_empty()
            || !pinned_rules::validate(&snap.final_module).is_empty()
        {
            return None;
        }
    } else {
        snap.final_module.compound_assigns = compound_assigns;
    }
    snap.final_module.generic_recursive_children.take();

    // Update SemanticIndex if requested (`lsp`); otherwise clear stale index so a subsequent
    // semantic request rebuilds it lazily from the updated snapshot.
    if indexing {
        snap.final_semantic = Some(collect_snapshot_semantic(snap, modules));
    } else {
        snap.final_semantic = None;
    }

    // Reassemble sorted warnings!
    let mut warnings: Vec<Diagnostic> = snap
        .fn_warnings
        .iter()
        .flatten()
        .cloned()
        .chain(snap.unused_private_by_source.values().flatten().cloned())
        .chain(crate::canonical::default_warnings(
            &noncanonical,
            |source| {
                source
                    .and_then(|s| root_source_editions.get(&s).copied())
                    .unwrap_or(Edition::LATEST)
            },
        ))
        .collect();
    warnings.sort_by_key(|w| (w.span.source, w.span.start));
    snap.final_module.warnings = warnings;
    snap.final_module.noncanonical = noncanonical;
    snap.final_module.unchecked_unwraps = unchecked_unwraps;
    snap.module_hashes = new_hashes.to_vec();
    Some(())
}

/// Runs `semantic::collect` against pre-`constants::fold` user function bodies via in-place swap
/// so `const` and `const def` references stay intact without cloning `abstract_fns`.
fn collect_snapshot_semantic(
    snap: &mut ResidentSnapshot,
    modules: &[ModuleInput<'_>],
) -> semantic::SemanticIndex {
    for (fn_slot, pre_slot) in snap
        .abstract_fns
        .iter_mut()
        .zip(snap.semantic_user_fns.iter_mut())
    {
        if let Some(pre) = pre_slot.as_mut() {
            std::mem::swap(fn_slot, pre);
        }
    }
    let types = TypeContext {
        records: &snap.final_module.records,
        unions: &snap.final_module.unions,
    };
    let index = semantic::collect(
        modules,
        &snap.abstract_fns,
        &snap.name_uses,
        &snap.names,
        types,
    );
    for (fn_slot, pre_slot) in snap
        .abstract_fns
        .iter_mut()
        .zip(snap.semantic_user_fns.iter_mut())
    {
        if let Some(pre) = pre_slot.as_mut() {
            std::mem::swap(fn_slot, pre);
        }
    }
    index
}

fn mentions_zstring_literal(expr: &TypedExpr) -> bool {
    let mut pending = vec![expr];
    while let Some(e) = pending.pop() {
        if let TypedExprKind::Function(FunctionRef::Builtin(inst)) = &e.kind
            && matches!(
                inst.builtin,
                Builtin::ZStringLiteral | Builtin::ZUtf8StringLiteral
            )
        {
            return true;
        }
        let _ = e.try_for_each_child(&mut |c| {
            pending.push(c);
            Ok(())
        });
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_mod(salt: u64) -> String {
        format!(
            "private record Pair {{ left: i64u, right: i64u }}\n\
             private union Shape =\n    | Dot of i64u\n    | Span of i64u * i64u\n    | Empty\n\
             private def twice :: Add<'a> -> 'a = \\value -> value + value\n\
             private def rec count :: i64u -> i64u -> i64u = \\n acc -> if n == 0 then acc else count (n - 1) (acc + n)\n\
             private def f0 :: i64u -> i64u = \\x ->\n    let mut total = x\n    let mut index = 0i64u\n    while index < 8 do\n        total = total * 6364136223846793005 + index + {salt}\n        index = index + 1\n    total\n\
             private def f1 :: i64u -> i64u = \\x -> twice x + count (x % 16) x\n\
             def run :: i64u -> i64u = \\seed ->\n    let s0 = f0 seed\n    f1 s0\n"
        )
    }

    #[test]
    fn incremental_body_edit_hits_fast_path_and_matches_cold_ir_and_diagnostics() {
        let mut resident = crate::resident::ResidentState::new();
        let main_src = "def main :: unit -> i32 = \\() ->\n    do! IO.puts (Alpha.run 7 + Beta.run 9)\n    0\n";
        let alpha_0 = synthetic_mod(63);
        let beta_0 = synthetic_mod(100);

        let check_resident = |resident: &mut crate::resident::ResidentState, a: &str, b: &str| {
            LAST_FAST_HIT.with(|c| c.set("miss"));
            let _scope = crate::resident::Scope::enter(resident);
            let res = crate::analyze_modules_with_edition(
                &[("Alpha", a), ("Beta", b), ("Main", main_src)],
                Edition::LATEST,
            );
            (res, LAST_FAST_HIT.with(|c| c.get()))
        };
        let check_cold = |a: &str, b: &str| {
            crate::analyze_modules_with_edition(
                &[("Alpha", a), ("Beta", b), ("Main", main_src)],
                Edition::LATEST,
            )
        };

        let emit = |m: &CheckedModule| crate::llvm::emit(m, crate::llvm::Entry::Console).unwrap();
        let (m0, hit0) = check_resident(&mut resident, &alpha_0, &beta_0);
        assert_eq!(hit0, "miss");
        let ir0_res = emit(&m0.unwrap());
        let ir0_cold = emit(&check_cold(&alpha_0, &beta_0).unwrap());
        assert_eq!(ir0_res, ir0_cold);

        let (m_warm, hit_warm) = check_resident(&mut resident, &alpha_0, &beta_0);
        assert_eq!(hit_warm, "warm-zero-edit");
        assert_eq!(emit(&m_warm.unwrap()), ir0_cold);

        // Step 1: Monomorphic body edit in Alpha.f0!
        let alpha_1 = synthetic_mod(64);
        let (m1, hit1) = check_resident(&mut resident, &alpha_1, &beta_0);
        assert_eq!(
            hit1, "incremental-body-edit",
            "expected incremental body hit, got {hit1}"
        );
        let ir1_res = emit(&m1.unwrap());
        let ir1_cold = emit(&check_cold(&alpha_1, &beta_0).unwrap());
        assert_eq!(
            ir1_res, ir1_cold,
            "incremental IR must match cold IR byte-for-byte"
        );

        // Step 2: Error injection -> fallback -> exact cold error match -> recovery!
        let alpha_err = alpha_1.replace("total = total *", "total = \"bad\" *");
        let (err_res, _) = check_resident(&mut resident, &alpha_err, &beta_0);
        let err_cold = check_cold(&alpha_err, &beta_0);
        assert_eq!(err_res.unwrap_err(), err_cold.unwrap_err());

        // Recovery + subsequent edit hits incremental path again!
        let alpha_2 = synthetic_mod(999);
        let _ = check_resident(&mut resident, &alpha_1, &beta_0);
        let (m2, hit2) = check_resident(&mut resident, &alpha_2, &beta_0);
        assert_eq!(hit2, "incremental-body-edit");
        assert_eq!(
            emit(&m2.unwrap()),
            emit(&check_cold(&alpha_2, &beta_0).unwrap())
        );

        // Step 2b: Unused private function warning toggled by monomorphic body edit!
        let alpha_unused = alpha_2.replace("    let s0 = f0 seed\n    f1 s0\n", "    f1 seed\n");
        let (m_unused, hit_unused) = check_resident(&mut resident, &alpha_unused, &beta_0);
        assert_eq!(hit_unused, "incremental-body-edit");
        let m_unused_res = m_unused.unwrap();
        let m_unused_cold = check_cold(&alpha_unused, &beta_0).unwrap();
        assert_eq!(m_unused_res.warnings, m_unused_cold.warnings);
        assert!(
            m_unused_res
                .warnings
                .iter()
                .any(|w| w.message.contains("f0")),
            "expected unused private warning on f0"
        );

        // Step 3: Generic function body edit (`twice`) triggers clean fallback and matches cold IR!
        let alpha_gen = alpha_2.replace("value + value", "value + value + value");
        let (m_gen, hit_gen) = check_resident(&mut resident, &alpha_gen, &beta_0);
        assert_ne!(hit_gen, "incremental-body-edit");
        assert_eq!(
            emit(&m_gen.unwrap()),
            emit(&check_cold(&alpha_gen, &beta_0).unwrap())
        );

        // Step 4: Public signature edit triggers clean fallback and matches cold diagnostics/IR!
        let alpha_sig = alpha_2.replace(
            "def run :: i64u -> i64u = \\seed ->",
            "def run :: i64u -> i64u -> i64u = \\seed extra ->\n    let _ = extra",
        );
        let main_sig = "def main :: unit -> i32 = \\() ->\n    do! IO.puts (Alpha.run 7 1 + Beta.run 9)\n    0\n";
        {
            let _scope = crate::resident::Scope::enter(&mut resident);
            let res = crate::analyze_modules_with_edition(
                &[("Alpha", &alpha_sig), ("Beta", &beta_0), ("Main", main_sig)],
                Edition::LATEST,
            )
            .unwrap();
            let cold = crate::analyze_modules_with_edition(
                &[("Alpha", &alpha_sig), ("Beta", &beta_0), ("Main", main_sig)],
                Edition::LATEST,
            )
            .unwrap();
            assert_eq!(emit(&res), emit(&cold));
        }

        // Step 5: File addition & removal + 30 consecutive body edits keep memory flat (no leak)!
        let _ = check_resident(&mut resident, &alpha_0, &beta_0);
        let baseline_bytes = resident.bytes();
        for step in 1..=30 {
            let edited = synthetic_mod(1000 + step);
            let (m_step, hit_step) = check_resident(&mut resident, &edited, &beta_0);
            assert_eq!(hit_step, "incremental-body-edit");
            if step == 30 {
                assert_eq!(
                    emit(&m_step.unwrap()),
                    emit(&check_cold(&edited, &beta_0).unwrap())
                );
            }
        }
        assert!(
            resident.bytes() <= baseline_bytes + 65_536,
            "resident bytes grew across 30 edits: {} -> {}",
            baseline_bytes,
            resident.bytes()
        );

        // Indirect cycle through a polymorphic `std` class call (`Array.containsr` -> `Eq.(==)`)
        // must produce identical `E1019` diagnostics in resident mode as in a cold check.
        let cycle_src = "\
record Node { id: i64 }

def check_node :: ref Node -> ref Node -> bool = \\a b ->
    Array.containsr a [Node { id: b.id }]

instance Eq<Node> {
    fn eq left right = check_node left right
    fn ne left right = !(Eq.eq left right)
}

def main :: unit -> i32 = \\() ->
    if (Node { id: 1 }) == (Node { id: 1 }) then 0 else 1
";
        let cold_err = crate::analyze_modules_with_edition(&[("Main", cycle_src)], Edition::LATEST)
            .expect_err("cold check must reject unannotated cycle through Array.containsr");
        assert_eq!(
            cold_err.code, "E1019",
            "expected E1019 in cold check, got: {cold_err:?}"
        );
        let resident_err = {
            let _scope = crate::resident::Scope::enter(&mut resident);
            crate::analyze_modules_with_edition(&[("Main", cycle_src)], Edition::LATEST)
                .expect_err("resident check must reject unannotated cycle through Array.containsr")
        };
        assert_eq!(resident_err, cold_err);
    }

    #[test]
    fn reduced_plan_scope_isolates_snapshots_and_notes_exact_counters() {
        use crate::package_summary::{Plan, PlanScope, Removed, counts, reset_counts};
        let mut resident = crate::resident::ResidentState::new();
        let dep_src = "\
def guarded :: i64 -> i64 = \\n ->
    @requires n > 0
    n + 1
";
        let make_main = |lit: i64| {
            format!(
                "const Table: [i64] = [10, 20, 30]\n\
                 def id_val :: 'a -> 'a = \\x -> x\n\
                 def step :: i64 -> i64 = \\n ->\n    \
                 let base = Table[0]\n    \
                 let d = Domain.run (\\() -> double_it 5)\n    \
                 let v = match d with | Ok k -> k | Error _ -> 0\n    \
                 id_val (Dep.guarded (base + v + n))\n\
                 def main :: unit -> i32 = \\() ->\n    \
                 do! IO.puts (str (step 1))\n    \
                 0\n\
                 pure def double_it :: i64 -> i64 = \\n -> n + n + {lit}\n"
            )
        };
        let plan_a = Plan {
            removed: vec![
                None,
                Some(vec![Removed {
                    index: 0,
                    name: "elided_a".into(),
                }]),
            ],
        };
        let plan_b = Plan {
            removed: vec![
                None,
                Some(vec![Removed {
                    index: 1,
                    name: "elided_b".into(),
                }]),
            ],
        };
        let cold_counts = |src: &str| {
            reset_counts();
            crate::analyze_modules_with_edition(
                &[("Main", src), ("Dep", dep_src)],
                Edition::LATEST,
            )
            .unwrap();
            counts()
        };
        let run_under =
            |resident: &mut crate::resident::ResidentState, plan: Option<&Plan>, src: &str| {
                LAST_FAST_HIT.with(|c| c.set("miss"));
                reset_counts();
                let _scope = crate::resident::Scope::enter(resident);
                let _plan = plan.map(PlanScope::enter);
                crate::analyze_modules_with_edition(
                    &[("Main", src), ("Dep", dep_src)],
                    Edition::LATEST,
                )
                .unwrap();
                (LAST_FAST_HIT.with(|c| c.get()), counts())
            };

        let m1 = make_main(5);
        // Ensure the process-global `StdCheckedTemplate` `OnceLock` (initialized on the first
        // `resident_eligible` check) is warm before comparing per-run template counters.
        {
            let mut warmup_state = crate::resident::ResidentState::new();
            let _ = run_under(&mut warmup_state, None, &m1);
        }
        let expected_1 = cold_counts(&m1);
        let (hit0, c0) = run_under(&mut resident, Some(&plan_a), &m1);
        assert_eq!(hit0, "miss");
        assert_eq!(c0, expected_1);

        // Zero-edit warm hit under `plan_a` reproduces exact counters.
        let (hit_warm, c_warm) = run_under(&mut resident, Some(&plan_a), &m1);
        assert_eq!(hit_warm, "warm-zero-edit");
        assert_eq!(c_warm, expected_1);

        // Distinct plan `plan_b` and full analysis (`None`) do not collide with `plan_a`.
        let (hit_b, _) = run_under(&mut resident, Some(&plan_b), &m1);
        assert_eq!(hit_b, "miss");
        let (hit_full, _) = run_under(&mut resident, None, &m1);
        assert_eq!(hit_full, "miss");

        // Monomorphic body edit under `plan_a` (`MAX_ANALYSIS_SNAPSHOTS = 2`: re-seed `plan_a`, then edit).
        let _ = run_under(&mut resident, Some(&plan_a), &m1);
        let m2 = make_main(42);
        let expected_2 = cold_counts(&m2);
        let (hit_inc, c_inc) = run_under(&mut resident, Some(&plan_a), &m2);
        assert_eq!(hit_inc, "incremental-body-edit");
        assert_eq!(c_inc, expected_2);
    }

    /// GA35: a body edit that calls `Iterator.next` twice on a local iterator takes the
    /// incremental path, whose abstract module gets the method instances of the changed body
    /// (without them, the abstract check would reject the edit and fall back to a cold check),
    /// and gives what a cold check gives; replacing the source while an item lives stays `E1014`.
    #[test]
    fn ga35_method_call_body_edit_takes_the_incremental_path() {
        let main_src = "def main :: unit -> i32 = \\() ->\n    do! IO.puts (Walk.run 5)\n    0\n";
        let walk = |middle: &str| {
            format!(
                "def run :: i64 -> i64 = \\n ->\n    {middle}\n    match (a, b) with\n    | (Maybe.Some p, Maybe.Some q) -> deref p + deref q\n    | _ -> 0\n"
            )
        };
        let check = |resident: &mut crate::resident::ResidentState, walk: &str| {
            LAST_FAST_HIT.with(|c| c.set("miss"));
            let _scope = crate::resident::Scope::enter(resident);
            let res = crate::analyze_modules_with_edition(
                &[("Walk", walk), ("Main", main_src)],
                Edition::LATEST,
            );
            (res, LAST_FAST_HIT.with(|c| c.get()))
        };
        let cold = |walk: &str| {
            crate::analyze_modules_with_edition(
                &[("Walk", walk), ("Main", main_src)],
                Edition::LATEST,
            )
        };
        let base = walk(
            "let xs = [n, n + 1, n + 2]\n    let mut it = Iter.slice (ref xs)\n    let a = Iterator.next (ref mut it)\n    let b = a",
        );
        let twice = walk(
            "let xs = [n, n + 1, n + 2]\n    let mut it = Iter.slice (ref xs)\n    let a = Iterator.next (ref mut it)\n    let b = Iterator.next (ref mut it)",
        );
        let replaced = walk(
            "let mut xs = [n, n + 1, n + 2]\n    let mut it = Iter.slice (ref xs)\n    let a = Iterator.next (ref mut it)\n    xs = [9]\n    let b = Iterator.next (ref mut it)",
        );
        let mut resident = crate::resident::ResidentState::new();
        let (seed, _) = check(&mut resident, &base);
        seed.unwrap();
        let (edited, hit) = check(&mut resident, &twice);
        assert_eq!(hit, "incremental-body-edit");
        let emit = |m: &CheckedModule| crate::llvm::emit(m, crate::llvm::Entry::Console).unwrap();
        assert_eq!(emit(&edited.unwrap()), emit(&cold(&twice).unwrap()));
        let (rejected, _) = check(&mut resident, &replaced);
        let error = rejected.unwrap_err();
        assert_eq!(error, cold(&replaced).unwrap_err());
        assert_eq!(error.code, "E1014");
    }

    /// GD18: a body edit that introduces a new specialization must not panic on empty `lineage`,
    /// and a body edit that changes `drop_environments` must re-analyze so `E1013` is not missed.
    #[test]
    fn gd18_body_edit_new_specialization_and_drop_environments() {
        let check = |resident: &mut crate::resident::ResidentState, sources: &[(&str, &str)]| {
            LAST_FAST_HIT.with(|c| c.set("miss"));
            let _scope = crate::resident::Scope::enter(resident);
            let res = crate::analyze_modules_with_edition(sources, Edition::LATEST);
            (res, LAST_FAST_HIT.with(|c| c.get()))
        };
        let cold = |sources: &[(&str, &str)]| {
            crate::analyze_modules_with_edition(sources, Edition::LATEST)
        };
        let emit = |m: &CheckedModule| crate::llvm::emit(m, crate::llvm::Entry::Console).unwrap();

        // A: new generic instantiation inside a body edit matches cold IR without panicking.
        let a_base = "def first :: ref ['a] -> i64 = \\values -> values.length\n\
                      def size :: i64 -> i64 = \\n ->\n    n + 1\n\
                      def main :: unit -> i32 = \\() ->\n    do! IO.puts (size 3)\n    0\n";
        let a_edit = a_base.replace("n + 1", "first (ref [n, 1])");
        let mut resident = crate::resident::ResidentState::new();
        check(&mut resident, &[("Main", a_base)]).0.unwrap();
        let (edited, _) = check(&mut resident, &[("Main", &a_edit)]);
        assert_eq!(
            emit(&edited.unwrap()),
            emit(&cold(&[("Main", &a_edit)]).unwrap())
        );

        // B1: edited function itself gains a Drop-carrying closure capture -> E1013.
        let trace = "record Trace {r} { label: ref {r} string }\n\
                     instance Drop<Trace> {\n    fn drop t = do! IO.eputs (\"end of \" + t.label)\n}\n\
                     def width :: ref Arc<Trace> -> i64 = \\t -> (Arc.get t).label.length\n";
        let main_b1 = |expr: &str, count: &str| {
            format!(
                "def handle :: i64 -> i64 = \\n ->\n\
                     let mut size = \\() -> 0\n\
                     let name = String.repeat {count} (ref \"request-\")\n\
                     let trace = Arc.new (Trace {{ label: ref name }})\n\
                     size = \\() -> {expr}\n\
                     size ()\n\
                 def main :: unit -> i32 = \\() ->\n    do! IO.puts (handle 5)\n    0\n"
            )
        };
        let b1_base = main_b1("n", "n");
        let b1_same_env = main_b1("n", "(n + 1)");
        let b1_capture = main_b1("Trace.width (ref trace)", "n");
        let mut resident = crate::resident::ResidentState::new();
        check(&mut resident, &[("Trace", trace), ("Main", &b1_base)])
            .0
            .unwrap();
        let (same_res, same_hit) =
            check(&mut resident, &[("Trace", trace), ("Main", &b1_same_env)]);
        same_res.unwrap();
        assert_eq!(same_hit, "incremental-body-edit");
        let err = check(&mut resident, &[("Trace", trace), ("Main", &b1_capture)])
            .0
            .unwrap_err();
        let expected = cold(&[("Trace", trace), ("Main", &b1_capture)]).unwrap_err();
        assert_eq!(err.code, "E1013");
        assert_eq!(err, expected);

        // B2: Owned.function and tzroutine edits affect unedited `digits` via `others`.
        let guard = "record Guard { n: i64 }\n\
                     instance Drop<Guard> {\n    fn drop _g = ()\n}\n\
                     def make :: i64 -> Guard = \\n -> Guard { n: n }\n";
        let digits = "def digits :: i64 -> i64 = \\n ->\n\
                          let mut count = \\() -> 0\n\
                          let text = str n\n\
                          let view = ref text\n\
                          count = \\() -> view.length\n\
                          count ()\n";
        for (base_tail, edit_tail) in [
            (
                "let job = Owned.function (\\() -> n)\n    Owned.call (ref job) ()",
                "let job = Owned.function (\\() -> guard.n)\n    Owned.call (ref job) ()",
            ),
            (
                "tzroutine { note n }\n    n",
                "tzroutine { note guard.n }\n    n",
            ),
        ] {
            let note = if base_tail.contains("note") {
                "def note :: i64 -> unit = \\_x -> ()\n"
            } else {
                ""
            };
            let base = format!(
                "{digits}{note}def start :: i64 -> i64 = \\n ->\n    let guard = Guard.make n\n    {base_tail}\n\
                 def main :: unit -> i32 = \\() ->\n    do! IO.puts (digits 12345 + start 1)\n    0\n"
            );
            let edited = base.replace(base_tail, edit_tail);
            let mut resident = crate::resident::ResidentState::new();
            check(&mut resident, &[("Guard", guard), ("Main", &base)])
                .0
                .unwrap();
            let err = check(&mut resident, &[("Guard", guard), ("Main", &edited)])
                .0
                .unwrap_err();
            let expected = cold(&[("Guard", guard), ("Main", &edited)]).unwrap_err();
            assert_eq!(err.code, "E1013");
            assert_eq!(err, expected);
        }
    }

    /// GD19: `fill_capture_from_snapshot` keeps `tests` and `benches` (with pre-specialization
    /// function indices) across initial, body-edit, and unchanged resident analyses.
    #[test]
    fn gd19_snapshot_capture_keeps_tests_and_benches() {
        let base = "test \"area\" = assert (area 3 4 == 12)\n\n\
                    bench \"area\" = Bench.of (\\() -> area 3 4)\n\n\
                    def area :: i64 -> i64 -> i64 = \\w h ->\n    w * h\n\n\
                    def main :: unit -> i32 = \\() ->\n    do! IO.puts (area 3 4)\n    0\n";
        let edited = base.replace("w * h", "w + h");
        let snapshot_of = |capture: &kg_capture::Capture| {
            let tests: Vec<String> = capture.tests.iter().map(|t| t.id.clone()).collect();
            let nodes: BTreeSet<String> = capture.nodes.iter().map(|n| n.id.clone()).collect();
            let edges: BTreeSet<(&str, String, String)> = capture
                .edges
                .iter()
                .map(|e| (e.rel, e.from.clone(), e.to.clone()))
                .collect();
            (tests, nodes, edges)
        };
        fn make_input(text: &str) -> Vec<crate::SourceInput<'_>> {
            std::iter::once(crate::SourceInput {
                path: "Main.tz",
                text,
                origin: ModuleOrigin::User,
                namespace: "",
                edition: Edition::LATEST,
                package: None,
                scope: None,
                target: crate::target::TargetProfile::host(),
                orphan_as_dependency: false,
            })
            .chain(
                crate::stdlib::SOURCES
                    .iter()
                    .map(|(path, text)| crate::SourceInput {
                        path,
                        text,
                        origin: ModuleOrigin::Std,
                        namespace: "",
                        edition: Edition::LATEST,
                        package: None,
                        scope: None,
                        target: crate::target::TargetProfile::host(),
                        orphan_as_dependency: false,
                    }),
            )
            .collect()
        }
        let run_cold = |text: &str| {
            let input = make_input(text);
            let mut capture = kg_capture::Capture::default();
            crate::analyze_inputs_captured(
                &input,
                &mut capture,
                crate::parallel::Parallelism::library(),
            )
            .unwrap();
            snapshot_of(&capture)
        };
        let run_resident = |resident: &mut crate::resident::ResidentState, text: &str| {
            let input = make_input(text);
            let mut capture = kg_capture::Capture::default();
            let _scope = crate::resident::Scope::enter(resident);
            crate::analyze_inputs_captured(
                &input,
                &mut capture,
                crate::parallel::Parallelism::library(),
            )
            .unwrap();
            snapshot_of(&capture)
        };
        let mut resident = crate::resident::ResidentState::new();
        for (label, text) in [("initial", base), ("edited", &edited), ("same", &edited)] {
            let got = run_resident(&mut resident, text);
            let expected = run_cold(text);
            assert_eq!(got.0.len(), 2, "{label}: {:?}", got.0);
            assert_eq!(got, expected, "{label}");
        }
    }

    #[test]
    fn gd88_arena_bracket_write_guard_on_incremental_edit() {
        let make = |stmt: &str| {
            format!(
                "record Node {{ value: i64 }}\n\
                 def poke :: ref mut Arena<Node> -> Arena.Handle<Node> = \\a ->\n    \
                     Arena.insert (Node {{ value: 7 }}) a\n\
                 def run :: unit -> i64 = \\() ->\n    \
                     let mut g: Arena<Node> = Arena.empty()\n    \
                     {stmt}\n    \
                     Arena.len (ref g)\n\
                 def main :: unit -> i32 = \\() ->\n    \
                     do! IO.puts (run ())\n    \
                     0\n"
            )
        };
        let postfix = make("(poke (ref mut g))@[g].value = 5");
        let bracket = make("g[poke (ref mut g)].value = 5");
        let check = |resident: &mut crate::resident::ResidentState, source: &str| {
            let _scope = crate::resident::Scope::enter(resident);
            crate::analyze_modules_with_edition(&[("Main", source)], Edition::LATEST)
        };
        let mut resident = crate::resident::ResidentState::new();
        check(&mut resident, &postfix).expect("postfix write must succeed");
        let err = check(&mut resident, &bracket).expect_err("bracket write must fail");
        let cold_err = crate::analyze_modules_with_edition(&[("Main", &bracket)], Edition::LATEST)
            .expect_err("cold bracket write must fail");
        assert_eq!(err.code, "E1014");
        assert_eq!(err.kind, Some("borrow_conflict"));
        assert_eq!(err, cold_err);
        check(&mut resident, &postfix).expect("restored postfix write must succeed");
    }
}
