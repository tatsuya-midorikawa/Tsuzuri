//! Post-typecheck static refinement validation pass (A60 Phases 1–3).
//!
//! Runs after HM type inference (`finish_one`) and constant folding (`constants::fold_saving`),
//! when all `Type::Infer` variables are concrete and constant references have been inlined, and
//! before `polymorph::specialize` erases refinements and `@newtype` wrappers.
//!
//! Validates:
//! - Structural `{ v: T | P }` obligations on function calls, returns, record fields, array/tuple
//!   literals, `let` / `let mut` annotations, and mutable reassignments (`E1003 refinement_unproven`).
//! - `@newtype` `make` preconditions and `ref mut` invariance.
//! - Static `@refines` preconditions at call sites (`E1003 refinement_precondition_unproven`).
//! - Static `@returns` postconditions on all function exits (`E1003 refinement_postcondition_unproven`).
//! - Curried partial application & function-value escape soundness for dependent contracts
//!   (`E1005 dependent_refinement_partial_application`).
//! - Flow-sensitive occurrence typing (`if`, `match`/`when`, `assert`, `try_make` `Some`, `for`),
//!   bit-width wrap soundness, and `Vec` / `ref mut` mutation invalidation.
//! - Solver variable count limits (`E1017 refinement_solver_limit`).
//!
//! Also collects proven immutable-local facts (`local_intervals`, `local_non_zero`,
//! `local_not_minus_one`, `local_in_bounds`) into `StaticEntryFacts` for `effects.rs`,
//! `ranges.rs`, and `llvm*.rs`.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::refinement::{
    self, CmpOp, FactEnv, FloatFact, FunctionRefinements, RefIntExpr, RefPred, RefinedSpec,
    RefinementShape, StaticEntryFacts, VarKey,
};

const TEMP_LOCAL_BASE: usize = 1_000_000_000;

/// Runs A60 static refinement validation across all checked functions and constants, returning the
/// final per-function `StaticEntryFacts` table (combining signature facts + proven local facts).
#[allow(clippy::too_many_arguments)]
pub(super) fn validate_functions(
    functions: &[CheckedFunction],
    inlined_const_bodies: &BTreeMap<usize, TypedExpr>,
    records: &[CheckedRecord],
    unions: &[CheckedUnion],
    names: &Names,
    derived_instance_methods: &BTreeSet<usize>,
    local_refinements: &BTreeMap<(usize, usize), (RefinementShape, Span)>,
    diagnostics: &mut Diagnostics,
) -> BTreeMap<usize, StaticEntryFacts> {
    let any_newtypes = records.iter().any(|r| r.newtype.is_some());
    if !any_newtypes
        && names.function_refinements.is_empty()
        && names.record_field_refinements.is_empty()
        && names.union_case_refinements.is_empty()
        && names.alias_try_make_specs.is_empty()
        && names.newtype_try_make_specs.is_empty()
        && local_refinements.is_empty()
    {
        return BTreeMap::new();
    }

    let maybe_union_id = names.unions.get("Maybe.Maybe").map(|info| info.id);
    let maybe_some_tag = maybe_union_id.and_then(|uid| {
        unions
            .get(uid)
            .and_then(|u| u.cases.iter().position(|(name, _)| name == "Some"))
    });
    let mut entry_facts_out: BTreeMap<usize, StaticEntryFacts> = BTreeMap::new();

    for (fn_id, function) in functions.iter().enumerate() {
        // Seed signature-derived static entry facts even for generated/std functions (if any).
        let mut fn_entry_facts = names
            .function_refinements
            .get(&fn_id)
            .map(|m| m.entry_facts.clone())
            .unwrap_or_default();

        // Skip std library internals, compiler-synthesized `@newtype` / `Alias.try_make` bodies,
        // and genuinely derived `deriving (...)` methods (user-written `instance` methods ARE
        // validated so they cannot bypass refinements!).
        let skip_body = function.origin.module != ModuleOrigin::User
            || names.newtype_generated_fns.contains(&fn_id)
            || derived_instance_methods.contains(&fn_id);
        if !skip_body {
            let lookup_fn_key = if function.name == "$entry" {
                usize::MAX
            } else {
                fn_id
            };
            let meta = names.function_refinements.get(&fn_id);
            let mut validator = FnValidator {
                functions,
                records,
                unions,
                names,
                lookup_fn_key,
                local_refinements,
                maybe_union_id,
                maybe_some_tag,
                param_locals: function.parameters.iter().map(|p| p.id).collect(),
                const_param_indices: function
                    .type_parameters
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| p.strip_prefix('#').map(|n| (n.to_owned(), i)))
                    .collect(),
                current_return_shape: meta
                    .map(|m| m.return_shape.clone())
                    .unwrap_or(RefinementShape::None),
                current_returns: Vec::new(),
                local_invariants: BTreeMap::new(),
                local_types: BTreeMap::new(),
                local_immutable: BTreeSet::new(),
                next_temp: 0,
                proven_locals: &mut fn_entry_facts,
                diagnostics,
            };
            validator.validate_function(fn_id, function, inlined_const_bodies.get(&fn_id), meta);
        }

        if !fn_entry_facts.is_empty() {
            entry_facts_out.insert(fn_id, fn_entry_facts);
        }
    }

    entry_facts_out
}

/// Controls whether an expression is inspected locally or flows into a typed conversion boundary.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckMode {
    /// Subexpression whose value stays local/uncoerced (call callee, unannotated `let` RHS,
    /// condition, match scrutinee, field/index base, loop body).
    Inspect,
    /// Value flows into an expected type boundary (call arg, field, element, assignment RHS,
    /// lambda return): even when `expected == None`, contravariant function-input refinements
    /// cannot be silently forgotten.
    Value,
    /// Function return exit position: enforces `Value` plus `@returns` postconditions.
    Return,
}

#[derive(Clone)]
struct TryMakeOrigin {
    arg_local: Option<usize>,
    spec: RefinedSpec,
    #[allow(dead_code)]
    is_newtype: bool,
}

/// Branchable and joinable flow-sensitive refinement state (facts + inferred shapes + origins).
#[derive(Clone, Default)]
struct FlowState {
    env: FactEnv,
    local_shapes: BTreeMap<usize, RefinementShape>,
    local_elem_shapes: BTreeMap<usize, RefinementShape>,
    try_make_bindings: BTreeMap<usize, TryMakeOrigin>,
}

struct FnValidator<'a> {
    functions: &'a [CheckedFunction],
    records: &'a [CheckedRecord],
    unions: &'a [CheckedUnion],
    names: &'a Names,
    lookup_fn_key: usize,
    local_refinements: &'a BTreeMap<(usize, usize), (RefinementShape, Span)>,
    maybe_union_id: Option<usize>,
    maybe_some_tag: Option<usize>,
    param_locals: Vec<usize>,
    const_param_indices: BTreeMap<String, usize>,
    current_return_shape: RefinementShape,
    current_returns: Vec<(RefPred, Span)>,
    local_invariants: BTreeMap<usize, (RefinementShape, Span)>,
    local_types: BTreeMap<usize, Type>,
    local_immutable: BTreeSet<usize>,
    next_temp: usize,
    proven_locals: &'a mut StaticEntryFacts,
    diagnostics: &'a mut Diagnostics,
}

impl<'a> FnValidator<'a> {
    fn fresh_temp(&mut self) -> usize {
        let id = TEMP_LOCAL_BASE + self.next_temp;
        self.next_temp += 1;
        id
    }

    fn effective_type<'b>(&'b self, ty: &'b Type) -> &'b Type {
        let peeled = refinement::peel_ref(ty);
        if let Type::Record(rid, _) = peeled
            && let Some(rec) = self.records.get(*rid)
            && rec.newtype.is_some()
            && let Some((_, inner)) = rec.fields.first()
        {
            return inner;
        }
        peeled
    }

    fn type_const_param_values(
        &self,
        type_params: &[String],
        type_args: &[Type],
    ) -> BTreeMap<usize, RefIntExpr> {
        let mut out = BTreeMap::new();
        for (i, tp) in type_params.iter().enumerate() {
            if tp.starts_with('#')
                && let Some(arg_ty) = type_args.get(i)
            {
                if let Some(n) = crate::check::const_type_expr_concrete_i64(arg_ty) {
                    out.insert(i, RefIntExpr::Const(i128::from(n)));
                } else if let Type::Variable(v) = arg_ty
                    && let Some(cname) = v.strip_prefix('#')
                    && let Some(&caller_cidx) = self.const_param_indices.get(cname)
                {
                    out.insert(i, RefIntExpr::Var(VarKey::ConstParam(caller_cidx)));
                }
            }
        }
        out
    }

    fn newtype_spec(&self, ty: &Type) -> Option<RefinedSpec> {
        if let Type::Record(rid, args) = refinement::peel_ref(ty)
            && let Some(rec) = self.records.get(*rid)
            && let Some(nt) = &rec.newtype
            && let Some(spec) = &nt.refinement
        {
            if args.is_empty() {
                return Some(spec.clone());
            }
            let const_vals = self.type_const_param_values(&rec.parameters, args);
            if const_vals.is_empty() {
                return Some(spec.clone());
            }
            return Some(substitute_spec_const_params(spec, &const_vals));
        }
        None
    }

    fn elem_newtype_spec(&self, ty: &Type) -> Option<RefinedSpec> {
        let elem = match refinement::peel_ref(ty) {
            Type::Array(e) | Type::ArrayView(e) | Type::Vec(e) | Type::FixedArray(e, _) => {
                e.as_ref()
            }
            _ => return None,
        };
        self.newtype_spec(elem)
    }

    fn subst_params_to_locals(&self, pred: &RefPred) -> RefPred {
        pred.map_vars(&mut |k| match k {
            VarKey::Param(i) => RefIntExpr::Var(
                self.param_locals
                    .get(i)
                    .map_or(k, |&lid| VarKey::Local(lid)),
            ),
            VarKey::ParamLen(i) => {
                RefIntExpr::Var(self.param_locals.get(i).map_or(k, |&lid| VarKey::Len(lid)))
            }
            other => RefIntExpr::Var(other),
        })
    }

    fn validate_function(
        &mut self,
        fn_id: usize,
        function: &CheckedFunction,
        pre_fold_const_body: Option<&TypedExpr>,
        meta: Option<&FunctionRefinements>,
    ) {
        let mut state = FlowState::default();

        // Declare `const` generic parameters (e.g. `const N: i64`).
        for &cidx in self.const_param_indices.values() {
            state.env.declare_var(VarKey::ConstParam(cidx), &Type::I64);
        }

        // Declare parameters and seed parameter shapes + `@newtype` facts.
        for (idx, param) in function.parameters.iter().enumerate() {
            self.local_types.insert(param.id, param.ty.clone());
            if !param.mutable {
                self.local_immutable.insert(param.id);
            }
            let peeled = refinement::peel_ref(&param.ty);
            let eff = self.effective_type(&param.ty).clone();
            state.env.declare_var(VarKey::Local(param.id), &eff);

            // Fixed-array symbolic const generic length `[T; N]` links `Len(param) == ConstParam(N)`.
            if let Type::FixedArray(_, len_ty) = peeled
                && let Type::Variable(var) = len_ty.as_ref()
                && let Some(cname) = var.strip_prefix('#')
                && let Some(&cidx) = self.const_param_indices.get(cname)
            {
                state.env.assume_pred(&RefPred::IntCmp {
                    op: CmpOp::Ge,
                    lhs: RefIntExpr::Var(VarKey::ConstParam(cidx)),
                    rhs: RefIntExpr::Const(0),
                });
                state
                    .env
                    .add_equal(VarKey::Len(param.id), VarKey::ConstParam(cidx));
            }

            if let Some(nt_spec) = self.newtype_spec(&param.ty) {
                let inst = nt_spec.pred.substitute_self(
                    RefIntExpr::Var(VarKey::Local(param.id)),
                    Some(VarKey::Len(param.id)),
                );
                state.env.assume_pred(&inst);
            }
            if let Some(elem_nt) = self.elem_newtype_spec(&param.ty) {
                state
                    .local_elem_shapes
                    .insert(param.id, RefinementShape::Leaf(elem_nt));
            }
            if let Some(m) = meta
                && let Some(shape) = m.param_shapes.get(idx)
            {
                self.apply_shape_to_local(param.id, shape, &mut state);
                if param.mutable && !shape.is_none() {
                    self.local_invariants
                        .insert(param.id, (shape.clone(), param.span));
                }
            }
        }

        // Seed `@refines` preconditions and prepare `@returns` postconditions.
        if let Some(m) = meta {
            for (pred, span) in &m.refines {
                let inst = self.subst_params_to_locals(pred);
                state.env.assume_pred(&inst);
                if let Err(err) = state.env.check_limit(*span) {
                    self.diagnostics.push(err);
                    return;
                }
            }
            self.current_returns = m
                .returns
                .iter()
                .map(|(pred, span)| (self.subst_params_to_locals(pred), *span))
                .collect();
        }

        // For `const` declarations, validate the pre-overwrite inlined body (so `Port.make 0` is
        // still an explicit call) AND fall back to the folded body when checking return refinement.
        let _ = fn_id;
        let ret_shape = self.current_return_shape.clone();
        let has_returns = !self.current_returns.is_empty();
        if let Some(pre_body) = pre_fold_const_body {
            // Check all calls/subexpressions in the pre-fold constant initializer.
            let mut const_state = state.clone();
            self.check_expr(
                pre_body,
                &mut const_state,
                &RefinementShape::None,
                CheckMode::Inspect,
            );
            // Prove the return shape on the folded constant value (which evaluates `3 + 4` -> `7`)
            // unless pre-fold already proved it.
            if !ret_shape.is_none() || has_returns {
                let mut ret_state = state.clone();
                self.check_expr(
                    &function.body,
                    &mut ret_state,
                    &ret_shape,
                    if has_returns {
                        CheckMode::Return
                    } else {
                        CheckMode::Value
                    },
                );
            }
        } else {
            self.check_expr(
                &function.body,
                &mut state,
                &ret_shape,
                if has_returns {
                    CheckMode::Return
                } else {
                    CheckMode::Value
                },
            );
        }
    }

    fn drop_temp_local(&self, tmp: usize, state: &mut FlowState) {
        state.env.kill_local(tmp, true);
        state.env.vars.remove(&VarKey::Local(tmp));
        state.env.vars.remove(&VarKey::Len(tmp));
        state.env.intervals.remove(&VarKey::Local(tmp));
        state.env.intervals.remove(&VarKey::Len(tmp));
        state.env.int_shapes.remove(&VarKey::Local(tmp));
        state.env.int_shapes.remove(&VarKey::Len(tmp));
        state.local_shapes.remove(&tmp);
        state.local_elem_shapes.remove(&tmp);
        state.try_make_bindings.remove(&tmp);
    }

    fn apply_shape_to_local(
        &mut self,
        local_id: usize,
        shape: &RefinementShape,
        state: &mut FlowState,
    ) {
        if !shape.is_none() {
            state.local_shapes.insert(local_id, shape.clone());
        }
        if let Some(leaf) = shape.leaf() {
            let inst = leaf.pred.substitute_self(
                RefIntExpr::Var(VarKey::Local(local_id)),
                Some(VarKey::Len(local_id)),
            );
            state.env.assume_pred(&inst);
        }
        if let RefinementShape::Elem { elem, .. } = shape
            && !elem.is_none()
        {
            state.local_elem_shapes.insert(local_id, (**elem).clone());
        }
    }

    /// Invalidates any `try_make` origin whose result or source argument is `mutated_id` so
    /// subsequent `match m with | Some _ -> ...` never re-assumes stale facts onto a mutated local.
    fn invalidate_local_origins(&self, mutated_id: usize, state: &mut FlowState) {
        state.try_make_bindings.remove(&mutated_id);
        for origin in state.try_make_bindings.values_mut() {
            if origin.arg_local == Some(mutated_id) {
                origin.arg_local = None;
            }
        }
    }

    /// Kills facts, inferred shapes, element shapes, and `try_make` origins for a mutated local,
    /// re-seeding only its declared `local_invariants` (if any).
    fn kill_local_state(&mut self, id: usize, kill_len: bool, state: &mut FlowState) {
        state.env.kill_local(id, kill_len);
        state.local_shapes.remove(&id);
        state.local_elem_shapes.remove(&id);
        self.invalidate_local_origins(id, state);
        if let Some((inv_shape, _)) = self.local_invariants.get(&id).cloned() {
            self.apply_shape_to_local(id, &inv_shape, state);
        } else if let Some(ty) = self.local_types.get(&id).cloned()
            && let Some(elem_nt) = self.elem_newtype_spec(&ty)
        {
            state
                .local_elem_shapes
                .insert(id, RefinementShape::Leaf(elem_nt));
        }
    }

    /// Soundly joins two `FlowState`s at a control-flow merge point, keeping only facts, inferred
    /// shapes, element shapes, and `try_make` origins valid on every incoming path.
    fn join_states(&self, a: &FlowState, b: &FlowState) -> FlowState {
        if a.env.unreachable {
            return b.clone();
        }
        if b.env.unreachable {
            return a.clone();
        }
        let env = FactEnv::join(&a.env, &b.env);
        let join_shape_map = |ma: &BTreeMap<usize, RefinementShape>,
                              mb: &BTreeMap<usize, RefinementShape>| {
            let mut out = BTreeMap::new();
            for (&k, sa) in ma {
                if let Some(sb) = mb.get(&k) {
                    if sa == sb || self.shape_implies(sb, sa) {
                        out.insert(k, sa.clone());
                    } else if self.shape_implies(sa, sb) {
                        out.insert(k, sb.clone());
                    }
                }
            }
            out
        };
        let local_shapes = join_shape_map(&a.local_shapes, &b.local_shapes);
        let local_elem_shapes = join_shape_map(&a.local_elem_shapes, &b.local_elem_shapes);
        let mut try_make_bindings = BTreeMap::new();
        for (&k, oa) in &a.try_make_bindings {
            if let Some(ob) = b.try_make_bindings.get(&k)
                && oa.spec == ob.spec
            {
                try_make_bindings.insert(
                    k,
                    TryMakeOrigin {
                        arg_local: if oa.arg_local == ob.arg_local {
                            oa.arg_local
                        } else {
                            None
                        },
                        spec: oa.spec.clone(),
                        is_newtype: oa.is_newtype && ob.is_newtype,
                    },
                );
            }
        }
        FlowState {
            env,
            local_shapes,
            local_elem_shapes,
            try_make_bindings,
        }
    }

    /// Records proven immutable-local scalar/bounds facts into `StaticEntryFacts` so `ranges.rs`,
    /// `effects.rs`, and `llvm*.rs` can exploit refinements produced by `get`, `try_make`, `@returns`,
    /// and local `{ v: T | P }` annotations.
    fn record_proven_local_facts(&mut self, local_id: usize, ty: &Type, env: &FactEnv) {
        if !self.local_immutable.contains(&local_id) || env.unreachable {
            return;
        }
        let eff = self.effective_type(ty);
        if let Some((bits, signed)) = refinement::type_int_shape(eff) {
            if bits <= 64
                && let Some(int) = crate::interval::Int::new(bits, signed)
            {
                let full = int.full();
                if let Some(&(lo, hi)) = env.intervals.get(&VarKey::Local(local_id))
                    && (lo > full.low || hi < full.high)
                {
                    self.proven_locals
                        .local_intervals
                        .insert(local_id, crate::interval::Interval::new(lo, hi));
                }
            }
            if env.proves_non_zero(VarKey::Local(local_id)) {
                self.proven_locals.local_non_zero.insert(local_id);
            }
            if signed && env.proves_not_minus_one(VarKey::Local(local_id)) {
                self.proven_locals.local_not_minus_one.insert(local_id);
            }
            if bits == 64
                && signed
                && env
                    .intervals
                    .get(&VarKey::Local(local_id))
                    .is_some_and(|&(lo, _)| lo >= 0)
            {
                // Record proven `0 <= local_id < coll.length` for any collection param or local.
                for (&coll_id, coll_ty) in &self.local_types {
                    if coll_id != local_id
                        && refinement::is_length_bearing_type(refinement::peel_ref(coll_ty))
                        && env.proves_diff_le(VarKey::Local(local_id), VarKey::Len(coll_id), -1)
                    {
                        self.proven_locals
                            .local_in_bounds
                            .insert((local_id, coll_id));
                    }
                }
            }
        } else if matches!(eff, Type::Rational(_) | Type::Decimal(_))
            && env
                .floats
                .get(&VarKey::Local(local_id))
                .is_some_and(|f| f.non_zero)
        {
            self.proven_locals.local_non_zero.insert(local_id);
        }
    }

    fn check_expr(
        &mut self,
        expr: &TypedExpr,
        state: &mut FlowState,
        expected: &RefinementShape,
        mode: CheckMode,
    ) {
        if let Err(err) = state.env.check_limit(expr.span) {
            self.diagnostics.push(err);
            return;
        }
        match &expr.kind {
            TypedExprKind::Block { bindings, result } => {
                for (local, value) in bindings {
                    self.local_types.insert(local.id, local.ty.clone());
                    if !local.mutable {
                        self.local_immutable.insert(local.id);
                    }
                    let (ann_shape, ann_span) = self
                        .local_refinements
                        .get(&(self.lookup_fn_key, local.id))
                        .map(|(s, sp)| (s.clone(), Some(*sp)))
                        .unwrap_or((RefinementShape::None, None));
                    let bind_mode = if ann_shape.is_none() {
                        CheckMode::Inspect
                    } else {
                        CheckMode::Value
                    };
                    self.check_expr(value, state, &ann_shape, bind_mode);

                    let eff = self.effective_type(&local.ty).clone();
                    state.env.declare_var(VarKey::Local(local.id), &eff);
                    self.bind_expr_facts(local.id, value, state);

                    if !ann_shape.is_none() {
                        self.apply_shape_to_local(local.id, &ann_shape, state);
                        if local.mutable
                            && let Some(sp) = ann_span
                        {
                            self.local_invariants
                                .insert(local.id, (ann_shape.clone(), sp));
                        }
                    }
                    if let Some(nt_spec) = self.newtype_spec(&local.ty) {
                        let inst = nt_spec.pred.substitute_self(
                            RefIntExpr::Var(VarKey::Local(local.id)),
                            Some(VarKey::Len(local.id)),
                        );
                        state.env.assume_pred(&inst);
                    }
                    if let Some(elem_nt) = self.elem_newtype_spec(&local.ty) {
                        state
                            .local_elem_shapes
                            .insert(local.id, RefinementShape::Leaf(elem_nt));
                    }
                    self.record_proven_local_facts(local.id, &local.ty, &state.env);
                    if let Err(err) = state.env.check_limit(local.span) {
                        self.diagnostics.push(err);
                        return;
                    }
                }
                self.check_expr(result, state, expected, mode);
            }

            TypedExprKind::If {
                condition: cond,
                then_branch,
                else_branch,
            } => {
                self.check_expr(cond, state, &RefinementShape::None, CheckMode::Inspect);
                let (pred_true, pred_false) = self.typed_cond_to_preds(cond, &state.env);
                let mut then_state = state.clone();
                let mut else_state = state.clone();
                if let Some(pt) = &pred_true {
                    then_state.env.assume_pred(pt);
                }
                if let Some(pf) = &pred_false {
                    else_state.env.assume_pred(pf);
                }
                self.check_expr(then_branch, &mut then_state, expected, mode);
                self.check_expr(else_branch, &mut else_state, expected, mode);
                *state = self.join_states(&then_state, &else_state);
            }

            TypedExprKind::Match(m) => {
                self.check_expr(&m.value, state, &RefinementShape::None, CheckMode::Inspect);
                let mut try_make_origin = self.match_try_make_origin(&m.value, state);
                let subject_shape = self.infer_expr_shape(&m.value, state);
                let mut fallthrough_state = state.clone();
                let mut joined: Option<FlowState> = None;

                for arm in &m.arms {
                    let mut arm_state = fallthrough_state.clone();
                    // Bind pattern variables & narrow `try_make` `Some` / union / tuple / record payloads.
                    if arm.alternatives.len() == 1 {
                        let alt = &arm.alternatives[0];
                        let is_some_arm = self.is_some_pattern(alt);
                        // Extract literal equality tests from simple constant patterns.
                        for step in &alt.steps {
                            match step {
                                PatternStep::Test(test_expr) => {
                                    let (pt, _) =
                                        self.typed_cond_to_preds(test_expr, &arm_state.env);
                                    if let Some(p) = pt {
                                        arm_state.env.assume_pred(&p);
                                    }
                                }
                                PatternStep::Bind(local, bound_expr) => {
                                    self.bind_pattern_local(
                                        local,
                                        bound_expr,
                                        is_some_arm,
                                        try_make_origin.as_ref(),
                                        subject_shape.as_ref(),
                                        &mut arm_state,
                                    );
                                }
                            }
                        }
                        for (local, bound_expr) in &alt.bindings {
                            self.bind_pattern_local(
                                local,
                                bound_expr,
                                is_some_arm,
                                try_make_origin.as_ref(),
                                subject_shape.as_ref(),
                                &mut arm_state,
                            );
                        }
                    } else {
                        for alt in &arm.alternatives {
                            for (local, _) in &alt.bindings {
                                self.local_types.insert(local.id, local.ty.clone());
                                if !local.mutable {
                                    self.local_immutable.insert(local.id);
                                }
                                let eff = self.effective_type(&local.ty).clone();
                                arm_state.env.declare_var(VarKey::Local(local.id), &eff);
                            }
                        }
                    }
                    if let Some(guard) = &arm.guard {
                        self.check_expr(
                            guard,
                            &mut arm_state,
                            &RefinementShape::None,
                            CheckMode::Inspect,
                        );
                        let (gp, _) = self.typed_cond_to_preds(guard, &arm_state.env);
                        if let Some(p) = gp {
                            arm_state.env.assume_pred(&p);
                        }
                        // Mutations performed by a failing guard persist into subsequent arms:
                        // invalidate all guard-mutated locals in `fallthrough_state`.
                        let mut guard_muts = BTreeSet::new();
                        collect_mutated_locals(guard, &mut guard_muts);
                        for id in guard_muts {
                            self.kill_local_state(id, true, &mut fallthrough_state);
                            if let Some(origin) = &mut try_make_origin
                                && origin.arg_local == Some(id)
                            {
                                origin.arg_local = None;
                            }
                        }
                    }
                    self.check_expr(&arm.body, &mut arm_state, expected, mode);
                    joined = Some(match joined {
                        None => arm_state,
                        Some(prev) => self.join_states(&prev, &arm_state),
                    });
                }
                if let Some(j) = joined {
                    *state = j;
                }
            }

            TypedExprKind::Try(t) => {
                // `try body with ...` produces `Result<Ok, Err>`. Exceptions can exit `t.body` at
                // any point before/after mutations or assertions: check `t.handler` from the
                // pre-body state with body-mutated locals killed, then join normal and exceptional
                // continuations before running `finally`.
                let (body_expected, handler_expected) = match expected {
                    RefinementShape::Union { args, .. } if args.len() == 2 => {
                        (args[0].clone(), args[1].clone())
                    }
                    _ => (RefinementShape::None, RefinementShape::None),
                };
                let mut mutated = BTreeSet::new();
                collect_mutated_locals(&t.body, &mut mutated);
                let mut handler_state = state.clone();
                for id in &mutated {
                    self.kill_local_state(*id, true, &mut handler_state);
                }
                let mut body_state = state.clone();
                self.check_expr(&t.body, &mut body_state, &body_expected, CheckMode::Value);
                self.check_expr(
                    &t.handler,
                    &mut handler_state,
                    &handler_expected,
                    CheckMode::Value,
                );
                *state = self.join_states(&body_state, &handler_state);
                if let Some(finally) = &t.finally {
                    self.check_expr(finally, state, &RefinementShape::None, CheckMode::Inspect);
                }
                if let Some(outer_spec) = expected.leaf() {
                    self.prove_leaf_spec(expr, outer_spec, state, None);
                }
                if mode == CheckMode::Return {
                    self.prove_return_obligations(expr, state);
                }
            }

            TypedExprKind::Return(val) => {
                let ret_shape = self.current_return_shape.clone();
                let has_returns = !self.current_returns.is_empty();
                self.check_expr(
                    val,
                    state,
                    &ret_shape,
                    if has_returns {
                        CheckMode::Return
                    } else {
                        CheckMode::Value
                    },
                );
                state.env.unreachable = true;
            }

            TypedExprKind::Assign(target, value) => {
                // Check target subexpressions and enforce declared refinements on array elements,
                // record fields (including generic record args), dereferenced `ref mut` targets,
                // and mutable locals.
                match &target.kind {
                    TypedExprKind::Index(arr, idx) => {
                        self.check_expr(arr, state, &RefinementShape::None, CheckMode::Inspect);
                        self.check_expr(idx, state, &RefinementShape::None, CheckMode::Inspect);
                        let elem_shape = self
                            .infer_expr_elem_shape(arr, state)
                            .unwrap_or(RefinementShape::None);
                        self.check_expr(value, state, &elem_shape, CheckMode::Value);
                        if let Some(root_id) = extract_root_local(arr) {
                            self.invalidate_local_origins(root_id, state);
                        }
                    }
                    TypedExprKind::Field(base, field_idx) => {
                        self.check_expr(base, state, &RefinementShape::None, CheckMode::Inspect);
                        let fshape = self
                            .record_field_shape(base, *field_idx, state)
                            .unwrap_or(RefinementShape::None);
                        self.check_expr(value, state, &fshape, CheckMode::Value);
                        if let Some(root_id) = extract_root_local(base) {
                            state.env.kill_local(root_id, false);
                            self.invalidate_local_origins(root_id, state);
                        }
                    }
                    _ => {
                        let target_local = extract_place_local(target);
                        let is_deref_target = matches!(target.kind, TypedExprKind::Dereference(_));
                        let inv = target_local
                            .and_then(|id| self.local_invariants.get(&id))
                            .cloned()
                            .or_else(|| {
                                if is_deref_target {
                                    target_local
                                        .and_then(|id| state.local_shapes.get(&id))
                                        .filter(|s| !s.is_none())
                                        .map(|s| (s.clone(), target.span))
                                } else {
                                    None
                                }
                            });
                        if let Some((ref inv_shape, _)) = inv {
                            self.check_expr(value, state, inv_shape, CheckMode::Value);
                        } else {
                            self.check_expr(value, state, &RefinementShape::None, CheckMode::Value);
                        }
                        if let Some(id) = target_local {
                            // Snapshot value facts & shapes BEFORE clearing `id` (handles `x = x + 1`).
                            let snap_temp = self.fresh_temp();
                            let mut snap_state = state.clone();
                            let eff = self.effective_type(&value.ty).clone();
                            snap_state.env.declare_var(VarKey::Local(snap_temp), &eff);
                            self.bind_expr_facts(snap_temp, value, &mut snap_state);
                            let val_iv = snap_state
                                .env
                                .intervals
                                .get(&VarKey::Local(snap_temp))
                                .copied();
                            let val_float = snap_state
                                .env
                                .floats
                                .get(&VarKey::Local(snap_temp))
                                .copied();
                            let val_nz = snap_state.env.proves_non_zero(VarKey::Local(snap_temp));
                            let val_nm1 = snap_state
                                .env
                                .proves_not_minus_one(VarKey::Local(snap_temp));
                            let val_shape = self.infer_expr_shape(value, &snap_state);
                            let val_elem_shape = self.infer_expr_elem_shape(value, &snap_state);

                            self.kill_local_state(id, true, state);
                            state.env.declare_var(VarKey::Local(id), &eff);
                            if let Some((lo, hi)) = val_iv {
                                state.env.assume_pred(&RefPred::IntCmp {
                                    op: CmpOp::Ge,
                                    lhs: RefIntExpr::Var(VarKey::Local(id)),
                                    rhs: RefIntExpr::Const(lo),
                                });
                                state.env.assume_pred(&RefPred::IntCmp {
                                    op: CmpOp::Le,
                                    lhs: RefIntExpr::Var(VarKey::Local(id)),
                                    rhs: RefIntExpr::Const(hi),
                                });
                            }
                            if val_nz {
                                state.env.assume_pred(&RefPred::IntCmp {
                                    op: CmpOp::Ne,
                                    lhs: RefIntExpr::Var(VarKey::Local(id)),
                                    rhs: RefIntExpr::Const(0),
                                });
                            }
                            if val_nm1 {
                                state.env.assume_pred(&RefPred::IntCmp {
                                    op: CmpOp::Ne,
                                    lhs: RefIntExpr::Var(VarKey::Local(id)),
                                    rhs: RefIntExpr::Const(-1),
                                });
                            }
                            if let Some(ff) = val_float {
                                state.env.floats.insert(VarKey::Local(id), ff);
                            }
                            if let Some((inv_shape, _)) = inv {
                                self.apply_shape_to_local(id, &inv_shape, state);
                            } else {
                                if let Some(s) = val_shape {
                                    state.local_shapes.insert(id, s);
                                }
                                if let Some(es) = val_elem_shape {
                                    state.local_elem_shapes.insert(id, es);
                                }
                            }
                        }
                    }
                }
            }

            TypedExprKind::Borrow(operand, true) => {
                self.check_expr(operand, state, &RefinementShape::None, CheckMode::Inspect);
                // Resolve the borrowed place's declared/inferred refinement shape and enforce
                // strict invariance (`ref mut` is invariant in refinements for locals, fields, and
                // indexed collection elements).
                match &operand.kind {
                    TypedExprKind::Field(base, field_idx) => {
                        let place_shape = self
                            .record_field_shape(base, *field_idx, state)
                            .unwrap_or(RefinementShape::None);
                        if (!place_shape.is_none() || !expected.is_none())
                            && !self.shapes_equivalent(&place_shape, expected)
                        {
                            self.diagnostics.push(Diagnostic::of(
                                DiagnosticKind::RefinementUnproven,
                                "cannot create a mutable reference ('ref mut') to a refined record field with a different refinement; mutable references are invariant in refinements",
                                expr.span,
                            ));
                        }
                        if let Some(root_id) = extract_root_local(base) {
                            state.env.kill_local(root_id, false);
                            self.invalidate_local_origins(root_id, state);
                        }
                    }
                    TypedExprKind::Index(arr, _) => {
                        let place_shape = self
                            .infer_expr_elem_shape(arr, state)
                            .unwrap_or(RefinementShape::None);
                        if (!place_shape.is_none() || !expected.is_none())
                            && !self.shapes_equivalent(&place_shape, expected)
                        {
                            self.diagnostics.push(Diagnostic::of(
                                DiagnosticKind::RefinementUnproven,
                                "cannot create a mutable reference ('ref mut') to a refined collection element with a different refinement; mutable references are invariant in refinements",
                                expr.span,
                            ));
                        }
                        if let Some(root_id) = extract_root_local(arr) {
                            state.env.kill_local(root_id, false);
                            self.invalidate_local_origins(root_id, state);
                        }
                    }
                    _ => {
                        if let Some(id) = extract_place_local(operand) {
                            if expected.is_none()
                                && (self.local_invariants.contains_key(&id)
                                    || state.local_elem_shapes.contains_key(&id)
                                    || state.local_shapes.contains_key(&id))
                            {
                                self.diagnostics.push(
                                    Diagnostic::of(
                                        DiagnosticKind::RefinementUnproven,
                                        "cannot create an unrefined mutable reference ('ref mut') to a refined variable or collection; mutable references are invariant in refinements",
                                        expr.span,
                                    ),
                                );
                            } else if let Some((inv_shape, _)) =
                                self.local_invariants.get(&id).cloned()
                                && !self.shapes_equivalent(&inv_shape, expected)
                            {
                                self.diagnostics.push(
                                    Diagnostic::of(
                                        DiagnosticKind::RefinementUnproven,
                                        "mutable reference refinement does not match the target variable's refinement (mutable references are invariant)",
                                        expr.span,
                                    ),
                                );
                            } else if let Some(cur_shape) = state.local_shapes.get(&id).cloned()
                                && !self.shapes_equivalent(&cur_shape, expected)
                            {
                                self.diagnostics.push(
                                    Diagnostic::of(
                                        DiagnosticKind::RefinementUnproven,
                                        "mutable reference refinement does not match the target variable's refinement (mutable references are invariant)",
                                        expr.span,
                                    ),
                                );
                            } else if !expected.is_none()
                                && !self.local_invariants.contains_key(&id)
                                && !state.local_shapes.contains_key(&id)
                            {
                                self.diagnostics.push(
                                    Diagnostic::of(
                                        DiagnosticKind::RefinementUnproven,
                                        "cannot lend an unrefined variable as a refined mutable reference ('ref mut'); mutable references are invariant",
                                        expr.span,
                                    ),
                                );
                            }
                            // Any `ref mut` borrow may mutate the value and collection length (e.g. `Vec.push_mut`).
                            self.kill_local_state(id, true, state);
                        } else if let Some(root_id) = extract_root_local(operand) {
                            self.kill_local_state(root_id, false, state);
                        }
                    }
                }
            }

            TypedExprKind::Borrow(operand, false) | TypedExprKind::Dereference(operand) => {
                self.check_expr(operand, state, &RefinementShape::None, CheckMode::Inspect);
                self.finish_leaf_obligations(expr, state, expected, mode);
            }

            TypedExprKind::ForRange(fr) => {
                // Runtime evaluates `start`, `step`, then `finish` once before entering the loop
                // (`src/llvm_control.rs:161-165`). Snapshot each immediately after evaluation so
                // mutations in `step`/`finish`/`body` cannot overwrite earlier bound facts.
                let snapshot_bound =
                    |this: &mut Self, bound: &TypedExpr, st: &mut FlowState| -> usize {
                        let tmp = this.fresh_temp();
                        let eff = this.effective_type(&bound.ty).clone();
                        st.env.declare_var(VarKey::Local(tmp), &eff);
                        if let Some(lid) = extract_place_local(bound) {
                            st.env.snapshot_var(VarKey::Local(tmp), VarKey::Local(lid));
                        } else {
                            this.bind_expr_facts(tmp, bound, st);
                        }
                        tmp
                    };

                self.check_expr(&fr.start, state, &RefinementShape::None, CheckMode::Inspect);
                let snap_start = snapshot_bound(self, &fr.start, state);
                self.check_expr(&fr.step, state, &RefinementShape::None, CheckMode::Inspect);
                let snap_step = snapshot_bound(self, &fr.step, state);
                self.check_expr(
                    &fr.finish,
                    state,
                    &RefinementShape::None,
                    CheckMode::Inspect,
                );
                let snap_finish = snapshot_bound(self, &fr.finish, state);

                let mut mutated = BTreeSet::new();
                collect_mutated_locals(&fr.body, &mut mutated);
                for id in &mutated {
                    self.kill_local_state(*id, true, state);
                }
                let mut body_state = state.clone();
                self.local_types.insert(fr.local.id, fr.local.ty.clone());
                self.local_immutable.insert(fr.local.id);
                let eff = self.effective_type(&fr.local.ty).clone();
                body_state.env.declare_var(VarKey::Local(fr.local.id), &eff);
                // Determine loop direction soundly from `fr.descending` and `snap_step`.
                let direction: Option<bool> = if fr.descending {
                    Some(false)
                } else if let Some(&(slo, shi)) =
                    body_state.env.intervals.get(&VarKey::Local(snap_step))
                {
                    if slo > 0 {
                        Some(true)
                    } else if shi < 0 {
                        Some(false)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(ascending) = direction {
                    let start_op = match (ascending, fr.start_open) {
                        (true, false) => CmpOp::Ge,
                        (true, true) => CmpOp::Gt,
                        (false, false) => CmpOp::Le,
                        (false, true) => CmpOp::Lt,
                    };
                    body_state.env.assume_pred(&RefPred::IntCmp {
                        op: start_op,
                        lhs: RefIntExpr::Var(VarKey::Local(fr.local.id)),
                        rhs: RefIntExpr::Var(VarKey::Local(snap_start)),
                    });
                    let finish_op = match (ascending, fr.exclusive) {
                        (true, false) => CmpOp::Le,
                        (true, true) => CmpOp::Lt,
                        (false, false) => CmpOp::Ge,
                        (false, true) => CmpOp::Gt,
                    };
                    body_state.env.assume_pred(&RefPred::IntCmp {
                        op: finish_op,
                        lhs: RefIntExpr::Var(VarKey::Local(fr.local.id)),
                        rhs: RefIntExpr::Var(VarKey::Local(snap_finish)),
                    });
                }
                self.check_expr(
                    &fr.body,
                    &mut body_state,
                    &RefinementShape::None,
                    CheckMode::Inspect,
                );
                self.drop_temp_local(snap_start, state);
                self.drop_temp_local(snap_step, state);
                self.drop_temp_local(snap_finish, state);
                for id in &mutated {
                    self.kill_local_state(*id, true, state);
                }
            }

            TypedExprKind::ForEach(fe) => {
                self.check_expr(
                    &fe.source,
                    state,
                    &RefinementShape::None,
                    CheckMode::Inspect,
                );
                let mut mutated = BTreeSet::new();
                collect_mutated_locals(&fe.body, &mut mutated);
                for id in &mutated {
                    self.kill_local_state(*id, true, state);
                }
                let mut body_state = state.clone();
                self.local_types.insert(fe.local.id, fe.local.ty.clone());
                if !fe.local.mutable {
                    self.local_immutable.insert(fe.local.id);
                }
                let eff = self.effective_type(&fe.local.ty).clone();
                body_state.env.declare_var(VarKey::Local(fe.local.id), &eff);
                if let Some(elem_shape) = self.infer_expr_elem_shape(&fe.source, state) {
                    self.apply_shape_to_local(fe.local.id, &elem_shape, &mut body_state);
                }
                if let Some(nt_spec) = self.newtype_spec(&fe.local.ty) {
                    let inst = nt_spec.pred.substitute_self(
                        RefIntExpr::Var(VarKey::Local(fe.local.id)),
                        Some(VarKey::Len(fe.local.id)),
                    );
                    body_state.env.assume_pred(&inst);
                }
                self.record_proven_local_facts(fe.local.id, &fe.local.ty, &body_state.env);
                self.check_expr(
                    &fe.body,
                    &mut body_state,
                    &RefinementShape::None,
                    CheckMode::Inspect,
                );
                for id in &mutated {
                    self.kill_local_state(*id, true, state);
                }
            }

            TypedExprKind::While {
                condition: cond,
                body,
            } => {
                let mut mutated = BTreeSet::new();
                collect_mutated_locals(cond, &mut mutated);
                collect_mutated_locals(body, &mut mutated);
                for id in &mutated {
                    self.kill_local_state(*id, true, state);
                }
                self.check_expr(cond, state, &RefinementShape::None, CheckMode::Inspect);
                let mut body_state = state.clone();
                let (pt, _) = self.typed_cond_to_preds(cond, &state.env);
                if let Some(p) = pt {
                    body_state.env.assume_pred(&p);
                }
                self.check_expr(
                    body,
                    &mut body_state,
                    &RefinementShape::None,
                    CheckMode::Inspect,
                );
                for id in &mutated {
                    self.kill_local_state(*id, true, state);
                }
            }

            TypedExprKind::Binary(BinaryOp::And, lhs, rhs) => {
                // Short-circuit `&&`: RHS runs only when LHS is true; join short-circuit path
                // with RHS path so facts/asserts inside an unevaluated RHS never leak.
                self.check_expr(lhs, state, &RefinementShape::None, CheckMode::Inspect);
                let (lhs_t, lhs_f) = self.typed_cond_to_preds(lhs, &state.env);
                let mut rhs_state = state.clone();
                if let Some(pt) = &lhs_t {
                    rhs_state.env.assume_pred(pt);
                }
                self.check_expr(
                    rhs,
                    &mut rhs_state,
                    &RefinementShape::None,
                    CheckMode::Inspect,
                );
                let mut short_state = state.clone();
                if let Some(pf) = &lhs_f {
                    short_state.env.assume_pred(pf);
                }
                *state = self.join_states(&short_state, &rhs_state);
                self.finish_leaf_obligations(expr, state, expected, mode);
            }

            TypedExprKind::Binary(BinaryOp::Or, lhs, rhs) => {
                // Short-circuit `||`: RHS runs only when LHS is false; join short-circuit path
                // with RHS path so facts/asserts inside an unevaluated RHS never leak.
                self.check_expr(lhs, state, &RefinementShape::None, CheckMode::Inspect);
                let (lhs_t, lhs_f) = self.typed_cond_to_preds(lhs, &state.env);
                let mut rhs_state = state.clone();
                if let Some(pf) = &lhs_f {
                    rhs_state.env.assume_pred(pf);
                }
                self.check_expr(
                    rhs,
                    &mut rhs_state,
                    &RefinementShape::None,
                    CheckMode::Inspect,
                );
                let mut short_state = state.clone();
                if let Some(pt) = &lhs_t {
                    short_state.env.assume_pred(pt);
                }
                *state = self.join_states(&short_state, &rhs_state);
                self.finish_leaf_obligations(expr, state, expected, mode);
            }

            TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs) => {
                // Saturated pipeline calls (`xs |> f a` -> `f a xs`, `x |> f` -> `f x`) evaluate
                // `lhs` FIRST at runtime, before any arguments of `rhs`.
                match &rhs.kind {
                    TypedExprKind::Call(callee, args) => {
                        let mut combined = Vec::with_capacity(args.len() + 1);
                        combined.extend(args.iter().cloned());
                        combined.push((**lhs).clone());
                        self.check_call(expr, callee, &combined, true, state, expected, mode);
                    }
                    _ => {
                        self.check_call(
                            expr,
                            rhs,
                            std::slice::from_ref(lhs.as_ref()),
                            true,
                            state,
                            expected,
                            mode,
                        );
                    }
                }
            }

            TypedExprKind::Call(callee, args) => {
                self.check_call(expr, callee, args, false, state, expected, mode);
            }

            TypedExprKind::Function(FunctionRef::User(id))
            | TypedExprKind::GenericFunction(id, _) => {
                // Uncalled function value (not the direct callee of a `Call`): validate both
                // precondition soundness (`E1005`) and full contravariant/covariant `Func` shape
                // obligations (including unrefined functions converted to refined return types!).
                let type_args = match &expr.kind {
                    TypedExprKind::GenericFunction(_, ta) => ta.as_slice(),
                    _ => &[],
                };
                let meta = self.names.function_refinements.get(id);
                let arity = self.functions[*id].parameters.len();
                let const_vals = self.callee_const_param_values(*id, type_args);
                if let Some(m) = meta
                    && (m.has_dependent_contract || !m.refines.is_empty())
                {
                    self.diagnostics.push(Diagnostic::of(
                        DiagnosticKind::DependentRefinementPartialApplication,
                        format!(
                            "cannot use '{}' as an unapplied function value because it carries static refinement preconditions; call it directly with its arguments",
                            self.functions[*id].qualified_name()
                        ),
                        expr.span,
                    ));
                    return;
                }
                let src_params: Vec<RefinementShape> = meta.map_or_else(
                    || vec![RefinementShape::None; arity],
                    |m| {
                        m.param_shapes
                            .iter()
                            .map(|s| substitute_shape_const_params(s, &const_vals))
                            .collect()
                    },
                );
                let src_ret = meta.map_or(RefinementShape::None, |m| {
                    substitute_shape_const_params(&m.return_shape, &const_vals)
                });
                let has_param_ref = src_params.iter().any(|s| !s.is_none());
                if let RefinementShape::Func {
                    params: ep,
                    ret: er,
                } = expected
                {
                    let params_ok = ep.len() == src_params.len()
                        && ep
                            .iter()
                            .zip(&src_params)
                            .all(|(p, req)| self.shape_implies(p, req));
                    let ret_ok = self.shape_implies(&src_ret, er);
                    if !params_ok {
                        self.diagnostics.push(Diagnostic::of(
                            DiagnosticKind::DependentRefinementPartialApplication,
                            format!(
                                "cannot use '{}' as a function value without matching parameter refinements",
                                self.functions[*id].qualified_name()
                            ),
                            expr.span,
                        ));
                    } else if !ret_ok {
                        self.diagnostics.push(Diagnostic::of(
                            DiagnosticKind::RefinementUnproven,
                            format!(
                                "function '{}' does not satisfy the expected refined return type",
                                self.functions[*id].qualified_name()
                            ),
                            expr.span,
                        ));
                    }
                } else if has_param_ref {
                    self.diagnostics.push(Diagnostic::of(
                        DiagnosticKind::DependentRefinementPartialApplication,
                        format!(
                            "cannot use '{}' as an unapplied function value because it carries static refinement preconditions; call it directly with its arguments",
                            self.functions[*id].qualified_name()
                        ),
                        expr.span,
                    ));
                }
            }

            TypedExprKind::Record(fields) => {
                let rec_info = match refinement::peel_ref(&expr.ty) {
                    Type::Record(id, args) => Some((*id, args.as_ref())),
                    _ => None,
                };
                for (field_idx, field_expr) in fields {
                    let decl_shape = rec_info
                        .and_then(|(rid, rargs)| {
                            self.declared_record_field_shape(rid, rargs, *field_idx)
                        })
                        .unwrap_or(RefinementShape::None);
                    let exp_field_shape = match (rec_info, expected) {
                        (
                            Some((rid, _)),
                            RefinementShape::Record {
                                record_id: exp_rid,
                                args,
                            },
                        ) if *exp_rid == rid => {
                            self.record_field_instantiated_shape(rid, *field_idx, args)
                        }
                        _ => RefinementShape::None,
                    };
                    if !decl_shape.is_none() && !exp_field_shape.is_none() {
                        self.check_expr(field_expr, state, &decl_shape, CheckMode::Value);
                        self.prove_expr_shape(field_expr, &exp_field_shape, state, None);
                    } else if !decl_shape.is_none() {
                        self.check_expr(field_expr, state, &decl_shape, CheckMode::Value);
                    } else {
                        self.check_expr(field_expr, state, &exp_field_shape, CheckMode::Value);
                    }
                }
                if let Some(outer_spec) = expected.leaf() {
                    self.prove_leaf_spec(expr, outer_spec, state, None);
                }
                if mode == CheckMode::Return {
                    self.prove_return_obligations(expr, state);
                }
            }

            TypedExprKind::RecordUpdate { base, fields } => {
                self.check_expr(base, state, &RefinementShape::None, CheckMode::Inspect);
                let rec_info = match refinement::peel_ref(&expr.ty) {
                    Type::Record(id, args) => Some((*id, args.as_ref())),
                    _ => None,
                };
                let mut updated = BTreeSet::new();
                for (field_idx, field_expr) in fields {
                    updated.insert(*field_idx);
                    let decl_shape = rec_info
                        .and_then(|(rid, rargs)| {
                            self.declared_record_field_shape(rid, rargs, *field_idx)
                        })
                        .unwrap_or(RefinementShape::None);
                    let exp_field_shape = match (rec_info, expected) {
                        (
                            Some((rid, _)),
                            RefinementShape::Record {
                                record_id: exp_rid,
                                args,
                            },
                        ) if *exp_rid == rid => {
                            self.record_field_instantiated_shape(rid, *field_idx, args)
                        }
                        _ => RefinementShape::None,
                    };
                    if !decl_shape.is_none() && !exp_field_shape.is_none() {
                        self.check_expr(field_expr, state, &decl_shape, CheckMode::Value);
                        self.prove_expr_shape(field_expr, &exp_field_shape, state, None);
                    } else if !decl_shape.is_none() {
                        self.check_expr(field_expr, state, &decl_shape, CheckMode::Value);
                    } else {
                        self.check_expr(field_expr, state, &exp_field_shape, CheckMode::Value);
                    }
                }
                // Verify untouched fields inherited from `base` satisfy any expected generic
                // record argument refinements.
                if let (
                    Some((rid, _)),
                    RefinementShape::Record {
                        record_id: exp_rid,
                        args,
                    },
                ) = (rec_info, expected)
                    && *exp_rid == rid
                {
                    let field_count = self.records[rid].fields.len();
                    for fidx in 0..field_count {
                        if updated.contains(&fidx) {
                            continue;
                        }
                        let req = self.record_field_instantiated_shape(rid, fidx, args);
                        if req.is_none() {
                            continue;
                        }
                        let src = self
                            .record_field_shape(base, fidx, state)
                            .unwrap_or(RefinementShape::None);
                        if !self.shape_implies(&src, &req) {
                            self.diagnostics.push(Diagnostic::of(
                                DiagnosticKind::RefinementUnproven,
                                "cannot statically prove unchanged record field refinement in record update",
                                expr.span,
                            ));
                        }
                    }
                }
                if let Some(outer_spec) = expected.leaf() {
                    self.prove_leaf_spec(expr, outer_spec, state, None);
                }
                if mode == CheckMode::Return {
                    self.prove_return_obligations(expr, state);
                }
            }

            TypedExprKind::Construct {
                union_id,
                case_id,
                payload,
            } => {
                if let Some(payload_expr) = payload {
                    let uargs: &[Type] = match refinement::peel_ref(&expr.ty) {
                        Type::Union(_, ta) => ta,
                        _ => &[],
                    };
                    let decl_shape = self
                        .declared_union_case_shape(*union_id, uargs, *case_id)
                        .unwrap_or(RefinementShape::None);
                    let exp_payload_shape = match expected {
                        RefinementShape::Union {
                            union_id: exp_uid,
                            args,
                        } if exp_uid == union_id => {
                            self.union_case_instantiated_shape(*union_id, *case_id, args)
                        }
                        _ => RefinementShape::None,
                    };
                    if !decl_shape.is_none() && !exp_payload_shape.is_none() {
                        // Validate payload once against declared shape, then prove expected shape.
                        self.check_expr(payload_expr, state, &decl_shape, CheckMode::Value);
                        self.prove_expr_shape(payload_expr, &exp_payload_shape, state, None);
                    } else if !decl_shape.is_none() {
                        self.check_expr(payload_expr, state, &decl_shape, CheckMode::Value);
                    } else {
                        self.check_expr(payload_expr, state, &exp_payload_shape, CheckMode::Value);
                    }
                }
                // Check any outer leaf refinement or `@returns`; union payload args were already
                // validated above (nullary constructors like `None` vacuously satisfy payload args).
                if let Some(outer_spec) = expected.leaf() {
                    self.prove_leaf_spec(expr, outer_spec, state, None);
                }
                if mode == CheckMode::Return {
                    self.prove_return_obligations(expr, state);
                }
            }

            TypedExprKind::CaseConstructor {
                union_id,
                case_id,
                args: ctor_args,
            } => {
                // Validate a union case used as a first-class constructor value (`Some`, `Port`).
                let decl_shape = self
                    .declared_union_case_shape(*union_id, ctor_args, *case_id)
                    .unwrap_or(RefinementShape::None);
                if !decl_shape.is_none() {
                    let allowed_func_shape = matches!(
                        expected,
                        RefinementShape::Func { params, .. }
                            if params.len() == 1 && self.shape_implies(&params[0], &decl_shape)
                    );
                    if !allowed_func_shape {
                        self.diagnostics.push(Diagnostic::of(
                            DiagnosticKind::RefinementUnproven,
                            "cannot use a union case constructor with refined payload as an unrefined function value",
                            expr.span,
                        ));
                    }
                } else if let RefinementShape::Func { params, ret } = expected
                    && let RefinementShape::Union {
                        union_id: exp_uid,
                        args,
                    } = ret.as_ref()
                    && exp_uid == union_id
                {
                    let req = self.union_case_instantiated_shape(*union_id, *case_id, args);
                    if !req.is_none()
                        && !params.first().is_some_and(|p| self.shape_implies(p, &req))
                    {
                        self.diagnostics.push(Diagnostic::of(
                            DiagnosticKind::RefinementUnproven,
                            "cannot use union case constructor as function returning refined union without matching parameter refinement",
                            expr.span,
                        ));
                    }
                }
            }

            TypedExprKind::Array(elems) | TypedExprKind::List(elems) => {
                let elem_expected = match expected {
                    RefinementShape::Elem { elem, .. } => elem.as_ref(),
                    _ => &RefinementShape::None,
                };
                for elem in elems {
                    self.check_expr(elem, state, elem_expected, CheckMode::Value);
                }
                // Check outer refinement (e.g. `{ xs: [i32] | xs.length > 0 }`) and `@returns`.
                if let Some(outer_spec) = expected.leaf() {
                    self.prove_leaf_spec(expr, outer_spec, state, None);
                }
                if mode == CheckMode::Return {
                    self.prove_return_obligations(expr, state);
                }
            }

            TypedExprKind::NewArray(len, init) | TypedExprKind::NewList(len, init) => {
                self.check_expr(len, state, &RefinementShape::None, CheckMode::Inspect);
                let elem_expected = match expected {
                    RefinementShape::Elem { elem, .. } => elem.as_ref(),
                    _ => &RefinementShape::None,
                };
                if let TypedExprKind::Lambda(lam) = &init.kind
                    && lam.parameters.len() == 1
                {
                    // Snapshot `len` before invalidating mutable captures inside the repeatable
                    // initializer callback, and check early `return`s against `elem_expected`.
                    let mut lam_state = state.clone();
                    let snap_len = self.fresh_temp();
                    let len_eff = self.effective_type(&len.ty).clone();
                    lam_state.env.declare_var(VarKey::Local(snap_len), &len_eff);
                    if let Some(lid) = extract_place_local(len) {
                        lam_state
                            .env
                            .snapshot_var(VarKey::Local(snap_len), VarKey::Local(lid));
                    } else {
                        self.bind_expr_facts(snap_len, len, &mut lam_state);
                    }
                    let mut_ids: Vec<usize> = self
                        .local_types
                        .keys()
                        .copied()
                        .filter(|id| !self.local_immutable.contains(id))
                        .collect();
                    for id in mut_ids {
                        self.kill_local_state(id, true, &mut lam_state);
                    }
                    let idx_local = &lam.parameters[0];
                    self.local_types.insert(idx_local.id, idx_local.ty.clone());
                    self.local_immutable.insert(idx_local.id);
                    lam_state
                        .env
                        .declare_var(VarKey::Local(idx_local.id), &idx_local.ty);
                    lam_state.env.assume_pred(&RefPred::IntCmp {
                        op: CmpOp::Ge,
                        lhs: RefIntExpr::Var(VarKey::Local(idx_local.id)),
                        rhs: RefIntExpr::Const(0),
                    });
                    lam_state.env.assume_pred(&RefPred::IntCmp {
                        op: CmpOp::Lt,
                        lhs: RefIntExpr::Var(VarKey::Local(idx_local.id)),
                        rhs: RefIntExpr::Var(VarKey::Local(snap_len)),
                    });
                    let saved_ret =
                        std::mem::replace(&mut self.current_return_shape, elem_expected.clone());
                    let saved_rets = std::mem::take(&mut self.current_returns);
                    self.check_expr(&lam.body, &mut lam_state, elem_expected, CheckMode::Value);
                    self.current_return_shape = saved_ret;
                    self.current_returns = saved_rets;
                    // Invalidate outer locals mutated inside the initializer in caller continuation.
                    let mut lam_muts = BTreeSet::new();
                    collect_mutated_locals(&lam.body, &mut lam_muts);
                    for id in lam_muts {
                        self.kill_local_state(id, true, state);
                    }
                } else {
                    // Non-lambda initializer (e.g. `new [i32](1, zero)`): require the initializer's
                    // return shape to imply `elem_expected`.
                    let init_expected = if elem_expected.is_none() {
                        RefinementShape::None
                    } else {
                        RefinementShape::Func {
                            params: vec![RefinementShape::None],
                            ret: Box::new(elem_expected.clone()),
                        }
                    };
                    self.check_expr(init, state, &init_expected, CheckMode::Value);
                }
                if let Some(outer_spec) = expected.leaf() {
                    self.prove_leaf_spec(expr, outer_spec, state, None);
                }
                if mode == CheckMode::Return {
                    self.prove_return_obligations(expr, state);
                }
            }

            TypedExprKind::Tuple(items) => {
                let item_mode = if mode == CheckMode::Inspect {
                    CheckMode::Inspect
                } else {
                    CheckMode::Value
                };
                for (i, item) in items.iter().enumerate() {
                    let sub = match expected {
                        RefinementShape::Tuple(shapes) => {
                            shapes.get(i).unwrap_or(&RefinementShape::None)
                        }
                        _ => &RefinementShape::None,
                    };
                    self.check_expr(item, state, sub, item_mode);
                }
                if mode == CheckMode::Return {
                    self.prove_return_obligations(expr, state);
                }
            }

            TypedExprKind::Lambda(lam) => {
                // Inside a lambda, kill mutable outer locals (could be mutated before/between calls).
                let mut lam_state = state.clone();
                let mut_ids: Vec<usize> = self
                    .local_types
                    .keys()
                    .copied()
                    .filter(|id| !self.local_immutable.contains(id))
                    .collect();
                for id in mut_ids {
                    self.kill_local_state(id, true, &mut lam_state);
                }
                let (param_shapes, ret_shape) = match expected {
                    RefinementShape::Func { params, ret } => (params.as_slice(), ret.as_ref()),
                    _ => (&[][..], &RefinementShape::None),
                };
                for (idx, p) in lam.parameters.iter().enumerate() {
                    self.local_types.insert(p.id, p.ty.clone());
                    if !p.mutable {
                        self.local_immutable.insert(p.id);
                    }
                    let eff = self.effective_type(&p.ty).clone();
                    lam_state.env.declare_var(VarKey::Local(p.id), &eff);
                    if let Some(ps) = param_shapes.get(idx) {
                        self.apply_shape_to_local(p.id, ps, &mut lam_state);
                    }
                }
                let saved_ret =
                    std::mem::replace(&mut self.current_return_shape, ret_shape.clone());
                let saved_rets = std::mem::take(&mut self.current_returns);
                self.check_expr(&lam.body, &mut lam_state, ret_shape, CheckMode::Value);
                self.current_return_shape = saved_ret;
                self.current_returns = saved_rets;
            }

            _ => {
                // Visit child expressions in order, then check leaf obligations on `expr`.
                let mut children = Vec::new();
                let _ = expr.try_for_each_child(&mut |child| {
                    children.push(child);
                    Ok(())
                });
                for child in children {
                    self.check_expr(child, state, &RefinementShape::None, CheckMode::Inspect);
                }
                self.finish_leaf_obligations(expr, state, expected, mode);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_call(
        &mut self,
        expr: &TypedExpr,
        callee: &TypedExpr,
        args: &[TypedExpr],
        eval_last_arg_first: bool,
        state: &mut FlowState,
        expected: &RefinementShape,
        mode: CheckMode,
    ) {
        let eval_order: Vec<usize> = if eval_last_arg_first && args.len() > 1 {
            std::iter::once(args.len() - 1)
                .chain(0..args.len() - 1)
                .collect()
        } else {
            (0..args.len()).collect()
        };

        // 1. Built-in `assert` / `assert_msg` / `$requires`: assume predicate after checking args.
        if let TypedExprKind::Function(FunctionRef::Builtin(inst)) = &callee.kind {
            for &k in &eval_order {
                self.check_expr(&args[k], state, &RefinementShape::None, CheckMode::Value);
            }
            if matches!(inst.builtin, Builtin::Assert | Builtin::ContractRequires)
                && let Some(cond) = args.first()
            {
                let (pt, _) = self.typed_cond_to_preds(cond, &state.env);
                if let Some(pred) = pt {
                    state.env.assume_pred(&pred);
                }
            }
            self.finish_leaf_obligations(expr, state, expected, mode);
            return;
        }

        // 2. Direct user function call (monomorphic or generic).
        let direct_target = match &callee.kind {
            TypedExprKind::Function(FunctionRef::User(id)) => Some((*id, &[][..])),
            TypedExprKind::GenericFunction(id, type_args) => Some((*id, type_args.as_slice())),
            _ => None,
        };

        if let Some((callee_id, type_args)) = direct_target {
            let meta = self.names.function_refinements.get(&callee_id).cloned();
            let callee_arity = self.functions[callee_id].parameters.len();
            let callee_const_vals = self.callee_const_param_values(callee_id, type_args);

            // Check partial application soundness (A60 D5).
            if let Some(ref m) = meta
                && args.len() < callee_arity
            {
                let unsupplied_refines = m.refines.iter().any(|(pred, _)| {
                    let mut vars = BTreeSet::new();
                    pred.collect_vars(&mut vars);
                    vars.iter().any(|k| match *k {
                        VarKey::Param(i) | VarKey::ParamLen(i) => i >= args.len(),
                        _ => false,
                    })
                });
                let unsupplied_param_shape =
                    m.param_shapes.iter().skip(args.len()).any(|s| !s.is_none());
                if m.has_dependent_contract || unsupplied_refines || unsupplied_param_shape {
                    self.diagnostics.push(Diagnostic::of(
                        DiagnosticKind::DependentRefinementPartialApplication,
                        format!(
                            "cannot partially apply '{}' with {} of {} arguments because its static refinement preconditions or '@returns' depend on unsupplied parameters; supply all arguments in a direct call or pipeline",
                            self.functions[callee_id].qualified_name(),
                            args.len(),
                            callee_arity
                        ),
                        expr.span,
                    ));
                }
            }

            // Check each argument in runtime evaluation order (left-to-right; pipeline LHS first)
            // and snapshot its facts IMMEDIATELY so later argument mutations cannot alter earlier args.
            let need_refines = meta.as_ref().is_some_and(|m| !m.refines.is_empty());
            let mut snap_temps: Vec<usize> = Vec::new();
            let mut arg_vars: Vec<VarKey> = vec![VarKey::SelfVal; args.len()];
            let mut arg_len_vars: Vec<VarKey> = vec![VarKey::SelfVal; args.len()];
            for &k in &eval_order {
                let arg = &args[k];
                let pshape = meta
                    .as_ref()
                    .and_then(|m| m.param_shapes.get(k))
                    .map(|s| substitute_shape_const_params(s, &callee_const_vals))
                    .unwrap_or(RefinementShape::None);
                self.check_expr(arg, state, &pshape, CheckMode::Value);
                if need_refines {
                    let tmp = self.fresh_temp();
                    snap_temps.push(tmp);
                    let eff = self.effective_type(&arg.ty).clone();
                    state.env.declare_var(VarKey::Local(tmp), &eff);
                    if let Some(lid) = extract_place_local(arg) {
                        state
                            .env
                            .snapshot_var(VarKey::Local(tmp), VarKey::Local(lid));
                        if refinement::is_length_bearing_type(refinement::peel_ref(&arg.ty)) {
                            state.env.snapshot_var(VarKey::Len(tmp), VarKey::Len(lid));
                        }
                    } else {
                        self.bind_expr_facts(tmp, arg, state);
                    }
                    arg_vars[k] = VarKey::Local(tmp);
                    arg_len_vars[k] = VarKey::Len(tmp);
                }
            }

            // Prove `@refines` preconditions against the evaluation-order snapshots.
            if let Some(ref m) = meta
                && !m.refines.is_empty()
            {
                for (pred, clause_span) in &m.refines {
                    let mut vars = BTreeSet::new();
                    pred.collect_vars(&mut vars);
                    let all_supplied = vars.iter().all(|k| match *k {
                        VarKey::Param(i) | VarKey::ParamLen(i) => i < args.len(),
                        _ => true,
                    });
                    if !all_supplied {
                        continue;
                    }
                    let inst =
                        substitute_call_pred(pred, &arg_vars, &arg_len_vars, &callee_const_vals);
                    if !state.env.proves_pred(&inst) {
                        self.diagnostics.push(
                            Diagnostic::of(
                                DiagnosticKind::RefinementPreconditionUnproven,
                                format!(
                                    "cannot statically prove '@refines' precondition for call to '{}'",
                                    self.functions[callee_id].qualified_name()
                                ),
                                expr.span,
                            )
                            .related(
                                RelatedRole::ExpectedBecause,
                                "static '@refines' precondition is declared here",
                                *clause_span,
                            ),
                        );
                    }
                }
                for tmp in snap_temps {
                    self.drop_temp_local(tmp, state);
                }
            }

            self.finish_leaf_obligations(expr, state, expected, mode);
            return;
        }

        // 3. Indirect / higher-order call: retain and enforce callee `Func` parameter shapes!
        if eval_last_arg_first {
            // Pipeline `lhs |> callee`: `lhs` evaluates before `callee`, but we need `callee`'s
            // shape to check `lhs` against it. Read callee shape before/after checking `lhs`.
            let callee_shape = self.infer_expr_shape(callee, state);
            let param_shapes = match &callee_shape {
                Some(RefinementShape::Func { params, .. }) => params.as_slice(),
                _ => &[],
            };
            for &k in &eval_order {
                let pshape = param_shapes.get(k).unwrap_or(&RefinementShape::None);
                self.check_expr(&args[k], state, pshape, CheckMode::Value);
            }
            self.check_expr(callee, state, &RefinementShape::None, CheckMode::Inspect);
        } else {
            self.check_expr(callee, state, &RefinementShape::None, CheckMode::Inspect);
            let callee_shape = self.infer_expr_shape(callee, state);
            let param_shapes = match &callee_shape {
                Some(RefinementShape::Func { params, .. }) => params.as_slice(),
                _ => &[],
            };
            for &k in &eval_order {
                let pshape = param_shapes.get(k).unwrap_or(&RefinementShape::None);
                self.check_expr(&args[k], state, pshape, CheckMode::Value);
            }
        }
        self.finish_leaf_obligations(expr, state, expected, mode);
    }

    fn callee_const_param_values(
        &self,
        callee_id: usize,
        type_args: &[Type],
    ) -> BTreeMap<usize, RefIntExpr> {
        self.type_const_param_values(&self.functions[callee_id].type_parameters, type_args)
    }

    fn finish_leaf_obligations(
        &mut self,
        expr: &TypedExpr,
        state: &FlowState,
        expected: &RefinementShape,
        mode: CheckMode,
    ) {
        if !expected.is_none() {
            self.prove_expr_shape(expr, expected, state, None);
        } else if mode != CheckMode::Inspect
            && !state.env.unreachable
            && let Some(src_shape) = self.infer_expr_shape(expr, state)
            && !self.shape_implies(&src_shape, &RefinementShape::None)
        {
            self.diagnostics.push(Diagnostic::of(
                DiagnosticKind::RefinementUnproven,
                "cannot discard parameter refinements when converting function value to an unrefined type",
                expr.span,
            ));
        }
        if mode == CheckMode::Return {
            self.prove_return_obligations(expr, state);
        }
    }

    fn prove_expr_shape(
        &mut self,
        expr: &TypedExpr,
        expected: &RefinementShape,
        state: &FlowState,
        decl_span: Option<Span>,
    ) {
        match expected {
            RefinementShape::None => {}
            RefinementShape::Leaf(spec) => {
                self.prove_leaf_spec(expr, spec, state, decl_span);
            }
            RefinementShape::Elem { outer, elem } => {
                if let Some(outer_spec) = outer {
                    self.prove_leaf_spec(expr, outer_spec, state, decl_span);
                }
                if !elem.is_none() {
                    // Empty collection vacuously satisfies any element refinement.
                    let empty = extract_place_local(expr).is_some_and(|id| {
                        state.env.proves_pred(&RefPred::IntCmp {
                            op: CmpOp::Eq,
                            lhs: RefIntExpr::Var(VarKey::Len(id)),
                            rhs: RefIntExpr::Const(0),
                        })
                    });
                    if empty {
                        return;
                    }
                    let src_elem = self.infer_expr_elem_shape(expr, state);
                    let ok = src_elem
                        .as_ref()
                        .is_some_and(|src| self.shape_implies(src, elem));
                    if !ok {
                        let mut diag = Diagnostic::of(
                            DiagnosticKind::RefinementUnproven,
                            "cannot statically prove element refinement for collection",
                            expr.span,
                        );
                        if let Some(sp) = decl_span {
                            diag = diag.related(
                                RelatedRole::ExpectedBecause,
                                "refined collection type is declared here",
                                sp,
                            );
                        }
                        self.diagnostics.push(diag);
                    }
                }
            }
            RefinementShape::Tuple(_)
            | RefinementShape::Record { .. }
            | RefinementShape::Union { .. }
            | RefinementShape::Func { .. } => {
                if state.env.unreachable {
                    return;
                }
                let src = self
                    .infer_expr_shape(expr, state)
                    .unwrap_or(RefinementShape::None);
                let ok = self.shape_implies(&src, expected);
                if !ok {
                    let msg = match expected {
                        RefinementShape::Tuple(_) => {
                            "cannot statically prove tuple component refinements for value"
                        }
                        RefinementShape::Record { .. } => {
                            "cannot statically prove record type argument refinements for value"
                        }
                        RefinementShape::Union { .. } => {
                            "cannot statically prove union payload refinements for value"
                        }
                        RefinementShape::Func { .. } => {
                            "cannot statically prove function refinement signature compatibility"
                        }
                        _ => "cannot statically prove refinement predicate for value",
                    };
                    let mut diag =
                        Diagnostic::of(DiagnosticKind::RefinementUnproven, msg, expr.span);
                    if let Some(sp) = decl_span {
                        diag = diag.related(
                            RelatedRole::ExpectedBecause,
                            "refinement constraint is declared here",
                            sp,
                        );
                    }
                    self.diagnostics.push(diag);
                }
            }
        }
    }

    fn prove_leaf_spec(
        &mut self,
        expr: &TypedExpr,
        spec: &RefinedSpec,
        state: &FlowState,
        decl_span: Option<Span>,
    ) {
        if state.env.unreachable {
            return;
        }
        // Fast path 1: direct local variable (preserves all zone / diff facts without cloning).
        if let Some(lid) = extract_place_local(expr) {
            let inst = spec
                .pred
                .substitute_self(RefIntExpr::Var(VarKey::Local(lid)), Some(VarKey::Len(lid)));
            if state.env.proves_pred(&inst) {
                return;
            }
        }
        // General path: bind expression's full facts (literals, arithmetic, calls, fields, floats,
        // lengths) to a typed temp local so `int_shapes` retains the exact operand bit width.
        let mut check_state = state.clone();
        let tmp = self.fresh_temp();
        let eff = self.effective_type(&expr.ty).clone();
        check_state.env.declare_var(VarKey::Local(tmp), &eff);
        self.bind_expr_facts(tmp, expr, &mut check_state);
        let inst = spec
            .pred
            .substitute_self(RefIntExpr::Var(VarKey::Local(tmp)), Some(VarKey::Len(tmp)));
        if check_state.env.proves_pred(&inst) {
            return;
        }

        let mut diag = Diagnostic::of(
            DiagnosticKind::RefinementUnproven,
            "cannot statically prove refinement predicate for value",
            expr.span,
        );
        if let Some(sp) = decl_span {
            diag = diag.related(
                RelatedRole::ExpectedBecause,
                "refinement constraint is declared here",
                sp,
            );
        } else if spec.span.end > spec.span.start {
            diag = diag.related(
                RelatedRole::ExpectedBecause,
                "refinement type is declared here",
                spec.span,
            );
        }
        self.diagnostics.push(diag);
    }

    fn prove_return_obligations(&mut self, expr: &TypedExpr, state: &FlowState) {
        if state.env.unreachable || self.current_returns.is_empty() {
            return;
        }
        let obligations = self.current_returns.clone();
        let mut check_state = state.clone();
        let (res_var, res_len) = if let Some(lid) = extract_place_local(expr) {
            (VarKey::Local(lid), VarKey::Len(lid))
        } else {
            let tmp = self.fresh_temp();
            let eff = self.effective_type(&expr.ty).clone();
            check_state.env.declare_var(VarKey::Local(tmp), &eff);
            self.bind_expr_facts(tmp, expr, &mut check_state);
            (VarKey::Local(tmp), VarKey::Len(tmp))
        };
        for (pred, clause_span) in obligations {
            let inst = pred.map_vars(&mut |k| match k {
                VarKey::ResultVal => RefIntExpr::Var(res_var),
                VarKey::ResultLen => RefIntExpr::Var(res_len),
                other => RefIntExpr::Var(other),
            });
            if !check_state.env.proves_pred(&inst) {
                self.diagnostics.push(
                    Diagnostic::of(
                        DiagnosticKind::RefinementPostconditionUnproven,
                        "cannot statically prove '@returns' postcondition on this exit path",
                        expr.span,
                    )
                    .related(
                        RelatedRole::ExpectedBecause,
                        "static '@returns' postcondition is declared here",
                        clause_span,
                    ),
                );
            }
        }
    }

    fn bind_expr_facts(&mut self, local_id: usize, expr: &TypedExpr, state: &mut FlowState) {
        // 1. Direct local / borrow / deref alias.
        if let Some(src_id) = extract_place_local(expr) {
            if src_id != local_id {
                let eff = self.effective_type(&expr.ty);
                if refinement::type_int_shape(eff).is_some() {
                    state
                        .env
                        .add_equal(VarKey::Local(local_id), VarKey::Local(src_id));
                }
                if refinement::is_length_bearing_type(refinement::peel_ref(&expr.ty)) {
                    state
                        .env
                        .add_equal(VarKey::Len(local_id), VarKey::Len(src_id));
                }
                if let Some(&ff) = state.env.floats.get(&VarKey::Local(src_id)) {
                    state.env.floats.insert(VarKey::Local(local_id), ff);
                }
                if let Some(&b) = state.env.bools.get(&VarKey::Local(src_id)) {
                    state.env.bools.insert(VarKey::Local(local_id), b);
                }
                if let Some(elem_shape) = state.local_elem_shapes.get(&src_id).cloned() {
                    state.local_elem_shapes.insert(local_id, elem_shape);
                }
                if let Some(shape) = state.local_shapes.get(&src_id).cloned() {
                    state.local_shapes.insert(local_id, shape);
                }
                if let Some(origin) = state.try_make_bindings.get(&src_id).cloned() {
                    state.try_make_bindings.insert(local_id, origin);
                }
            }
            return;
        }

        // 2. Non-wrapping integer / length expression.
        if let Some(int_e) = self.typed_expr_to_int_checked(expr, &state.env) {
            state.env.assume_pred(&RefPred::IntCmp {
                op: CmpOp::Eq,
                lhs: RefIntExpr::Var(VarKey::Local(local_id)),
                rhs: int_e,
            });
            return;
        }

        // 3. Float / decimal / rational constant.
        if let Some(fv) = refinement::typed_float_const(expr) {
            let mut ff = FloatFact::default();
            ff.assume_cmp(CmpOp::Eq, fv);
            state.env.floats.insert(VarKey::Local(local_id), ff);
            return;
        }

        // 4. Boolean constant.
        if let TypedExprKind::Bool(b) = expr.kind {
            state.env.bools.insert(VarKey::Local(local_id), b);
            return;
        }

        // 4b. Conditional expression: join branch facts for `let x = if ... then ... else ...`.
        if let TypedExprKind::If {
            condition,
            then_branch,
            else_branch,
        } = &expr.kind
        {
            let (pred_true, pred_false) = self.typed_cond_to_preds(condition, &state.env);
            let mut then_state = state.clone();
            let mut else_state = state.clone();
            if let Some(pt) = &pred_true {
                then_state.env.assume_pred(pt);
            }
            if let Some(pf) = &pred_false {
                else_state.env.assume_pred(pf);
            }
            self.bind_expr_facts(local_id, then_branch, &mut then_state);
            self.bind_expr_facts(local_id, else_branch, &mut else_state);
            let joined = self.join_states(&then_state, &else_state);
            if let Some(&(lo, hi)) = joined.env.intervals.get(&VarKey::Local(local_id)) {
                state.env.assume_pred(&RefPred::IntCmp {
                    op: CmpOp::Ge,
                    lhs: RefIntExpr::Var(VarKey::Local(local_id)),
                    rhs: RefIntExpr::Const(lo),
                });
                state.env.assume_pred(&RefPred::IntCmp {
                    op: CmpOp::Le,
                    lhs: RefIntExpr::Var(VarKey::Local(local_id)),
                    rhs: RefIntExpr::Const(hi),
                });
            }
            for (&(u, v), &c) in &joined.env.diffs {
                if u == VarKey::Local(local_id) || v == VarKey::Local(local_id) {
                    state.env.assume_pred(&RefPred::IntCmp {
                        op: CmpOp::Le,
                        lhs: RefIntExpr::Sub(
                            Box::new(RefIntExpr::Var(u)),
                            Box::new(RefIntExpr::Var(v)),
                        ),
                        rhs: RefIntExpr::Const(c),
                    });
                }
            }
            if joined.env.proves_non_zero(VarKey::Local(local_id)) {
                state.env.assume_pred(&RefPred::IntCmp {
                    op: CmpOp::Ne,
                    lhs: RefIntExpr::Var(VarKey::Local(local_id)),
                    rhs: RefIntExpr::Const(0),
                });
            }
            if let Some(&ff) = joined.env.floats.get(&VarKey::Local(local_id)) {
                state.env.floats.insert(VarKey::Local(local_id), ff);
            }
            if let Some(s) = joined.local_shapes.get(&local_id).cloned() {
                state.local_shapes.insert(local_id, s);
            }
            if let Some(es) = joined.local_elem_shapes.get(&local_id).cloned() {
                state.local_elem_shapes.insert(local_id, es);
            }
            return;
        }

        // 5. Array / NewArray / String length & element shapes.
        match &expr.kind {
            TypedExprKind::Array(elems) => {
                state.env.assume_pred(&RefPred::IntCmp {
                    op: CmpOp::Eq,
                    lhs: RefIntExpr::Var(VarKey::Len(local_id)),
                    rhs: RefIntExpr::Const(elems.len() as i128),
                });
                return;
            }
            TypedExprKind::NewArray(len, _) => {
                if let Some(len_int) = self.typed_expr_to_int_checked(len, &state.env) {
                    state.env.assume_pred(&RefPred::IntCmp {
                        op: CmpOp::Eq,
                        lhs: RefIntExpr::Var(VarKey::Len(local_id)),
                        rhs: len_int,
                    });
                }
                return;
            }
            TypedExprKind::String(lit) => {
                let len = match lit {
                    crate::syntax::StringLiteral::Utf16(units) => units.len(),
                    crate::syntax::StringLiteral::Utf8(s) => s.len(),
                };
                state.env.assume_pred(&RefPred::IntCmp {
                    op: CmpOp::Eq,
                    lhs: RefIntExpr::Var(VarKey::Len(local_id)),
                    rhs: RefIntExpr::Const(len as i128),
                });
                return;
            }
            _ => {}
        }

        // 6. Field read from a record (declared or generic record arg refinement) or tuple projection.
        if let TypedExprKind::Field(base, field_idx) = &expr.kind {
            if let Some(fshape) = self.record_field_shape(base, *field_idx, state) {
                self.apply_shape_to_local(local_id, &fshape, state);
                return;
            }
            if matches!(refinement::peel_ref(&base.ty), Type::Tuple(_))
                && let Some(RefinementShape::Tuple(items)) = self.infer_expr_shape(base, state)
                && let Some(item_shape) = items.get(*field_idx)
            {
                self.apply_shape_to_local(local_id, item_shape, state);
                return;
            }
        }

        // 6b. Tuple literal: record per-component inferred shapes for non-literal propagation.
        if let TypedExprKind::Tuple(items) = &expr.kind {
            let mut shapes = Vec::with_capacity(items.len());
            let mut any = false;
            for item in items {
                let s = self
                    .infer_expr_shape_in_state(item, state)
                    .unwrap_or(RefinementShape::None);
                any |= !s.is_none();
                shapes.push(s);
            }
            if any {
                state
                    .local_shapes
                    .insert(local_id, RefinementShape::Tuple(shapes));
            }
            return;
        }

        // 6c. Union constructor: propagate union payload shape when constructing refined unions.
        if let TypedExprKind::Construct { .. } = &expr.kind
            && let Some(shape) = self.infer_expr_shape_in_state(expr, state)
        {
            state.local_shapes.insert(local_id, shape);
            return;
        }

        // 7. Array/Vec indexing into a collection with refined elements.
        if let TypedExprKind::Index(arr, _) = &expr.kind
            && let Some(elem_shape) = self.infer_expr_elem_shape(arr, state)
        {
            self.apply_shape_to_local(local_id, &elem_shape, state);
            return;
        }

        // 8. Function call: propagate `return_shape`, `@returns`, and `try_make` origin.
        if let TypedExprKind::Call(callee, args) = &expr.kind {
            let callee_target = match &callee.kind {
                TypedExprKind::Function(FunctionRef::User(id)) => Some((*id, &[][..])),
                TypedExprKind::GenericFunction(id, ta) => Some((*id, ta.as_slice())),
                _ => None,
            };
            if let Some((callee_id, type_args)) = callee_target {
                let callee_consts = self.callee_const_param_values(callee_id, type_args);
                // Record `try_make` origin for subsequent `match` `Some` narrowing.
                if let Some(spec) = self.names.alias_try_make_specs.get(&callee_id) {
                    let arg_local = args.first().and_then(extract_place_local);
                    state.try_make_bindings.insert(
                        local_id,
                        TryMakeOrigin {
                            arg_local,
                            spec: substitute_spec_const_params(spec, &callee_consts),
                            is_newtype: false,
                        },
                    );
                } else if let Some(spec) = self.names.newtype_try_make_specs.get(&callee_id) {
                    let arg_local = args.first().and_then(extract_place_local);
                    state.try_make_bindings.insert(
                        local_id,
                        TryMakeOrigin {
                            arg_local,
                            spec: substitute_spec_const_params(spec, &callee_consts),
                            is_newtype: true,
                        },
                    );
                }
                if let Some(meta) = self.names.function_refinements.get(&callee_id) {
                    let ret_shape =
                        substitute_shape_const_params(&meta.return_shape, &callee_consts);
                    self.apply_shape_to_local(local_id, &ret_shape, state);
                    if !meta.returns.is_empty()
                        && args.len() == self.functions[callee_id].parameters.len()
                    {
                        let mut arg_muts = BTreeSet::new();
                        for arg in args {
                            collect_mutated_locals(arg, &mut arg_muts);
                        }
                        if arg_muts.is_empty() {
                            let mut arg_vars = Vec::with_capacity(args.len());
                            let mut arg_len_vars = Vec::with_capacity(args.len());
                            for arg in args {
                                if let Some(lid) = extract_place_local(arg) {
                                    arg_vars.push(VarKey::Local(lid));
                                    arg_len_vars.push(VarKey::Len(lid));
                                } else {
                                    let tmp = self.fresh_temp();
                                    let eff = self.effective_type(&arg.ty).clone();
                                    state.env.declare_var(VarKey::Local(tmp), &eff);
                                    self.bind_expr_facts(tmp, arg, state);
                                    arg_vars.push(VarKey::Local(tmp));
                                    arg_len_vars.push(VarKey::Len(tmp));
                                }
                            }
                            for (ret_pred, _) in &meta.returns {
                                let inst = substitute_call_pred(
                                    ret_pred,
                                    &arg_vars,
                                    &arg_len_vars,
                                    &callee_consts,
                                )
                                .map_vars(&mut |k| match k {
                                    VarKey::ResultVal => RefIntExpr::Var(VarKey::Local(local_id)),
                                    VarKey::ResultLen => RefIntExpr::Var(VarKey::Len(local_id)),
                                    other => RefIntExpr::Var(other),
                                });
                                state.env.assume_pred(&inst);
                            }
                        }
                    }
                }
            } else if let Some(RefinementShape::Func { ret, .. }) =
                self.infer_expr_shape(callee, state)
            {
                self.apply_shape_to_local(local_id, &ret, state);
            }
        }
    }

    fn bind_pattern_local(
        &mut self,
        local: &Local,
        bound_expr: &TypedExpr,
        is_some_arm: bool,
        try_make_origin: Option<&TryMakeOrigin>,
        subject_shape: Option<&RefinementShape>,
        arm_state: &mut FlowState,
    ) {
        self.local_types.insert(local.id, local.ty.clone());
        if !local.mutable {
            self.local_immutable.insert(local.id);
        }
        let eff = self.effective_type(&local.ty).clone();
        arm_state.env.declare_var(VarKey::Local(local.id), &eff);
        self.bind_expr_facts(local.id, bound_expr, arm_state);
        if let TypedExprKind::UnionPayload { value, case_id } = &bound_expr.kind {
            if let Type::Union(uid, type_args) = refinement::peel_ref(&value.ty) {
                if let Some(decl_shape) = self.declared_union_case_shape(*uid, type_args, *case_id)
                {
                    self.apply_shape_to_local(local.id, &decl_shape, arm_state);
                }
                let container_shape = self
                    .infer_expr_shape(value, arm_state)
                    .or_else(|| subject_shape.cloned());
                if let Some(RefinementShape::Union {
                    union_id: suid,
                    args,
                }) = container_shape
                    && suid == *uid
                {
                    let inst_shape = self.union_case_instantiated_shape(*uid, *case_id, &args);
                    self.apply_shape_to_local(local.id, &inst_shape, arm_state);
                }
            }
            if is_some_arm && let Some(origin) = try_make_origin {
                let inst = origin.spec.pred.substitute_self(
                    RefIntExpr::Var(VarKey::Local(local.id)),
                    Some(VarKey::Len(local.id)),
                );
                arm_state.env.assume_pred(&inst);
                if let Some(arg_id) = origin.arg_local {
                    let arg_inst = origin.spec.pred.substitute_self(
                        RefIntExpr::Var(VarKey::Local(arg_id)),
                        Some(VarKey::Len(arg_id)),
                    );
                    arm_state.env.assume_pred(&arg_inst);
                }
            }
        }
        if let Some(nt_spec) = self.newtype_spec(&local.ty) {
            let inst = nt_spec.pred.substitute_self(
                RefIntExpr::Var(VarKey::Local(local.id)),
                Some(VarKey::Len(local.id)),
            );
            arm_state.env.assume_pred(&inst);
        }
        self.record_proven_local_facts(local.id, &local.ty, &arm_state.env);
    }

    fn union_case_instantiated_shape(
        &self,
        union_id: usize,
        case_id: usize,
        args: &[RefinementShape],
    ) -> RefinementShape {
        let Some(u) = self.unions.get(union_id) else {
            return RefinementShape::None;
        };
        let Some((_, Some(payload_ty))) = u.cases.get(case_id) else {
            return RefinementShape::None;
        };
        instantiate_shape_for_type(payload_ty, &u.parameters, args)
    }

    fn record_field_instantiated_shape(
        &self,
        record_id: usize,
        field_idx: usize,
        args: &[RefinementShape],
    ) -> RefinementShape {
        let Some(rec) = self.records.get(record_id) else {
            return RefinementShape::None;
        };
        let Some((_, field_ty)) = rec.fields.get(field_idx) else {
            return RefinementShape::None;
        };
        instantiate_shape_for_type(field_ty, &rec.parameters, args)
    }

    fn declared_record_field_shape(
        &self,
        rec_id: usize,
        type_args: &[Type],
        field_idx: usize,
    ) -> Option<RefinementShape> {
        let decl_shape = self
            .names
            .record_field_refinements
            .get(&(rec_id, field_idx))?;
        let Some(rec) = self.records.get(rec_id) else {
            return Some(decl_shape.clone());
        };
        let has_const = rec.parameters.iter().any(|p| p.starts_with('#'));
        if !has_const {
            return Some(decl_shape.clone());
        }
        let mut const_vals = self.type_const_param_values(&rec.parameters, type_args);
        for (i, tp) in rec.parameters.iter().enumerate() {
            if tp.starts_with('#') && !const_vals.contains_key(&i) {
                const_vals.insert(
                    i,
                    RefIntExpr::Var(VarKey::Local(TEMP_LOCAL_BASE + 900_000 + i)),
                );
            }
        }
        Some(substitute_shape_const_params(decl_shape, &const_vals))
    }

    fn declared_union_case_shape(
        &self,
        union_id: usize,
        type_args: &[Type],
        case_id: usize,
    ) -> Option<RefinementShape> {
        let decl_shape = self
            .names
            .union_case_refinements
            .get(&(union_id, case_id))?;
        let Some(u) = self.unions.get(union_id) else {
            return Some(decl_shape.clone());
        };
        let has_const = u.parameters.iter().any(|p| p.starts_with('#'));
        if !has_const {
            return Some(decl_shape.clone());
        }
        let mut const_vals = self.type_const_param_values(&u.parameters, type_args);
        for (i, tp) in u.parameters.iter().enumerate() {
            if tp.starts_with('#') && !const_vals.contains_key(&i) {
                const_vals.insert(
                    i,
                    RefIntExpr::Var(VarKey::Local(TEMP_LOCAL_BASE + 910_000 + i)),
                );
            }
        }
        Some(substitute_shape_const_params(decl_shape, &const_vals))
    }

    fn record_field_shape(
        &self,
        base: &TypedExpr,
        field_idx: usize,
        state: &FlowState,
    ) -> Option<RefinementShape> {
        let Type::Record(rec_id, type_args) = refinement::peel_ref(&base.ty) else {
            return None;
        };
        if let Some(decl_shape) = self.declared_record_field_shape(*rec_id, type_args, field_idx) {
            return Some(decl_shape);
        }
        if let Some(RefinementShape::Record {
            record_id: srid,
            args,
        }) = self.infer_expr_shape(base, state)
            && srid == *rec_id
        {
            let inst = self.record_field_instantiated_shape(*rec_id, field_idx, &args);
            if !inst.is_none() {
                return Some(inst);
            }
        }
        None
    }

    fn infer_expr_shape(&self, expr: &TypedExpr, state: &FlowState) -> Option<RefinementShape> {
        if let Some(id) = extract_place_local(expr)
            && let Some(shape) = state.local_shapes.get(&id)
        {
            return Some(shape.clone());
        }
        match &expr.kind {
            TypedExprKind::Field(base, field_idx) => {
                if let Some(fshape) = self.record_field_shape(base, *field_idx, state) {
                    return Some(fshape);
                }
                if matches!(refinement::peel_ref(&base.ty), Type::Tuple(_))
                    && let Some(RefinementShape::Tuple(items)) = self.infer_expr_shape(base, state)
                {
                    return items.get(*field_idx).cloned();
                }
                None
            }
            TypedExprKind::Index(arr, _) => self.infer_expr_elem_shape(arr, state),
            TypedExprKind::Call(callee, _) => {
                let callee_target = match &callee.kind {
                    TypedExprKind::Function(FunctionRef::User(id)) => Some((*id, &[][..])),
                    TypedExprKind::GenericFunction(id, ta) => Some((*id, ta.as_slice())),
                    _ => None,
                };
                if let Some((id, ta)) = callee_target {
                    let const_vals = self.callee_const_param_values(id, ta);
                    if let Some(spec) = self.names.alias_try_make_specs.get(&id)
                        && let Some(uid) = self.maybe_union_id
                    {
                        return Some(RefinementShape::Union {
                            union_id: uid,
                            args: vec![RefinementShape::Leaf(substitute_spec_const_params(
                                spec,
                                &const_vals,
                            ))],
                        });
                    }
                    if let Some(meta) = self.names.function_refinements.get(&id)
                        && !meta.return_shape.is_none()
                    {
                        return Some(substitute_shape_const_params(
                            &meta.return_shape,
                            &const_vals,
                        ));
                    }
                    return None;
                }
                if let Some(RefinementShape::Func { ret, .. }) =
                    self.infer_expr_shape(callee, state)
                    && !ret.is_none()
                {
                    return Some((*ret).clone());
                }
                None
            }
            TypedExprKind::Function(FunctionRef::User(id))
            | TypedExprKind::GenericFunction(id, _) => {
                let meta = self.names.function_refinements.get(id)?;
                if meta.has_dependent_contract || !meta.refines.is_empty() {
                    return None;
                }
                let type_args = match &expr.kind {
                    TypedExprKind::GenericFunction(_, ta) => ta.as_slice(),
                    _ => &[],
                };
                let const_vals = self.callee_const_param_values(*id, type_args);
                let any =
                    meta.param_shapes.iter().any(|s| !s.is_none()) || !meta.return_shape.is_none();
                any.then(|| RefinementShape::Func {
                    params: meta
                        .param_shapes
                        .iter()
                        .map(|s| substitute_shape_const_params(s, &const_vals))
                        .collect(),
                    ret: Box::new(substitute_shape_const_params(
                        &meta.return_shape,
                        &const_vals,
                    )),
                })
            }
            TypedExprKind::Tuple(items) => {
                let mut shapes = Vec::with_capacity(items.len());
                let mut any = false;
                for item in items {
                    let s = self
                        .infer_expr_shape(item, state)
                        .unwrap_or(RefinementShape::None);
                    any |= !s.is_none();
                    shapes.push(s);
                }
                any.then_some(RefinementShape::Tuple(shapes))
            }
            _ => None,
        }
    }

    fn infer_expr_shape_in_state(
        &self,
        expr: &TypedExpr,
        state: &FlowState,
    ) -> Option<RefinementShape> {
        if let Some(s) = self.infer_expr_shape(expr, state) {
            return Some(s);
        }
        // Synthesize a leaf interval shape for scalar integer expressions known in `state.env`
        // (e.g. `let t = (x, 0)` where `x > 0` in `state.env`).
        let eff = self.effective_type(&expr.ty);
        if let Some((bits, signed)) = refinement::type_int_shape(eff)
            && let Some((full_lo, full_hi)) = refinement::int_type_bounds(bits, signed)
        {
            let mut iv_opt = None;
            let mut nz = false;
            if let Some(lid) = extract_place_local(expr) {
                iv_opt = state.env.intervals.get(&VarKey::Local(lid)).copied();
                nz = state.env.proves_non_zero(VarKey::Local(lid));
            } else if let Some(int_e) = self.typed_expr_to_int_checked(expr, &state.env) {
                iv_opt = state.env.eval_interval(&int_e, Some((bits, signed)));
            }
            let mut preds = Vec::new();
            if let Some((lo, hi)) = iv_opt {
                if lo > full_lo {
                    preds.push(RefPred::IntCmp {
                        op: CmpOp::Ge,
                        lhs: RefIntExpr::Var(VarKey::SelfVal),
                        rhs: RefIntExpr::Const(lo),
                    });
                }
                if hi < full_hi {
                    preds.push(RefPred::IntCmp {
                        op: CmpOp::Le,
                        lhs: RefIntExpr::Var(VarKey::SelfVal),
                        rhs: RefIntExpr::Const(hi),
                    });
                }
            }
            if nz {
                preds.push(RefPred::IntCmp {
                    op: CmpOp::Ne,
                    lhs: RefIntExpr::Var(VarKey::SelfVal),
                    rhs: RefIntExpr::Const(0),
                });
            }
            if !preds.is_empty() {
                return Some(RefinementShape::Leaf(RefinedSpec {
                    binder: "v".to_owned(),
                    pred: RefPred::and_all(preds),
                    base_ty: eff.clone(),
                    span: expr.span,
                }));
            }
        }
        None
    }

    fn infer_expr_elem_shape(
        &self,
        expr: &TypedExpr,
        state: &FlowState,
    ) -> Option<RefinementShape> {
        if let Some(id) = extract_place_local(expr)
            && let Some(shape) = state.local_elem_shapes.get(&id)
        {
            return Some(shape.clone());
        }
        if let Some(nt_spec) = self.elem_newtype_spec(&expr.ty) {
            return Some(RefinementShape::Leaf(nt_spec));
        }
        if let Some(RefinementShape::Elem { elem, .. }) = self.infer_expr_shape(expr, state)
            && !elem.is_none()
        {
            return Some((*elem).clone());
        }
        None
    }

    fn match_try_make_origin(
        &self,
        subject: &TypedExpr,
        state: &FlowState,
    ) -> Option<TryMakeOrigin> {
        if let Some(id) = extract_place_local(subject) {
            return state.try_make_bindings.get(&id).cloned();
        }
        if let TypedExprKind::Call(callee, args) = &subject.kind {
            let (cid, ta) = match &callee.kind {
                TypedExprKind::Function(FunctionRef::User(id)) => (*id, &[][..]),
                TypedExprKind::GenericFunction(id, ta) => (*id, ta.as_slice()),
                _ => return None,
            };
            let const_vals = self.callee_const_param_values(cid, ta);
            if let Some(spec) = self.names.alias_try_make_specs.get(&cid) {
                return Some(TryMakeOrigin {
                    arg_local: args.first().and_then(extract_place_local),
                    spec: substitute_spec_const_params(spec, &const_vals),
                    is_newtype: false,
                });
            }
            if let Some(spec) = self.names.newtype_try_make_specs.get(&cid) {
                return Some(TryMakeOrigin {
                    arg_local: args.first().and_then(extract_place_local),
                    spec: substitute_spec_const_params(spec, &const_vals),
                    is_newtype: true,
                });
            }
        }
        None
    }

    fn is_some_pattern(&self, alt: &PatternAlternative) -> bool {
        let Some(some_tag) = self.maybe_some_tag else {
            return false;
        };
        alt.steps.iter().any(|step| match step {
            PatternStep::Test(TypedExpr {
                kind: TypedExprKind::Binary(BinaryOp::Equal, lhs, rhs),
                ..
            }) => {
                (matches!(lhs.kind, TypedExprKind::UnionTag(_))
                    && matches!(rhs.kind, TypedExprKind::Int(t) if t == some_tag as u128))
                    || (matches!(rhs.kind, TypedExprKind::UnionTag(_))
                        && matches!(lhs.kind, TypedExprKind::Int(t) if t == some_tag as u128))
            }
            _ => false,
        })
    }

    /// Converts a `TypedExpr` into a `RefIntExpr` ONLY when all integer/fixed-point arithmetic
    /// operations along the expression are proven not to wrap their bit-width bounds in `env`.
    fn typed_expr_to_int_checked(&self, expr: &TypedExpr, env: &FactEnv) -> Option<RefIntExpr> {
        let raw = refinement::typed_expr_to_int(expr, None)?;
        if self.int_expr_no_wrap(expr, env) {
            Some(raw)
        } else {
            None
        }
    }

    fn int_expr_no_wrap(&self, expr: &TypedExpr, env: &FactEnv) -> bool {
        match &expr.kind {
            TypedExprKind::Int(_)
            | TypedExprKind::GenericInteger(..)
            | TypedExprKind::Local(_)
            | TypedExprKind::Length(_)
            | TypedExprKind::StringLength(_) => true,
            TypedExprKind::Borrow(inner, false) | TypedExprKind::Dereference(inner) => {
                self.int_expr_no_wrap(inner, env)
            }
            TypedExprKind::Unary(UnaryOp::Plus, inner) => self.int_expr_no_wrap(inner, env),
            TypedExprKind::Unary(UnaryOp::Negate, inner) => {
                if !self.int_expr_no_wrap(inner, env) {
                    return false;
                }
                self.fits_int_type_bounds(expr, env)
            }
            TypedExprKind::Binary(op, lhs, rhs) => {
                if !self.int_expr_no_wrap(lhs, env) || !self.int_expr_no_wrap(rhs, env) {
                    return false;
                }
                match op {
                    BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply => {
                        self.fits_int_type_bounds(expr, env)
                    }
                    BinaryOp::Divide | BinaryOp::Remainder => {
                        // Division by constant c != -1 (or proven non-MIN) cannot wrap.
                        self.fits_int_type_bounds(expr, env)
                    }
                    BinaryOp::BitAnd | BinaryOp::ShiftRight | BinaryOp::ShiftRightUnsigned => true,
                    _ => false,
                }
            }
            TypedExprKind::Call(callee, args) => {
                if let TypedExprKind::Function(FunctionRef::User(id)) = &callee.kind {
                    let name = self.functions[*id].qualified_name();
                    if matches!(name.as_str(), "Int.min" | "Int.max") && args.len() == 2 {
                        return self.int_expr_no_wrap(&args[0], env)
                            && self.int_expr_no_wrap(&args[1], env);
                    }
                    if name == "Int.abs" && args.len() == 1 {
                        return self.int_expr_no_wrap(&args[0], env)
                            && self.fits_int_type_bounds(expr, env);
                    }
                }
                true
            }
            _ => true,
        }
    }

    fn fits_int_type_bounds(&self, expr: &TypedExpr, env: &FactEnv) -> bool {
        let Some((bits, signed)) = refinement::type_int_shape(self.effective_type(&expr.ty)) else {
            return true;
        };
        let Some((min_v, max_v)) = refinement::int_type_bounds(bits, signed) else {
            return false;
        };
        let Some(raw) = refinement::typed_expr_to_int(expr, None) else {
            return false;
        };
        let lo_ok = env.proves_pred(&RefPred::IntCmp {
            op: CmpOp::Ge,
            lhs: raw.clone(),
            rhs: RefIntExpr::Const(min_v),
        });
        let hi_ok = env.proves_pred(&RefPred::IntCmp {
            op: CmpOp::Le,
            lhs: raw,
            rhs: RefIntExpr::Const(max_v),
        });
        lo_ok && hi_ok
    }

    /// Extracts separate `(when_true, when_false)` implications for a boolean condition so that
    /// dropping an unrecognized conjunct in `a && helper x` is ONLY used on the true branch and
    /// NEVER negated onto the else branch (A60 soundness).
    fn typed_cond_to_preds(
        &self,
        expr: &TypedExpr,
        env: &FactEnv,
    ) -> (Option<RefPred>, Option<RefPred>) {
        match &expr.kind {
            TypedExprKind::Binary(op, lhs, rhs) if CmpOp::from_binary(*op).is_some() => {
                if let Some(cmp) = CmpOp::from_binary(*op) {
                    // Check comparisons on a refined record field (`w.len > 0`) against its field shape.
                    if let TypedExprKind::Field(base, field_idx) =
                        &refinement::unwrap_ref_place(lhs).kind
                        && let Type::Record(rec_id, type_args) = refinement::peel_ref(&base.ty)
                        && let Some(fshape) =
                            self.declared_record_field_shape(*rec_id, type_args, *field_idx)
                        && let Some(leaf) = fshape.leaf()
                        && let Some(rhs_int) = self.typed_expr_to_int_checked(rhs, env)
                    {
                        let mut fenv = env.clone();
                        let tmp = VarKey::SelfVal;
                        fenv.declare_var(tmp, &leaf.base_ty);
                        fenv.assume_pred(&leaf.pred);
                        let goal = RefPred::IntCmp {
                            op: cmp,
                            lhs: RefIntExpr::Var(tmp),
                            rhs: rhs_int,
                        };
                        if fenv.proves_pred(&goal) {
                            return (Some(RefPred::True), Some(RefPred::False));
                        }
                        if fenv.proves_pred(&goal.negate()) {
                            return (Some(RefPred::False), Some(RefPred::True));
                        }
                    }
                }
                if refinement::type_int_shape(self.effective_type(&lhs.ty)).is_some()
                    && (!self.int_expr_no_wrap(lhs, env) || !self.int_expr_no_wrap(rhs, env))
                {
                    return (None, None);
                }
                match refinement::typed_expr_to_pred(expr, None) {
                    Some(p) => {
                        let neg = p.negate();
                        (Some(p), Some(neg))
                    }
                    None => (None, None),
                }
            }
            TypedExprKind::Binary(BinaryOp::And, l, r) => {
                let (lt, lf) = self.typed_cond_to_preds(l, env);
                let (rt, rf) = self.typed_cond_to_preds(r, env);
                let when_true = match (lt, rt) {
                    (Some(a), Some(b)) => Some(RefPred::and_all(vec![a, b])),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                };
                // Negation of `A && B` is `!A || !B`: sound only when BOTH `!A` and `!B` are known!
                let when_false = match (lf, rf) {
                    (Some(a), Some(b)) => Some(RefPred::or_all(vec![a, b])),
                    _ => None,
                };
                (when_true, when_false)
            }
            TypedExprKind::Binary(BinaryOp::Or, l, r) => {
                let (lt, lf) = self.typed_cond_to_preds(l, env);
                let (rt, rf) = self.typed_cond_to_preds(r, env);
                // `A || B` is sound on the true branch only when BOTH `A` and `B` are known!
                let when_true = match (lt, rt) {
                    (Some(a), Some(b)) => Some(RefPred::or_all(vec![a, b])),
                    _ => None,
                };
                // Negation of `A || B` is `!A && !B`: dropping an unknown conjunct is sound!
                let when_false = match (lf, rf) {
                    (Some(a), Some(b)) => Some(RefPred::and_all(vec![a, b])),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                };
                (when_true, when_false)
            }
            TypedExprKind::Unary(UnaryOp::Not, inner) => {
                let (it, if_) = self.typed_cond_to_preds(inner, env);
                (if_, it)
            }
            _ => match refinement::typed_expr_to_pred(expr, None) {
                Some(p) => {
                    let neg = p.negate();
                    (Some(p), Some(neg))
                }
                None => (None, None),
            },
        }
    }

    fn shape_implies(&self, src: &RefinementShape, dst: &RefinementShape) -> bool {
        match (src, dst) {
            (RefinementShape::None, RefinementShape::None) => true,
            (RefinementShape::Leaf(_), RefinementShape::None) => true,
            (RefinementShape::Elem { elem, .. }, RefinementShape::None) => {
                self.shape_implies(elem, &RefinementShape::None)
            }
            (RefinementShape::Tuple(ss), RefinementShape::None) => ss
                .iter()
                .all(|s| self.shape_implies(s, &RefinementShape::None)),
            (RefinementShape::Record { args, .. }, RefinementShape::None)
            | (RefinementShape::Union { args, .. }, RefinementShape::None) => args
                .iter()
                .all(|s| self.shape_implies(s, &RefinementShape::None)),
            (
                RefinementShape::Func {
                    params: sp,
                    ret: sr,
                },
                RefinementShape::None,
            ) => {
                sp.iter()
                    .all(|s| self.shape_implies(&RefinementShape::None, s))
                    && self.shape_implies(sr, &RefinementShape::None)
            }
            (RefinementShape::None, RefinementShape::Leaf(_)) => false,
            (RefinementShape::None, RefinementShape::Elem { outer: None, elem }) => {
                self.shape_implies(&RefinementShape::None, elem)
            }
            (RefinementShape::None, RefinementShape::Elem { outer: Some(_), .. }) => false,
            (RefinementShape::None, RefinementShape::Tuple(ds)) => ds
                .iter()
                .all(|d| self.shape_implies(&RefinementShape::None, d)),
            (RefinementShape::None, RefinementShape::Record { args, .. })
            | (RefinementShape::None, RefinementShape::Union { args, .. }) => args
                .iter()
                .all(|d| self.shape_implies(&RefinementShape::None, d)),
            (
                RefinementShape::None,
                RefinementShape::Func {
                    params: dp,
                    ret: dr,
                },
            ) => {
                dp.iter()
                    .all(|d| self.shape_implies(d, &RefinementShape::None))
                    && self.shape_implies(&RefinementShape::None, dr)
            }
            (RefinementShape::Leaf(s), RefinementShape::Leaf(d)) => {
                let mut env = FactEnv::default();
                env.declare_var(VarKey::SelfVal, &s.base_ty);
                env.assume_pred(&s.pred);
                env.proves_pred(&d.pred)
            }
            (
                RefinementShape::Elem {
                    outer: so,
                    elem: se,
                },
                RefinementShape::Elem {
                    outer: do_,
                    elem: de,
                },
            ) => {
                let outer_ok = match (so, do_) {
                    (_, None) => true,
                    (None, Some(_)) => false,
                    (Some(s), Some(d)) => {
                        let mut env = FactEnv::default();
                        env.declare_var(VarKey::SelfVal, &s.base_ty);
                        env.assume_pred(&s.pred);
                        env.proves_pred(&d.pred)
                    }
                };
                outer_ok && self.shape_implies(se, de)
            }
            (RefinementShape::Tuple(ss), RefinementShape::Tuple(ds)) if ss.len() == ds.len() => {
                ss.iter().zip(ds).all(|(s, d)| self.shape_implies(s, d))
            }
            (
                RefinementShape::Record {
                    record_id: sr,
                    args: sargs,
                },
                RefinementShape::Record {
                    record_id: dr,
                    args: dargs,
                },
            ) if sr == dr && sargs.len() == dargs.len() => sargs
                .iter()
                .zip(dargs)
                .all(|(s, d)| self.shape_implies(s, d)),
            (
                RefinementShape::Union {
                    union_id: su,
                    args: sargs,
                },
                RefinementShape::Union {
                    union_id: du,
                    args: dargs,
                },
            ) if su == du && sargs.len() == dargs.len() => sargs
                .iter()
                .zip(dargs)
                .all(|(s, d)| self.shape_implies(s, d)),
            (
                RefinementShape::Func {
                    params: sp,
                    ret: sr,
                },
                RefinementShape::Func {
                    params: dp,
                    ret: dr,
                },
            ) if sp.len() == dp.len() => {
                sp.iter().zip(dp).all(|(s, d)| self.shape_implies(d, s))
                    && self.shape_implies(sr, dr)
            }
            _ => false,
        }
    }

    fn shapes_equivalent(&self, a: &RefinementShape, b: &RefinementShape) -> bool {
        self.shape_implies(a, b) && self.shape_implies(b, a)
    }
}

fn substitute_spec_const_params(
    spec: &RefinedSpec,
    const_vals: &BTreeMap<usize, RefIntExpr>,
) -> RefinedSpec {
    if const_vals.is_empty() {
        return spec.clone();
    }
    RefinedSpec {
        binder: spec.binder.clone(),
        pred: spec.pred.map_vars(&mut |k| match k {
            VarKey::ConstParam(idx) => const_vals.get(&idx).cloned().unwrap_or(RefIntExpr::Var(k)),
            other => RefIntExpr::Var(other),
        }),
        base_ty: spec.base_ty.clone(),
        span: spec.span,
    }
}

fn substitute_shape_const_params(
    shape: &RefinementShape,
    const_vals: &BTreeMap<usize, RefIntExpr>,
) -> RefinementShape {
    if const_vals.is_empty() {
        return shape.clone();
    }
    match shape {
        RefinementShape::None => RefinementShape::None,
        RefinementShape::Leaf(spec) => {
            RefinementShape::Leaf(substitute_spec_const_params(spec, const_vals))
        }
        RefinementShape::Elem { outer, elem } => RefinementShape::Elem {
            outer: outer
                .as_ref()
                .map(|s| substitute_spec_const_params(s, const_vals)),
            elem: Box::new(substitute_shape_const_params(elem, const_vals)),
        },
        RefinementShape::Tuple(items) => RefinementShape::Tuple(
            items
                .iter()
                .map(|s| substitute_shape_const_params(s, const_vals))
                .collect(),
        ),
        RefinementShape::Record { record_id, args } => RefinementShape::Record {
            record_id: *record_id,
            args: args
                .iter()
                .map(|s| substitute_shape_const_params(s, const_vals))
                .collect(),
        },
        RefinementShape::Union { union_id, args } => RefinementShape::Union {
            union_id: *union_id,
            args: args
                .iter()
                .map(|s| substitute_shape_const_params(s, const_vals))
                .collect(),
        },
        RefinementShape::Func { params, ret } => RefinementShape::Func {
            params: params
                .iter()
                .map(|s| substitute_shape_const_params(s, const_vals))
                .collect(),
            ret: Box::new(substitute_shape_const_params(ret, const_vals)),
        },
    }
}

fn instantiate_shape_for_type(
    ty: &Type,
    type_params: &[String],
    arg_shapes: &[RefinementShape],
) -> RefinementShape {
    match ty {
        Type::Variable(v) => type_params
            .iter()
            .position(|p| p == v)
            .and_then(|idx| arg_shapes.get(idx).cloned())
            .unwrap_or(RefinementShape::None),
        Type::Reference(inner, _) => instantiate_shape_for_type(inner, type_params, arg_shapes),
        Type::Array(e)
        | Type::ArrayView(e)
        | Type::Vec(e)
        | Type::List(e)
        | Type::FixedArray(e, _) => {
            let elem = instantiate_shape_for_type(e, type_params, arg_shapes);
            if elem.is_none() {
                RefinementShape::None
            } else {
                RefinementShape::Elem {
                    outer: None,
                    elem: Box::new(elem),
                }
            }
        }
        Type::Tuple(items) => {
            let mut shapes = Vec::with_capacity(items.len());
            let mut any = false;
            for item in items {
                let s = instantiate_shape_for_type(item, type_params, arg_shapes);
                any |= !s.is_none();
                shapes.push(s);
            }
            if any {
                RefinementShape::Tuple(shapes)
            } else {
                RefinementShape::None
            }
        }
        Type::Record(rid, rargs) => {
            let mut shapes = Vec::with_capacity(rargs.len());
            let mut any = false;
            for arg in rargs {
                let s = instantiate_shape_for_type(arg, type_params, arg_shapes);
                any |= !s.is_none();
                shapes.push(s);
            }
            if any {
                RefinementShape::Record {
                    record_id: *rid,
                    args: shapes,
                }
            } else {
                RefinementShape::None
            }
        }
        Type::Union(uid, uargs) => {
            let mut shapes = Vec::with_capacity(uargs.len());
            let mut any = false;
            for arg in uargs {
                let s = instantiate_shape_for_type(arg, type_params, arg_shapes);
                any |= !s.is_none();
                shapes.push(s);
            }
            if any {
                RefinementShape::Union {
                    union_id: *uid,
                    args: shapes,
                }
            } else {
                RefinementShape::None
            }
        }
        Type::Function(params, ret) => {
            let mut pshapes = Vec::with_capacity(params.types.len());
            let mut any = false;
            for p in &params.types {
                let s = instantiate_shape_for_type(p, type_params, arg_shapes);
                any |= !s.is_none();
                pshapes.push(s);
            }
            let rshape = instantiate_shape_for_type(ret, type_params, arg_shapes);
            any |= !rshape.is_none();
            if any {
                RefinementShape::Func {
                    params: pshapes,
                    ret: Box::new(rshape),
                }
            } else {
                RefinementShape::None
            }
        }
        _ => RefinementShape::None,
    }
}

fn extract_place_local(expr: &TypedExpr) -> Option<usize> {
    match refinement::unwrap_ref_place(expr).kind {
        TypedExprKind::Local(id) => Some(id),
        _ => None,
    }
}

fn extract_root_local(mut expr: &TypedExpr) -> Option<usize> {
    loop {
        match &expr.kind {
            TypedExprKind::Local(id) => return Some(*id),
            TypedExprKind::Field(inner, _)
            | TypedExprKind::Index(inner, _)
            | TypedExprKind::Borrow(inner, _)
            | TypedExprKind::BorrowOperand(inner)
            | TypedExprKind::Dereference(inner)
            | TypedExprKind::ReferenceOperand(inner) => expr = inner,
            _ => return None,
        }
    }
}

fn substitute_call_pred(
    pred: &RefPred,
    arg_vars: &[VarKey],
    arg_len_vars: &[VarKey],
    const_vals: &BTreeMap<usize, RefIntExpr>,
) -> RefPred {
    pred.map_vars(&mut |k| match k {
        VarKey::Param(i) => RefIntExpr::Var(arg_vars.get(i).copied().unwrap_or(k)),
        VarKey::ParamLen(i) => RefIntExpr::Var(arg_len_vars.get(i).copied().unwrap_or(k)),
        VarKey::ConstParam(idx) => const_vals.get(&idx).cloned().unwrap_or(RefIntExpr::Var(k)),
        other => RefIntExpr::Var(other),
    })
}

fn collect_mutated_locals(expr: &TypedExpr, out: &mut BTreeSet<usize>) {
    match &expr.kind {
        TypedExprKind::Assign(target, _) => {
            if let Some(id) = extract_root_local(target) {
                out.insert(id);
            }
        }
        TypedExprKind::Borrow(operand, true) => {
            if let Some(id) = extract_root_local(operand) {
                out.insert(id);
            }
        }
        _ => {}
    }
    let _ = expr.try_for_each_child(&mut |child| {
        collect_mutated_locals(child, out);
        Ok(())
    });
}
