//! `@newtype` nominal zero-cost types, companion API synthesis (`make`, `try_make`, `get`,
//! `get_ref`, and `Alias.try_make`), and structural `RefinementShape` extraction (A60).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::refinement::{
    self, FunctionRefinements, IntNiche, PredLookup, RefPred, RefinedSpec, RefinementShape,
};

/// Metadata stored on `CheckedRecord::newtype` for an `@newtype` declaration (A60).
#[derive(Clone, Debug)]
pub struct NewtypeInfo {
    /// Normalized refinement predicate constraining the wrapped value (`None` for unrefined `@newtype`).
    pub(crate) refinement: Option<RefinedSpec>,
    /// Excluded-integer niche for `Maybe<Name>` compression (Phase 4).
    pub(crate) niche: Option<IntNiche>,
    /// Whether `make` / `try_make` / `get` are valid inside `const def` evaluation.
    pub(crate) const_evaluable: bool,
}

#[derive(Clone, Debug)]
pub(super) struct NewtypeRegistration {
    pub record_id: usize,
    pub module: String,
    pub short: String,
    pub qualified: String,
    pub decl: TypeAliasDecl,
    pub span: Span,
}

/// Adds declared const parameters (`#N` / `#?B`) referenced inside refinement predicates of `ty`
/// to `used` so declarations like `type Below<const N: i64> = { v: i64 | v < N }` do not trigger
/// `UnusedTypeParameter`.
pub(super) fn collect_refined_const_params(
    ty: &TypeExpr,
    declared: &[Ident],
    used: &mut impl Extend<String>,
) {
    let const_names: Vec<(&str, &str)> = declared
        .iter()
        .filter_map(|p| {
            p.text
                .strip_prefix("#?")
                .or_else(|| p.text.strip_prefix('#'))
                .map(|cname| (cname, p.text.as_str()))
        })
        .collect();
    if const_names.is_empty() {
        return;
    }
    let mut found = BTreeSet::new();
    collect_refined_const_params_rec(ty, &const_names, &mut found);
    used.extend(found);
}

fn collect_refined_const_params_rec(
    ty: &TypeExpr,
    const_names: &[(&str, &str)],
    used: &mut BTreeSet<String>,
) {
    match &ty.kind {
        TypeExprKind::Refined(refined) => {
            collect_refined_const_params_rec(&refined.base, const_names, used);
            let binder = &refined.binder.text;
            refined.predicate.visit(&mut |sub| {
                if let ExprKind::Name(ident) = &sub.kind
                    && &ident.text != binder
                {
                    for &(cname, raw) in const_names {
                        if ident.text == cname {
                            used.insert(raw.to_owned());
                        }
                    }
                }
            });
        }
        TypeExprKind::Apply(_, args) => {
            for arg in args {
                collect_refined_const_params_rec(arg, const_names, used);
            }
        }
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::List(inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner)
        | TypeExprKind::FixedArray(inner, _) => {
            collect_refined_const_params_rec(inner, const_names, used);
        }
        TypeExprKind::Tuple(items) => {
            for item in items {
                collect_refined_const_params_rec(item, const_names, used);
            }
        }
        TypeExprKind::AnonymousUnion(items) => {
            for item in items {
                collect_refined_const_params_rec(item, const_names, used);
            }
        }
        TypeExprKind::Function(params, ret) => {
            for p in params {
                collect_refined_const_params_rec(p, const_names, used);
            }
            collect_refined_const_params_rec(ret, const_names, used);
        }
        TypeExprKind::Named(_)
        | TypeExprKind::Variable(_)
        | TypeExprKind::Length(_)
        | TypeExprKind::ConstExpr(_)
        | TypeExprKind::Dyn(_) => {}
    }
}

/// Peels nested `{ w: { v: T | P } | Q }` into `(innermost_base, [(binder, predicate, span), ...])`
/// ordered outermost first.
pub(super) fn peel_refined_type_expr(mut ty: &TypeExpr) -> (&TypeExpr, Vec<(&Ident, &Expr, Span)>) {
    let mut layers = Vec::new();
    while let TypeExprKind::Refined(refined) = &ty.kind {
        layers.push((&refined.binder, &refined.predicate, ty.span));
        ty = &refined.base;
    }
    (ty, layers)
}

/// Renames free occurrences of `from` to `to` in an AST expression (used when flattening nested
/// refinements `{ w: { v: T | P } | Q }` and synthesizing `try_make` bodies).
pub(super) fn rename_expr_ident(expr: &Expr, from: &str, to: &str) -> Expr {
    if from == to {
        return expr.clone();
    }
    let mut cloned = expr.clone();
    cloned.visit_mut(&mut |node| {
        if let ExprKind::Name(ident) = &mut node.kind
            && ident.text == from
        {
            ident.text = to.to_owned();
        }
        true
    });
    cloned
}

/// Returns `true` if `ty` directly writes a reference or region annotation (rejected inside `@newtype`).
fn type_expr_has_borrow_or_region(ty: &TypeExpr) -> bool {
    match &ty.kind {
        TypeExprKind::Reference(..) | TypeExprKind::Regions(..) | TypeExprKind::Quantified(..) => {
            true
        }
        TypeExprKind::Refined(refined) => type_expr_has_borrow_or_region(&refined.base),
        TypeExprKind::Apply(_, args) => args.iter().any(type_expr_has_borrow_or_region),
        TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::List(inner)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner) => type_expr_has_borrow_or_region(inner),
        TypeExprKind::FixedArray(elem, _) => type_expr_has_borrow_or_region(elem),
        TypeExprKind::Tuple(items) => items.iter().any(type_expr_has_borrow_or_region),
        TypeExprKind::AnonymousUnion(items) => items.iter().any(type_expr_has_borrow_or_region),
        TypeExprKind::Function(params, ret) => {
            params.iter().any(type_expr_has_borrow_or_region) || type_expr_has_borrow_or_region(ret)
        }
        TypeExprKind::Dyn(d) => d.borrowed,
        TypeExprKind::Named(_)
        | TypeExprKind::Variable(_)
        | TypeExprKind::Length(_)
        | TypeExprKind::ConstExpr(_) => false,
    }
}

/// Builds the constant lookup tables (integer & float constants visible in `module`) for predicate parsing.
pub(super) fn module_const_tables(
    module: &str,
    names: &Names,
) -> (BTreeMap<String, i128>, BTreeMap<String, f64>) {
    let mut ints = BTreeMap::new();
    let floats = BTreeMap::new();
    let prefix = format!("{module}.");
    for (qualified, info) in &names.constant_names {
        if let Some(const_type_expr::ConstScalarValue::I64(n)) = names.const_scalars.get(&info.id) {
            ints.insert(qualified.clone(), i128::from(*n));
            if let Some(short) = qualified.strip_prefix(&prefix) {
                ints.insert(short.to_owned(), i128::from(*n));
            }
        }
    }
    (ints, floats)
}

/// Extracts `(const_name_without_hash, parameter_index)` from declaration type parameter idents.
pub(super) fn const_params_from_idents(params: &[Ident]) -> Vec<(String, usize)> {
    params
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.text.strip_prefix('#').map(|n| (n.to_owned(), i)))
        .collect()
}

/// Extracts `(const_name_without_hash, parameter_index)` from resolved type parameter names.
pub(super) fn const_params_from_strings(params: &[String]) -> Vec<(String, usize)> {
    params
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.strip_prefix('#').map(|n| (n.to_owned(), i)))
        .collect()
}

/// Parses flattened refinement layers on a resolved base type into a `RefinedSpec` + combined AST
/// predicate expression bound to `binder_name`.
pub(super) fn parse_refinement_layers(
    layers: &[(&Ident, &Expr, Span)],
    base_ty: &Type,
    module: &str,
    names: &Names,
    const_params: &[(String, usize)],
) -> Result<(RefinedSpec, Expr), Diagnostic> {
    debug_assert!(!layers.is_empty());
    let (outer_binder, _, outer_span) = layers[0];
    let (const_ints, const_floats) = module_const_tables(module, names);
    let mut preds = Vec::with_capacity(layers.len());
    let mut combined_expr: Option<Expr> = None;
    // Process innermost-to-outermost so `&&` preserves left-to-right checking order.
    for &(binder, pred_expr, _span) in layers.iter().rev() {
        let lookup = PredLookup {
            self_binder: Some((&binder.text, base_ty)),
            params: &[],
            result_binder: None,
            const_ints: &const_ints,
            const_floats: &const_floats,
            const_params,
            locals: None,
        };
        let pred = refinement::parse_ast_pred(pred_expr, &lookup, 0)?;
        preds.push(pred);
        let renamed = rename_expr_ident(pred_expr, &binder.text, &outer_binder.text);
        combined_expr = Some(match combined_expr {
            None => renamed,
            Some(prev) => {
                let span = prev.span.through(renamed.span);
                let depth = prev.depth.max(renamed.depth) + 1;
                Expr {
                    kind: ExprKind::Binary(BinaryOp::And, Box::new(prev), Box::new(renamed)),
                    span,
                    depth,
                }
            }
        });
    }
    let spec = RefinedSpec {
        binder: outer_binder.text.clone(),
        pred: RefPred::and_all(preds),
        base_ty: base_ty.clone(),
        span: outer_span,
    };
    Ok((spec, combined_expr.unwrap()))
}

/// Fast O(nodes) syntactic check for whether a `TypeExpr` mentions `{ v: T | P }` directly
/// or through a transparent refined type alias.
pub(super) fn type_expr_contains_refinement(ty: &TypeExpr, module: &str, names: &Names) -> bool {
    match &ty.kind {
        TypeExprKind::Refined(_) => true,
        TypeExprKind::Named(name) => {
            if let Some((alias_mod, alias)) = resolve_alias_decl(name, module, names) {
                matches!(alias.target.kind, TypeExprKind::Refined(_))
                    || type_expr_contains_refinement(&alias.target, alias_mod, names)
            } else {
                false
            }
        }
        TypeExprKind::Apply(name, args) => {
            args.iter()
                .any(|arg| type_expr_contains_refinement(arg, module, names))
                || resolve_alias_decl(&name.text, module, names).is_some_and(
                    |(alias_mod, alias)| {
                        matches!(alias.target.kind, TypeExprKind::Refined(_))
                            || type_expr_contains_refinement(&alias.target, alias_mod, names)
                    },
                )
        }
        TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::List(inner)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Regions(inner, _)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::FixedArray(inner, _) => type_expr_contains_refinement(inner, module, names),
        TypeExprKind::Tuple(items) => items
            .iter()
            .any(|item| type_expr_contains_refinement(item, module, names)),
        TypeExprKind::AnonymousUnion(items) => items
            .iter()
            .any(|item| type_expr_contains_refinement(item, module, names)),
        TypeExprKind::Function(params, ret) => {
            params
                .iter()
                .any(|p| type_expr_contains_refinement(p, module, names))
                || type_expr_contains_refinement(ret, module, names)
        }
        TypeExprKind::Variable(_)
        | TypeExprKind::Length(_)
        | TypeExprKind::ConstExpr(_)
        | TypeExprKind::Dyn(_) => false,
    }
}

fn resolve_alias_decl<'a>(
    name: &str,
    module: &str,
    names: &'a Names,
) -> Option<(&'a str, &'a TypeAliasDecl)> {
    if names.type_aliases.is_empty() {
        return None;
    }
    if let Some((info, decl)) = names.type_aliases.get(name) {
        return Some((&info.module, decl));
    }
    let qualified = format!("{module}.{name}");
    if let Some((info, decl)) = names.type_aliases.get(&qualified) {
        return Some((&info.module, decl));
    }
    if let Some(targets) = names.type_alias_names.get(&qualified)
        && targets.len() == 1
        && let Some((info, decl)) = names.type_aliases.get(&targets[0])
    {
        return Some((&info.module, decl));
    }
    None
}

/// Collects `FunctionRefinements` (parameter/return `{ v: T | P }` shapes, `@refines` / `@returns`
/// static contracts, curried dependence flags, and `StaticEntryFacts`) for all non-synthesized
/// top-level functions and constants.
pub(super) fn collect_function_refinements(
    function_declarations: &[(String, FunctionDecl)],
    signatures: &[Scheme],
    records: &[CheckedRecord],
    names: &mut Names,
    diagnostics: &mut Diagnostics,
) {
    let any_newtypes = records.iter().any(|r| r.newtype.is_some());
    for (id, (module, function)) in function_declarations.iter().enumerate() {
        if signatures[id].is_poisoned() || names.function_refinements.contains_key(&id) {
            continue;
        }
        let has_static_contracts = function.contracts.iter().any(|c| c.kind.is_static());
        let has_refined_type = function
            .parameters
            .iter()
            .any(|p| type_expr_contains_refinement(&p.ty, module, names))
            || type_expr_contains_refinement(&function.result, module, names);
        let sig = &signatures[id].signature;
        let has_newtype_param = any_newtypes
            && sig.parameters.iter().any(|ty| match refinement::peel_ref(ty) {
                Type::Record(rid, _) => records.get(*rid).is_some_and(|r| r.newtype.is_some()),
                Type::Array(e) | Type::ArrayView(e) | Type::Vec(e) | Type::FixedArray(e, _) => {
                    matches!(refinement::peel_ref(e), Type::Record(rid, _) if records.get(*rid).is_some_and(|r| r.newtype.is_some()))
                }
                _ => false,
            });
        if !has_static_contracts && !has_refined_type && !has_newtype_param {
            continue;
        }

        let built = (|| -> Result<FunctionRefinements, Diagnostic> {
            let const_params = const_params_from_idents(&function.type_parameters);
            let mut param_shapes = Vec::with_capacity(function.parameters.len());
            for (idx, param) in function.parameters.iter().enumerate() {
                let pty = sig.parameters.get(idx).unwrap_or(&Type::Error);
                param_shapes.push(extract_refinement_shape(
                    &param.ty,
                    pty,
                    module,
                    names,
                    &const_params,
                )?);
            }
            let return_shape = extract_refinement_shape(
                &function.result,
                &sig.result,
                module,
                names,
                &const_params,
            )?;

            let (const_ints, const_floats) = module_const_tables(module, names);
            let param_pairs: Vec<(String, Type)> = function
                .parameters
                .iter()
                .zip(sig.parameters.iter())
                .map(|(p, ty)| (p.name.text.clone(), ty.clone()))
                .collect();

            let mut refines = Vec::new();
            let mut returns = Vec::new();
            let mut has_dependent_contract = false;

            for clause in &function.contracts {
                if !clause.kind.is_static() {
                    continue;
                }
                match clause.kind {
                    ContractKind::Refines => {
                        let lookup = PredLookup {
                            self_binder: None,
                            params: &param_pairs,
                            result_binder: None,
                            const_ints: &const_ints,
                            const_floats: &const_floats,
                            const_params: &const_params,
                            locals: None,
                        };
                        let pred = refinement::parse_ast_pred(&clause.condition, &lookup, 0)?;
                        let mut vars = BTreeSet::new();
                        pred.collect_vars(&mut vars);
                        let param_indices: BTreeSet<usize> =
                            vars.iter()
                                .filter_map(|k| match *k {
                                    refinement::VarKey::Param(i)
                                    | refinement::VarKey::ParamLen(i) => Some(i),
                                    _ => None,
                                })
                                .collect();
                        if param_indices.len() >= 2 {
                            has_dependent_contract = true;
                        }
                        refines.push((pred, clause.span));
                    }
                    ContractKind::Returns => {
                        let binder_name = clause
                            .binder
                            .as_ref()
                            .map(|b| b.text.as_str())
                            .filter(|s| *s != "_");
                        let lookup = PredLookup {
                            self_binder: None,
                            params: &param_pairs,
                            result_binder: binder_name.map(|b| (b, &sig.result)),
                            const_ints: &const_ints,
                            const_floats: &const_floats,
                            const_params: &const_params,
                            locals: None,
                        };
                        let pred = refinement::parse_ast_pred(&clause.condition, &lookup, 0)?;
                        let mut vars = BTreeSet::new();
                        pred.collect_vars(&mut vars);
                        if vars.iter().any(|k| {
                            matches!(
                                k,
                                refinement::VarKey::Param(_) | refinement::VarKey::ParamLen(_)
                            )
                        }) {
                            has_dependent_contract = true;
                        }
                        returns.push((pred, clause.span));
                    }
                    ContractKind::Requires | ContractKind::Ensures => {}
                }
            }

            let entry_facts = refinement::extract_static_entry_facts(
                &sig.parameters,
                &param_shapes,
                &refines,
                records,
            );

            Ok(FunctionRefinements {
                param_shapes,
                return_shape,
                refines,
                returns,
                has_dependent_contract,
                entry_facts,
            })
        })();

        match built {
            Ok(meta) => {
                if !meta.is_empty() || !meta.entry_facts.is_empty() {
                    names.function_refinements.insert(id, meta);
                }
            }
            Err(error) => diagnostics.push(error),
        }
    }
}

/// Extracts the structural `RefinementShape` from any `TypeExpr` (expanding transparent aliases).
pub(super) fn extract_refinement_shape(
    ty_expr: &TypeExpr,
    resolved_ty: &Type,
    module: &str,
    names: &Names,
    const_params: &[(String, usize)],
) -> Result<RefinementShape, Diagnostic> {
    let expanded = if names.type_aliases.is_empty() {
        ty_expr.clone()
    } else {
        expand_type_aliases(ty_expr, module, names)?
    };
    extract_expanded_shape(&expanded, resolved_ty, module, names, const_params)
}

fn extract_expanded_shape(
    ty_expr: &TypeExpr,
    resolved_ty: &Type,
    module: &str,
    names: &Names,
    const_params: &[(String, usize)],
) -> Result<RefinementShape, Diagnostic> {
    match &ty_expr.kind {
        TypeExprKind::Refined(_) => {
            let (inner_expr, layers) = peel_refined_type_expr(ty_expr);
            let base_ty = refinement::peel_ref(resolved_ty);
            let (spec, _) = parse_refinement_layers(&layers, base_ty, module, names, const_params)?;
            let inner_shape =
                extract_expanded_shape(inner_expr, resolved_ty, module, names, const_params)?;
            match inner_shape {
                RefinementShape::Elem { outer: None, elem } => Ok(RefinementShape::Elem {
                    outer: Some(spec),
                    elem,
                }),
                _ => Ok(RefinementShape::Leaf(spec)),
            }
        }
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner) => {
            extract_expanded_shape(inner, resolved_ty, module, names, const_params)
        }
        TypeExprKind::Reference(inner, _) => {
            let inner_ty = match resolved_ty {
                Type::Reference(t, _) => t.as_ref(),
                other => other,
            };
            extract_expanded_shape(inner, inner_ty, module, names, const_params)
        }
        TypeExprKind::Array(elem_expr)
        | TypeExprKind::ArrayView(elem_expr)
        | TypeExprKind::List(elem_expr)
        | TypeExprKind::FixedArray(elem_expr, _) => {
            let elem_ty = match resolved_ty {
                Type::Array(e) | Type::ArrayView(e) | Type::List(e) | Type::FixedArray(e, _) => {
                    e.as_ref()
                }
                other => other,
            };
            let elem_shape =
                extract_expanded_shape(elem_expr, elem_ty, module, names, const_params)?;
            if elem_shape.is_none() {
                Ok(RefinementShape::None)
            } else {
                Ok(RefinementShape::Elem {
                    outer: None,
                    elem: Box::new(elem_shape),
                })
            }
        }
        TypeExprKind::Apply(head, args) if head.text == "Vec" && args.len() == 1 => {
            let elem_ty = match resolved_ty {
                Type::Vec(e) => e.as_ref(),
                other => other,
            };
            let elem_shape =
                extract_expanded_shape(&args[0], elem_ty, module, names, const_params)?;
            if elem_shape.is_none() {
                Ok(RefinementShape::None)
            } else {
                Ok(RefinementShape::Elem {
                    outer: None,
                    elem: Box::new(elem_shape),
                })
            }
        }
        TypeExprKind::Apply(_, args) => {
            match resolved_ty {
                Type::Union(uid, type_args) => {
                    let mut shapes = Vec::with_capacity(args.len());
                    let mut any = false;
                    for (i, arg) in args.iter().enumerate() {
                        let arg_ty = type_args.get(i).unwrap_or(resolved_ty);
                        let s = extract_expanded_shape(arg, arg_ty, module, names, const_params)?;
                        any |= !s.is_none();
                        shapes.push(s);
                    }
                    if any {
                        return Ok(RefinementShape::Union {
                            union_id: *uid,
                            args: shapes,
                        });
                    }
                }
                Type::Record(rid, type_args) => {
                    let mut shapes = Vec::with_capacity(args.len());
                    let mut any = false;
                    for (i, arg) in args.iter().enumerate() {
                        let arg_ty = type_args.get(i).unwrap_or(resolved_ty);
                        let s = extract_expanded_shape(arg, arg_ty, module, names, const_params)?;
                        any |= !s.is_none();
                        shapes.push(s);
                    }
                    if any {
                        return Ok(RefinementShape::Record {
                            record_id: *rid,
                            args: shapes,
                        });
                    }
                }
                _ => {}
            }
            Ok(RefinementShape::None)
        }
        TypeExprKind::Tuple(items) => {
            let elem_tys: &[Type] = match resolved_ty {
                Type::Tuple(ts) => ts,
                _ => &[],
            };
            let mut shapes = Vec::with_capacity(items.len());
            let mut any = false;
            for (i, item) in items.iter().enumerate() {
                let item_ty = elem_tys.get(i).unwrap_or(resolved_ty);
                let s = extract_expanded_shape(item, item_ty, module, names, const_params)?;
                any |= !s.is_none();
                shapes.push(s);
            }
            Ok(if any {
                RefinementShape::Tuple(shapes)
            } else {
                RefinementShape::None
            })
        }
        TypeExprKind::Function(params, ret) => {
            let (param_tys, ret_ty) = match resolved_ty {
                Type::Function(ps, r) => (ps.types.as_slice(), r.as_ref()),
                _ => (&[][..], resolved_ty),
            };
            let mut pshapes = Vec::with_capacity(params.len());
            let mut any = false;
            for (i, p) in params.iter().enumerate() {
                let pty = param_tys.get(i).unwrap_or(resolved_ty);
                let s = extract_expanded_shape(p, pty, module, names, const_params)?;
                any |= !s.is_none();
                pshapes.push(s);
            }
            let rshape = extract_expanded_shape(ret, ret_ty, module, names, const_params)?;
            any |= !rshape.is_none();
            Ok(if any {
                RefinementShape::Func {
                    params: pshapes,
                    ret: Box::new(rshape),
                }
            } else {
                RefinementShape::None
            })
        }
        _ => Ok(RefinementShape::None),
    }
}

/// Checks whether a `TypeExpr` (after expanding transparent aliases) contains a structural
/// refinement type `{ v: T | P }` or a refined `@newtype` (rejected at FFI ingress boundaries).
pub(super) fn contains_refined_for_ffi(
    ty_expr: &TypeExpr,
    resolved_ty: &Type,
    module: &str,
    names: &Names,
    records: &[CheckedRecord],
) -> bool {
    let expanded = if names.type_aliases.is_empty() {
        ty_expr.clone()
    } else {
        expand_type_aliases(ty_expr, module, names).unwrap_or_else(|_| ty_expr.clone())
    };
    if expr_has_refinement(&expanded) {
        return true;
    }
    type_has_refined_newtype(resolved_ty, records)
}

fn expr_has_refinement(ty: &TypeExpr) -> bool {
    match &ty.kind {
        TypeExprKind::Refined(_) => true,
        TypeExprKind::Apply(_, args) => args.iter().any(expr_has_refinement),
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::List(inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner) => expr_has_refinement(inner),
        TypeExprKind::FixedArray(elem, _) => expr_has_refinement(elem),
        TypeExprKind::Tuple(items) => items.iter().any(expr_has_refinement),
        TypeExprKind::AnonymousUnion(items) => items.iter().any(expr_has_refinement),
        TypeExprKind::Function(params, ret) => {
            params.iter().any(expr_has_refinement) || expr_has_refinement(ret)
        }
        TypeExprKind::Named(_)
        | TypeExprKind::Variable(_)
        | TypeExprKind::Length(_)
        | TypeExprKind::ConstExpr(_)
        | TypeExprKind::Dyn(_) => false,
    }
}

fn type_has_refined_newtype(ty: &Type, records: &[CheckedRecord]) -> bool {
    match ty {
        Type::Record(id, args) => {
            if records
                .get(*id)
                .and_then(|r| r.newtype.as_ref())
                .is_some_and(|nt| nt.refinement.is_some())
            {
                return true;
            }
            args.iter().any(|a| type_has_refined_newtype(a, records))
        }
        Type::Union(_, args) => args.iter().any(|a| type_has_refined_newtype(a, records)),
        Type::Array(e)
        | Type::ArrayView(e)
        | Type::FixedArray(e, _)
        | Type::List(e)
        | Type::Vec(e)
        | Type::Reference(e, _)
        | Type::Once(e)
        | Type::Shared(e, _)
        | Type::FnPtr(e) => type_has_refined_newtype(e, records),
        Type::Tuple(items) => items.iter().any(|t| type_has_refined_newtype(t, records)),
        Type::Function(params, ret) => {
            params
                .types
                .iter()
                .any(|t| type_has_refined_newtype(t, records))
                || type_has_refined_newtype(ret, records)
        }
        _ => false,
    }
}

/// Step 1: Register every `@newtype type Name<...> = ...` as a nominal record in `names.records`.
pub(super) fn register_newtype_names(
    modules: &[ModuleInput<'_>],
    names: &mut Names,
    diagnostics: &mut Diagnostics,
) -> Vec<NewtypeRegistration> {
    let mut registrations = Vec::new();
    for module in modules {
        for alias in &module.program.type_aliases {
            if diagnostics.is_full() {
                break;
            }
            let Some(_nt_span) = alias.newtype else {
                continue;
            };
            let qualified = format!("{}.{}", module.name, alias.name.text);
            if reserved_type_name(&alias.name.text)
                || names.records.contains_key(&qualified)
                || names.unions.contains_key(&qualified)
                || names.handles.contains_key(&qualified)
                || names.cases.contains_key(&qualified)
                || names.classes.contains(&qualified)
                || names.type_aliases.contains_key(&qualified)
            {
                diagnostics.push(names.duplicate_decl(&qualified, &alias.name));
                continue;
            }
            names.decl_spans.insert(qualified.clone(), alias.name.span);
            if !starts_uppercase(&alias.name.text) {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::TypeNameCase,
                    "a '@newtype' name must start with an uppercase ASCII letter",
                    alias.name.span,
                ));
                continue;
            }
            if type_expr_has_borrow_or_region(&alias.target) {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::InvalidNewtypeDeclaration,
                    format!(
                        "'@newtype' '{}' cannot wrap a borrowed reference or region-annotated type",
                        alias.name.text
                    ),
                    alias.target.span,
                ));
                continue;
            }
            let record_id = names.record_names.len();
            let info = NameInfo {
                id: record_id,
                name: qualified.clone(),
                module: module.name.to_owned(),
                visibility: alias.visibility,
            };
            names.records.insert(qualified.clone(), info);
            names.record_names.push(qualified.clone());
            names
                .record_aliases
                .entry(alias.name.text.clone())
                .or_default()
                .push(qualified.clone());
            names.record_arities.push(alias.parameters.len());
            names.record_lengths.push(
                alias
                    .parameters
                    .iter()
                    .map(|parameter| parameter.text.starts_with('#'))
                    .collect(),
            );
            names.newtype_containers.insert(qualified.clone());
            registrations.push(NewtypeRegistration {
                record_id,
                module: module.name.to_owned(),
                short: alias.name.text.clone(),
                qualified,
                decl: alias.clone(),
                span: alias.name.span,
            });
        }
    }
    registrations
}

/// Step 2: Synthesize one-field `CheckedRecord` entries for each registered `@newtype`.
/// Populates all record slots before traversing stored types so forward-referenced and
/// mutually/self-referential `@newtype` declarations never index out of bounds or panic.
pub(super) fn synthesize_newtype_records(
    registrations: &[NewtypeRegistration],
    names: &Names,
    records: &mut Vec<CheckedRecord>,
    unions: &[CheckedUnion],
    diagnostics: &mut Diagnostics,
) {
    let mut valid_indices: Vec<(usize, Type)> = Vec::new();
    // Pass 1: resolve every `@newtype` target and push all record slots before inspecting
    // transitive record contents.
    for (idx, reg) in registrations.iter().enumerate() {
        let alias = &reg.decl;
        let built = (|| -> Result<CheckedRecord, Diagnostic> {
            let parameters = declared_parameters("newtype", &alias.name.text, &alias.parameters)?;
            let expanded = if names.type_aliases.is_empty() {
                alias.target.clone()
            } else {
                expand_type_aliases(&alias.target, &reg.module, names)?
            };
            if type_expr_has_borrow_or_region(&expanded) {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidNewtypeDeclaration,
                    format!(
                        "'@newtype' '{}' cannot wrap a type that stores a borrowed reference or region annotation",
                        alias.name.text
                    ),
                    alias.target.span,
                ));
            }
            let (base_expr, layers) = peel_refined_type_expr(&expanded);
            if expr_has_refinement(base_expr) {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidNewtypeDeclaration,
                    format!(
                        "'@newtype' '{}' cannot contain nested structural refinements inside its underlying type; place the predicate at the top level '{{ v: T | P }}' or wrap a refined '@newtype' element instead",
                        alias.name.text
                    ),
                    base_expr.span,
                ));
            }
            let base_ty = resolve_type(base_expr, &reg.module, names)?;
            polymorph::bounded_type(&base_ty, base_expr.span)?;
            let mut used = polymorph::variables(&base_ty);
            collect_refined_const_params(&expanded, &alias.parameters, &mut used);
            if let Some(variable) = used.iter().find(|variable| !parameters.contains(variable)) {
                if let Some(length) = variable.strip_prefix('#') {
                    return Err(undeclared_length(
                        "newtype",
                        &alias.name.text,
                        length,
                        alias.target.span,
                    ));
                }
                return Err(Diagnostic::of(
                    DiagnosticKind::UndeclaredTypeVariable,
                    format!(
                        "type variable '{variable} is not declared by '@newtype' '{}'; add it to the parameters",
                        alias.name.text
                    ),
                    alias.target.span,
                ));
            }
            if let Some(parameter) = alias
                .parameters
                .iter()
                .find(|parameter| !used.contains(&parameter.text))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::UnusedTypeParameter,
                    format!(
                        "{} is not used by the '@newtype' target; remove it or use it in the target",
                        parameter_name(&parameter.text)
                    ),
                    parameter.span,
                ));
            }
            if alias.visibility == Visibility::Public {
                validate_public_type(
                    &alias.target,
                    &reg.module,
                    ("newtype", &names.type_spelling(&reg.qualified)),
                    names,
                )?;
            }
            let const_params = const_params_from_idents(&alias.parameters);
            let (refinement, niche) = if layers.is_empty() {
                (None, None)
            } else {
                let (spec, _) =
                    parse_refinement_layers(&layers, &base_ty, &reg.module, names, &const_params)?;
                let niche = if let Some((bits, signed)) = refinement::type_int_shape(&base_ty) {
                    refinement::compute_int_niche(bits, signed, &spec.pred)
                } else {
                    None
                };
                (Some(spec), niche)
            };
            Ok(CheckedRecord {
                name: reg.qualified.clone(),
                visibility: alias.visibility,
                origin: ModuleOrigin::User,
                parameters,
                fields: vec![("value".to_owned(), base_ty)],
                span: reg.span,
                user_drop: false,
                c_layout: None,
                packed: None,
                has_soa: false,
                soa_for: None,
                newtype: Some(NewtypeInfo {
                    refinement,
                    niche,
                    const_evaluable: false,
                }),
                com_methods_for: None,
                region_count: 0,
                field_regions: Vec::new(),
                exclusive_regions: 0,
                region_targets: Vec::new(),
                field_targets: Vec::new(),
                size: None,
                recursive: Default::default(),
                facts: Default::default(),
            })
        })();
        match built {
            Ok(rec) => {
                let base_ty = rec.fields[0].1.clone();
                debug_assert_eq!(records.len(), reg.record_id);
                records.push(rec);
                valid_indices.push((idx, base_ty));
            }
            Err(error) => {
                if !diagnostics.is_full() {
                    diagnostics.push(error);
                }
                // Keep record vector aligned with `reg.record_id` on error recovery.
                if records.len() == reg.record_id {
                    records.push(CheckedRecord {
                        name: reg.qualified.clone(),
                        visibility: alias.visibility,
                        origin: ModuleOrigin::User,
                        parameters: Vec::new(),
                        fields: vec![("value".to_owned(), Type::Error)],
                        span: reg.span,
                        user_drop: false,
                        c_layout: None,
                        packed: None,
                        has_soa: false,
                        soa_for: None,
                        newtype: Some(NewtypeInfo {
                            refinement: None,
                            niche: None,
                            const_evaluable: false,
                        }),
                        com_methods_for: None,
                        region_count: 0,
                        field_regions: Vec::new(),
                        exclusive_regions: 0,
                        region_targets: Vec::new(),
                        field_targets: Vec::new(),
                        size: None,
                        recursive: Default::default(),
                        facts: Default::default(),
                    });
                }
            }
        }
    }

    // Pass 2: validate transitive borrowed references and const-evaluability once all record
    // slots are populated (skipping cyclic layouts so `Layouts::size` reports them cleanly).
    let mut const_flags: Vec<(usize, bool)> = Vec::new();
    {
        let temp_types = TypeContext { records, unions };
        for (idx, base_ty) in &valid_indices {
            if diagnostics.is_full() {
                break;
            }
            let reg = &registrations[*idx];
            let alias = &reg.decl;
            let mut visiting = BTreeSet::new();
            let mut visiting_unions = BTreeSet::new();
            visiting.insert(reg.record_id);
            if newtype_reaches_cycle(
                base_ty,
                records,
                unions,
                &mut visiting,
                &mut visiting_unions,
            ) {
                // Leave cyclic `@newtype` for `Layouts::size` to report the standard recursive
                // layout diagnostic without recursing in `contains_stored_reference`.
                continue;
            }
            if base_ty.contains_stored_reference(&temp_types) {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::InvalidNewtypeDeclaration,
                    format!(
                        "'@newtype' '{}' cannot wrap a type that stores a borrowed reference",
                        alias.name.text
                    ),
                    alias.target.span,
                ));
                continue;
            }
            let ce = alias.parameters.is_empty() && constants::value_type(base_ty, &temp_types);
            const_flags.push((reg.record_id, ce));
        }
    }
    for (rec_id, ce) in const_flags {
        if let Some(nt) = records[rec_id].newtype.as_mut() {
            nt.const_evaluable = ce;
        }
    }
}

fn newtype_reaches_cycle(
    ty: &Type,
    records: &[CheckedRecord],
    unions: &[CheckedUnion],
    visiting: &mut BTreeSet<usize>,
    visiting_unions: &mut BTreeSet<usize>,
) -> bool {
    match ty {
        Type::Record(rid, args) => {
            if !visiting.insert(*rid) {
                return true;
            }
            let mut cyclic = false;
            if let Some(rec) = records.get(*rid) {
                for (_, fty) in &rec.fields {
                    if newtype_reaches_cycle(fty, records, unions, visiting, visiting_unions) {
                        cyclic = true;
                        break;
                    }
                }
            }
            visiting.remove(rid);
            cyclic
                || args
                    .iter()
                    .any(|a| newtype_reaches_cycle(a, records, unions, visiting, visiting_unions))
        }
        Type::Union(uid, args) => {
            if !visiting_unions.insert(*uid) {
                return true;
            }
            let mut cyclic = false;
            if let Some(u) = unions.get(*uid) {
                for (_, payload) in &u.cases {
                    if let Some(pty) = payload
                        && newtype_reaches_cycle(pty, records, unions, visiting, visiting_unions)
                    {
                        cyclic = true;
                        break;
                    }
                }
            }
            visiting_unions.remove(uid);
            cyclic
                || args
                    .iter()
                    .any(|a| newtype_reaches_cycle(a, records, unions, visiting, visiting_unions))
        }
        Type::Tuple(items) => items
            .iter()
            .any(|t| newtype_reaches_cycle(t, records, unions, visiting, visiting_unions)),
        Type::FixedArray(elem, _) => {
            newtype_reaches_cycle(elem, records, unions, visiting, visiting_unions)
        }
        _ => false,
    }
}

/// Step 3: Synthesize companion functions:
/// - For `@newtype`: `Name.make`, `Name.try_make`, `Name.get`, `Name.get_ref`.
/// - For refined transparent aliases `type Alias = { v: T | P }`: `Alias.try_make`.
#[allow(clippy::too_many_arguments)]
pub(super) fn declare_newtype_methods(
    registrations: &[NewtypeRegistration],
    names: &mut Names,
    types: TypeContext<'_>,
    function_declarations: &mut Vec<(String, FunctionDecl)>,
    inline_by_decl: &mut BTreeMap<usize, InlineHint>,
    asserts_by_decl: &mut BTreeMap<usize, Asserts>,
    diagnostics: &mut Diagnostics,
) {
    let maybe_id = names.unions.get("Maybe.Maybe").map(|info| info.id);
    let mut pure_asserts = Asserts::default();
    pure_asserts.insert(EffectKind::NoAlloc);
    pure_asserts.insert(EffectKind::NoCopy);
    pure_asserts.insert(EffectKind::NoTrap);
    pure_asserts.insert(EffectKind::Terminates);

    for reg in registrations {
        if diagnostics.is_full() {
            break;
        }
        let Some(rec) = types.records.get(reg.record_id) else {
            continue;
        };
        let Some(nt_info) = rec.newtype.as_ref() else {
            continue;
        };
        let base_ty = rec.fields[0].1.clone();
        if base_ty == Type::Error {
            continue;
        }
        let built = (|| -> Result<(), Diagnostic> {
            let builder = NtAst {
                span: reg.span,
                nodes: Cell::new(0),
            };
            let type_args: Box<[Type]> =
                rec.parameters.iter().cloned().map(Type::Variable).collect();
            let nt_ty = Type::Record(reg.record_id, type_args);
            let nt_key = key_path(&reg.qualified);
            let expanded = if names.type_aliases.is_empty() {
                reg.decl.target.clone()
            } else {
                expand_type_aliases(&reg.decl.target, &reg.module, names)?
            };
            let (_, layers) = peel_refined_type_expr(&expanded);
            let const_params = const_params_from_idents(&reg.decl.parameters);
            let pred_ast = if layers.is_empty() {
                None
            } else {
                let (spec, combined) =
                    parse_refinement_layers(&layers, &base_ty, &reg.module, names, &const_params)?;
                Some((spec, combined))
            };
            let leaf_shape = nt_info
                .refinement
                .clone()
                .map_or(RefinementShape::None, RefinementShape::Leaf);
            let const_ok = nt_info.const_evaluable;

            let mut push_fn = |fn_name: String,
                               regions: Vec<Ident>,
                               params: Vec<Parameter>,
                               result: TypeExpr,
                               body: Expr,
                               is_const: bool,
                               pure_fx: bool|
             -> usize {
                let id = function_declarations.len();
                names.newtype_generated_fns.insert(id);
                inline_by_decl.insert(id, InlineHint::Always);
                if pure_fx {
                    asserts_by_decl.insert(id, pure_asserts);
                }
                function_declarations.push((
                    reg.module.clone(),
                    FunctionDecl {
                        doc: None,
                        name: builder.ident(fn_name),
                        type_parameters: reg.decl.parameters.clone(),
                        regions,
                        recursion: None,
                        visibility: reg.decl.visibility,
                        exported: false,
                        constant: is_const,
                        pure: true,
                        parameters: params,
                        result,
                        constraints: Vec::new(),
                        body,
                        contracts: Vec::new(),
                    },
                ));
                id
            };

            let base_type_expr = polymorph::type_expression(&base_ty, &types, reg.span);
            let nt_type_expr = polymorph::type_expression(&nt_ty, &types, reg.span);
            let own_base_param = Parameter {
                name: builder.ident("$v"),
                mutable: false,
                ty: TypeExpr {
                    kind: TypeExprKind::Own(Box::new(base_type_expr.clone())),
                    span: reg.span,
                },
                json: None,
                bits: None,
            };
            let own_nt_param = Parameter {
                name: builder.ident("$x"),
                mutable: false,
                ty: TypeExpr {
                    kind: TypeExprKind::Own(Box::new(nt_type_expr.clone())),
                    span: reg.span,
                },
                json: None,
                bits: None,
            };

            // 1. `Name.make :: own { v: T | P } -> Name`
            {
                let wrap_val = builder.record_lit(
                    &nt_key,
                    vec![builder.record_field("value", builder.name("$v")?)],
                )?;
                let id = push_fn(
                    format!("$newtype${}$make", reg.short),
                    Vec::new(),
                    vec![own_base_param.clone()],
                    nt_type_expr.clone(),
                    wrap_val,
                    const_ok,
                    true,
                );
                names
                    .newtype_calls
                    .insert((reg.qualified.clone(), "make".to_owned()), id);
                if !leaf_shape.is_none() {
                    let mut meta = FunctionRefinements {
                        param_shapes: vec![leaf_shape.clone()],
                        return_shape: RefinementShape::None,
                        refines: Vec::new(),
                        returns: Vec::new(),
                        has_dependent_contract: false,
                        entry_facts: Default::default(),
                    };
                    meta.entry_facts = refinement::extract_static_entry_facts(
                        std::slice::from_ref(&base_ty),
                        &meta.param_shapes,
                        &[],
                        types.records,
                    );
                    names.function_refinements.insert(id, meta);
                }
            }

            // 2. `Name.try_make :: own T -> Maybe<Name>`
            if let Some(maybe_id) = maybe_id {
                let maybe_nt_ty = Type::Union(maybe_id, Box::new([nt_ty.clone()]));
                let maybe_nt_expr = polymorph::type_expression(&maybe_nt_ty, &types, reg.span);
                let wrap_val = builder.record_lit(
                    &nt_key,
                    vec![builder.record_field("value", builder.name("$v")?)],
                )?;
                let some_expr = builder.union_case("Maybe.Maybe", "Some", Some(wrap_val))?;
                let body = if let Some((spec, combined)) = &pred_ast {
                    let cond = rename_expr_ident(combined, &spec.binder, "$v");
                    let none_expr = builder.union_case("Maybe.Maybe", "None", None)?;
                    builder.conditional(cond, some_expr, none_expr)?
                } else {
                    some_expr
                };
                let id = push_fn(
                    format!("$newtype${}$try_make", reg.short),
                    Vec::new(),
                    vec![own_base_param],
                    maybe_nt_expr,
                    body,
                    const_ok,
                    true,
                );
                names
                    .newtype_calls
                    .insert((reg.qualified.clone(), "try_make".to_owned()), id);
                if let Some((spec, _)) = &pred_ast {
                    names.newtype_try_make_specs.insert(id, spec.clone());
                }
            }

            // 3. `Name.get :: own Name -> { v: T | P }`
            {
                let get_body = builder.field("$x", "value")?;
                let id = push_fn(
                    format!("$newtype${}$get", reg.short),
                    Vec::new(),
                    vec![own_nt_param],
                    base_type_expr.clone(),
                    get_body,
                    const_ok,
                    true,
                );
                names
                    .newtype_calls
                    .insert((reg.qualified.clone(), "get".to_owned()), id);
                if !leaf_shape.is_none() {
                    names.function_refinements.insert(
                        id,
                        FunctionRefinements {
                            param_shapes: vec![RefinementShape::None],
                            return_shape: leaf_shape.clone(),
                            refines: Vec::new(),
                            returns: Vec::new(),
                            has_dependent_contract: false,
                            entry_facts: Default::default(),
                        },
                    );
                }
            }

            // 4. `Name.get_ref { r } :: ref { r } Name -> ref { r } { v: T | P }`
            {
                let r_ident = builder.ident("r");
                let ref_nt_expr = TypeExpr {
                    kind: TypeExprKind::Regions(
                        Box::new(TypeExpr {
                            kind: TypeExprKind::Reference(Box::new(nt_type_expr), false),
                            span: reg.span,
                        }),
                        Box::new([r_ident.clone()]),
                    ),
                    span: reg.span,
                };
                let ref_base_expr = TypeExpr {
                    kind: TypeExprKind::Regions(
                        Box::new(TypeExpr {
                            kind: TypeExprKind::Reference(Box::new(base_type_expr), false),
                            span: reg.span,
                        }),
                        Box::new([r_ident.clone()]),
                    ),
                    span: reg.span,
                };
                let ref_param = Parameter {
                    name: builder.ident("$x"),
                    mutable: false,
                    ty: ref_nt_expr,
                    json: None,
                    bits: None,
                };
                let deref_x = builder.make(ExprKind::Dereference(
                    Box::new(builder.name("$x")?),
                    Notation::Keyword,
                ))?;
                let field_val =
                    builder.make(ExprKind::Field(Box::new(deref_x), builder.ident("value")))?;
                let body = builder.make(ExprKind::Borrow(
                    Box::new(field_val),
                    false,
                    Notation::Keyword,
                ))?;
                let id = push_fn(
                    format!("$newtype${}$get_ref", reg.short),
                    vec![r_ident],
                    vec![ref_param],
                    ref_base_expr,
                    body,
                    false,
                    true,
                );
                names
                    .newtype_calls
                    .insert((reg.qualified.clone(), "get_ref".to_owned()), id);
                if !leaf_shape.is_none() {
                    names.function_refinements.insert(
                        id,
                        FunctionRefinements {
                            param_shapes: vec![RefinementShape::None],
                            return_shape: leaf_shape,
                            refines: Vec::new(),
                            returns: Vec::new(),
                            has_dependent_contract: false,
                            entry_facts: Default::default(),
                        },
                    );
                }
            }
            Ok(())
        })();
        if let Err(error) = built {
            diagnostics.push(error);
        }
    }

    // 5. Transparent refined type aliases: `type Alias = { v: T | P }` -> `Alias.try_make :: own T -> Maybe<T>`.
    if let Some(maybe_id) = maybe_id {
        let alias_entries: Vec<(NameInfo, TypeAliasDecl)> =
            names.type_aliases.values().cloned().collect();
        for (info, alias) in alias_entries {
            if diagnostics.is_full() {
                break;
            }
            if !matches!(alias.target.kind, TypeExprKind::Refined(_)) {
                continue;
            }
            let built = (|| -> Result<(), Diagnostic> {
                let expanded = expand_type_aliases(&alias.target, &info.module, names)?;
                let (base_expr, layers) = peel_refined_type_expr(&expanded);
                if layers.is_empty() {
                    return Ok(());
                }
                let base_ty = resolve_type(base_expr, &info.module, names)?;
                let const_params = const_params_from_idents(&alias.parameters);
                let (spec, combined) =
                    parse_refinement_layers(&layers, &base_ty, &info.module, names, &const_params)?;
                let builder = NtAst {
                    span: alias.name.span,
                    nodes: Cell::new(0),
                };
                let base_type_expr = polymorph::type_expression(&base_ty, &types, alias.name.span);
                let maybe_base_ty = Type::Union(maybe_id, Box::new([base_ty.clone()]));
                let maybe_base_expr =
                    polymorph::type_expression(&maybe_base_ty, &types, alias.name.span);
                let cond = rename_expr_ident(&combined, &spec.binder, "$v");
                let some_expr =
                    builder.union_case("Maybe.Maybe", "Some", Some(builder.name("$v")?))?;
                let none_expr = builder.union_case("Maybe.Maybe", "None", None)?;
                let body = builder.conditional(cond, some_expr, none_expr)?;
                let own_param = Parameter {
                    name: builder.ident("$v"),
                    mutable: false,
                    ty: TypeExpr {
                        kind: TypeExprKind::Own(Box::new(base_type_expr)),
                        span: alias.name.span,
                    },
                    json: None,
                    bits: None,
                };
                let const_ok =
                    alias.parameters.is_empty() && constants::value_type(&base_ty, &types);
                let id = function_declarations.len();
                names.newtype_generated_fns.insert(id);
                inline_by_decl.insert(id, InlineHint::Always);
                asserts_by_decl.insert(id, pure_asserts);
                function_declarations.push((
                    info.module.clone(),
                    FunctionDecl {
                        doc: None,
                        name: builder.ident(format!("$alias${}$try_make", alias.name.text)),
                        type_parameters: alias.parameters.clone(),
                        regions: Vec::new(),
                        recursion: None,
                        visibility: alias.visibility,
                        exported: false,
                        constant: const_ok,
                        pure: true,
                        parameters: vec![own_param],
                        result: maybe_base_expr,
                        constraints: Vec::new(),
                        body,
                        contracts: Vec::new(),
                    },
                ));
                names
                    .newtype_calls
                    .insert((info.name.clone(), "try_make".to_owned()), id);
                names.newtype_containers.insert(info.name.clone());
                names.alias_try_make_specs.insert(id, spec);
                Ok(())
            })();
            if let Err(error) = built {
                diagnostics.push(error);
            }
        }
    }
}

/// Validates `deriving (Default)` on a refined `@newtype`: the base type's default value (`0`,
/// `0.0`, `false`, empty array/string) must satisfy the refinement predicate `P` at compile time.
pub(super) fn validate_newtype_default(
    name: &str,
    info: &NewtypeInfo,
    base_ty: &Type,
    span: Span,
) -> Result<(), Diagnostic> {
    let Some(spec) = &info.refinement else {
        return Ok(());
    };
    let ok = match base_ty {
        Type::Integer(..) | Type::FixedPoint(..) | Type::Char | Type::Utf8Char => {
            spec.pred.eval_const_int(0) == Some(true)
        }
        Type::Binary(_) => spec.pred.eval_const_float(0.0) == Some(true),
        Type::Array(_) | Type::Vec(_) | Type::String | Type::Utf8String => {
            spec.pred.eval_const_len(0) == Some(true)
        }
        Type::Bool => {
            let mut env = crate::refinement::FactEnv::default();
            env.declare_var(crate::refinement::VarKey::SelfVal, &Type::Bool);
            env.bools.insert(crate::refinement::VarKey::SelfVal, false);
            env.proves_pred(&spec.pred)
        }
        _ => false,
    };
    if !ok {
        return Err(Diagnostic::of(
            DiagnosticKind::NewtypeDefaultViolatesRefinement,
            format!(
                "cannot derive 'Default' for '@newtype' '{name}': the default value of the underlying type does not satisfy its refinement predicate"
            ),
            span,
        ));
    }
    Ok(())
}

/// Post-specialization erasure pass (A60): replaces every `@newtype` record (not used as a
/// distinct `dyn` vtable key) with its underlying physical type `T` across types, locals,
/// expressions, statics, and non-newtype aggregates so LLVM and the fast backend emit zero-cost
/// scalar/contiguous representations identical to raw `T`.
pub(super) fn erase_newtypes(module: &mut CheckedModule) {
    if !module.records.iter().any(|r| r.newtype.is_some()) {
        return;
    }
    let mut dyn_protected: BTreeSet<usize> = BTreeSet::new();
    for (_, stored_ty) in module.vtables.keys() {
        if let Type::Record(id, _) = stored_ty {
            dyn_protected.insert(*id);
        }
    }
    let erased_ids: BTreeSet<usize> = module
        .records
        .iter()
        .enumerate()
        .filter_map(|(id, r)| (r.newtype.is_some() && !dyn_protected.contains(&id)).then_some(id))
        .collect();
    if erased_ids.is_empty() {
        return;
    }
    let mut identity_fns: BTreeSet<usize> = BTreeSet::new();
    for (id, func) in module.functions.iter().enumerate() {
        let base_name = func.name.split(".$mono.").next().unwrap_or(&func.name);
        if let Some(rest) = base_name.strip_prefix("$newtype$")
            && let Some((short_name, member)) = rest.rsplit_once('$')
            && matches!(member, "make" | "get" | "get_ref")
        {
            let qualified = format!("{}.{short_name}", func.module);
            let is_erased_owner = erased_ids
                .iter()
                .any(|&rid| module.records[rid].name == qualified);
            if is_erased_owner {
                identity_fns.insert(id);
            }
        }
    }

    let records_snap = module.records.clone();
    let unions_snap = module.unions.clone();
    let snap_ctx = TypeContext {
        records: &records_snap,
        unions: &unions_snap,
    };

    let mut eraser = Eraser {
        erased_ids: &erased_ids,
        identity_fns: &identity_fns,
        ctx: snap_ctx,
        base_record_count: module.records.len(),
        base_union_count: module.unions.len(),
        niche_unions: BTreeMap::new(),
        phys_records: BTreeMap::new(),
        phys_unions: BTreeMap::new(),
        extra_records: Vec::new(),
        extra_unions: Vec::new(),
    };
    for rec in &mut module.records {
        for (_, field_ty) in &mut rec.fields {
            *field_ty = eraser.ty(field_ty);
        }
    }
    for union in &mut module.unions {
        for (_, payload) in &mut union.cases {
            if let Some(ty) = payload {
                *ty = eraser.ty(ty);
            }
        }
    }
    for function in &mut module.functions {
        for param in &mut function.parameters {
            param.ty = eraser.ty(&param.ty);
        }
        function.signature = eraser.signature(&function.signature);
        eraser.expr(&mut function.body);
    }
    for static_data in module.statics.values_mut() {
        eraser.expr(&mut static_data.value);
    }
    let old_drops = std::mem::take(&mut module.user_drops);
    for (ty, fn_id) in old_drops {
        module.user_drops.insert(eraser.ty(&ty), fn_id);
    }
    let old_vtables = std::mem::take(&mut module.vtables);
    for ((dyn_ty, stored_ty), slots) in old_vtables {
        module
            .vtables
            .insert((dyn_ty, eraser.ty(&stored_ty)), slots);
    }
    // Erase payloads inside any cloned niche-bearing unions (generic parameter payloads stay
    // generic; specialized physical unions already hold concrete erased payloads) and append all
    // newly synthesized physical records and unions.
    let mut extra_unions = std::mem::take(&mut eraser.extra_unions);
    for union in &mut extra_unions {
        if union.payload_niche.is_some() {
            for (_, payload) in &mut union.cases {
                if let Some(ty) = payload {
                    *ty = eraser.ty(ty);
                }
            }
        }
    }
    module.records.extend(eraser.extra_records);
    module.unions.extend(extra_unions);
}

struct Eraser<'a> {
    erased_ids: &'a BTreeSet<usize>,
    identity_fns: &'a BTreeSet<usize>,
    ctx: TypeContext<'a>,
    base_record_count: usize,
    base_union_count: usize,
    /// `(original_union_id, IntNiche) -> cloned_union_id` for `Maybe<@newtype>` niche compression (Phase 4).
    niche_unions: BTreeMap<(usize, IntNiche), usize>,
    /// `(original_record_id, un-erased concrete args) -> specialized physical CheckedRecord ID`
    /// for generic records whose instantiated fields contain niche-compressed unions (e.g. `Box<Port>`).
    phys_records: BTreeMap<(usize, Vec<Type>), usize>,
    /// `(original_union_id, un-erased concrete args) -> specialized physical CheckedUnion ID`
    /// for generic unions whose instantiated payloads contain niche-compressed unions.
    phys_unions: BTreeMap<(usize, Vec<Type>), usize>,
    extra_records: Vec<CheckedRecord>,
    extra_unions: Vec<CheckedUnion>,
}

impl Eraser<'_> {
    fn is_erased(&self, ty: &Type) -> bool {
        matches!(ty, Type::Record(id, _) if self.erased_ids.contains(id))
    }

    fn mentions_niche_newtype(&self, ty: &Type) -> bool {
        match ty {
            Type::Record(id, args) => {
                if self.erased_ids.contains(id) {
                    if self
                        .ctx
                        .records
                        .get(*id)
                        .and_then(|r| r.newtype.as_ref())
                        .is_some_and(|nt| nt.niche.is_some())
                    {
                        return true;
                    }
                    let fields = self.ctx.record_fields(*id, args);
                    return fields
                        .first()
                        .is_some_and(|inner| self.mentions_niche_newtype(inner));
                }
                args.iter().any(|a| self.mentions_niche_newtype(a))
            }
            Type::Union(_, args) => args.iter().any(|a| self.mentions_niche_newtype(a)),
            Type::Array(e)
            | Type::ArrayView(e)
            | Type::FixedArray(e, _)
            | Type::List(e)
            | Type::Vec(e)
            | Type::Once(e)
            | Type::Reference(e, _)
            | Type::Shared(e, _)
            | Type::FnPtr(e) => self.mentions_niche_newtype(e),
            Type::Tuple(es) => es.iter().any(|e| self.mentions_niche_newtype(e)),
            Type::Function(ps, r) => {
                ps.types.iter().any(|t| self.mentions_niche_newtype(t))
                    || self.mentions_niche_newtype(r)
            }
            _ => false,
        }
    }

    fn can_clone_niche_union(&self, uid: usize, args: &[Type]) -> Option<IntNiche> {
        let orig = self.ctx.unions.get(uid)?;
        if orig.user_drop || orig.payload_niche.is_some() {
            return None;
        }
        let concrete_cases = self.ctx.union_payloads(uid, args);
        let mut payload_ty: Option<&Type> = None;
        let mut nullary_count = 0usize;
        for case_ty in &concrete_cases {
            match case_ty {
                None | Some(Type::Unit) => nullary_count += 1,
                Some(ty) => {
                    if payload_ty.is_some() {
                        return None;
                    }
                    payload_ty = Some(ty);
                }
            }
        }
        if nullary_count == 0 {
            return None;
        }
        let Type::Record(rec_id, _) = payload_ty? else {
            return None;
        };
        if !self.erased_ids.contains(rec_id) {
            return None;
        }
        let niche = self.ctx.records.get(*rec_id)?.newtype.as_ref()?.niche?;
        (niche.capacity() >= nullary_count).then_some(niche)
    }

    /// Cycle-safe check for whether `ty` (under its un-erased concrete type arguments) contains
    /// any niche-compressed union whose layout differs from substituting erased arguments into the
    /// original generic declaration.
    fn type_triggers_niche(
        &self,
        ty: &Type,
        visiting_records: &mut BTreeSet<(usize, Vec<Type>)>,
        visiting_unions: &mut BTreeSet<(usize, Vec<Type>)>,
    ) -> bool {
        match ty {
            Type::Record(id, args) if self.erased_ids.contains(id) => {
                let fields = self.ctx.record_fields(*id, args);
                fields.first().is_some_and(|inner| {
                    self.type_triggers_niche(inner, visiting_records, visiting_unions)
                })
            }
            Type::Record(id, args) => {
                if args.is_empty() || !args.iter().any(|a| self.mentions_niche_newtype(a)) {
                    return false;
                }
                let key = (*id, args.to_vec());
                if !visiting_records.insert(key.clone()) {
                    return false;
                }
                let fields = self.ctx.record_fields(*id, args);
                let found = fields
                    .iter()
                    .any(|f| self.type_triggers_niche(f, visiting_records, visiting_unions));
                visiting_records.remove(&key);
                found
            }
            Type::Union(uid, args) => {
                if self.can_clone_niche_union(*uid, args).is_some() {
                    return true;
                }
                if args.is_empty() || !args.iter().any(|a| self.mentions_niche_newtype(a)) {
                    return false;
                }
                let key = (*uid, args.to_vec());
                if !visiting_unions.insert(key.clone()) {
                    return false;
                }
                let payloads = self.ctx.union_payloads(*uid, args);
                let found = payloads
                    .iter()
                    .flatten()
                    .any(|p| self.type_triggers_niche(p, visiting_records, visiting_unions));
                visiting_unions.remove(&key);
                found
            }
            Type::Array(e)
            | Type::ArrayView(e)
            | Type::FixedArray(e, _)
            | Type::List(e)
            | Type::Vec(e)
            | Type::Once(e)
            | Type::Reference(e, _)
            | Type::Shared(e, _)
            | Type::FnPtr(e) => self.type_triggers_niche(e, visiting_records, visiting_unions),
            Type::Tuple(es) => es
                .iter()
                .any(|e| self.type_triggers_niche(e, visiting_records, visiting_unions)),
            Type::Function(ps, r) => {
                ps.types
                    .iter()
                    .any(|t| self.type_triggers_niche(t, visiting_records, visiting_unions))
                    || self.type_triggers_niche(r, visiting_records, visiting_unions)
            }
            _ => false,
        }
    }

    /// Detects if `Type::Union(uid, args)` wraps a single payload case whose concrete type is an
    /// erased `@newtype` carrying an `IntNiche` large enough for all nullary cases of the union,
    /// returning a dedicated cloned `CheckedUnion` ID carrying `payload_niche: Some(niche)`.
    fn maybe_clone_niche_union(&mut self, uid: usize, args: &[Type]) -> Option<usize> {
        let niche = self.can_clone_niche_union(uid, args)?;
        if let Some(&cloned_id) = self.niche_unions.get(&(uid, niche)) {
            return Some(cloned_id);
        }
        let orig = self.ctx.unions.get(uid)?;
        let cloned_id = self.base_union_count + self.extra_unions.len();
        let mut cloned = orig.clone();
        cloned.name = format!("{}$niche{}", orig.name, cloned_id);
        cloned.payload_niche = Some(niche);
        self.extra_unions.push(cloned);
        self.niche_unions.insert((uid, niche), cloned_id);
        Some(cloned_id)
    }

    /// Specializes a generic record whose instantiated fields contain niche-compressed unions
    /// into a concrete physical `CheckedRecord` so field layouts match erased values in LLVM IR.
    fn maybe_specialize_phys_record(&mut self, id: usize, args: &[Type]) -> Option<usize> {
        if args.is_empty() || !args.iter().any(|a| self.mentions_niche_newtype(a)) {
            return None;
        }
        let key = (id, args.to_vec());
        if let Some(&cloned_id) = self.phys_records.get(&key) {
            return Some(cloned_id);
        }
        let mut vr = BTreeSet::new();
        let mut vu = BTreeSet::new();
        if !self.type_triggers_niche(&Type::Record(id, args.into()), &mut vr, &mut vu) {
            return None;
        }
        let orig = self.ctx.records.get(id)?;
        let cloned_id = self.base_record_count + self.extra_records.len();
        let slot_idx = self.extra_records.len();
        let mut placeholder = orig.clone();
        placeholder.name = format!("{}$phys{}", orig.name, cloned_id);
        placeholder.parameters = Vec::new();
        placeholder.size = None;
        placeholder.recursive = Default::default();
        self.extra_records.push(placeholder);
        self.phys_records.insert(key, cloned_id);

        let concrete_fields = self.ctx.record_fields(id, args);
        let erased_fields: Vec<(String, Type)> = orig
            .fields
            .iter()
            .zip(concrete_fields.iter())
            .map(|((fname, _), fty)| (fname.clone(), self.ty(fty)))
            .collect();
        self.extra_records[slot_idx].fields = erased_fields;
        Some(cloned_id)
    }

    /// Specializes a generic union (not itself a direct niche clone) whose instantiated payloads
    /// contain niche-compressed unions into a concrete physical `CheckedUnion`.
    fn maybe_specialize_phys_union(&mut self, uid: usize, args: &[Type]) -> Option<usize> {
        if args.is_empty() || !args.iter().any(|a| self.mentions_niche_newtype(a)) {
            return None;
        }
        let key = (uid, args.to_vec());
        if let Some(&cloned_id) = self.phys_unions.get(&key) {
            return Some(cloned_id);
        }
        let mut vr = BTreeSet::new();
        let mut vu = BTreeSet::new();
        if !self.type_triggers_niche(&Type::Union(uid, args.into()), &mut vr, &mut vu) {
            return None;
        }
        let orig = self.ctx.unions.get(uid)?;
        let cloned_id = self.base_union_count + self.extra_unions.len();
        let slot_idx = self.extra_unions.len();
        let mut placeholder = orig.clone();
        placeholder.name = format!("{}$phys{}", orig.name, cloned_id);
        placeholder.parameters = Vec::new();
        placeholder.size = None;
        placeholder.recursive = Default::default();
        self.extra_unions.push(placeholder);
        self.phys_unions.insert(key, cloned_id);

        let concrete_payloads = self.ctx.union_payloads(uid, args);
        let erased_cases: Vec<(String, Option<Type>)> = orig
            .cases
            .iter()
            .zip(concrete_payloads.iter())
            .map(|((cname, _), pty)| (cname.clone(), pty.as_ref().map(|t| self.ty(t))))
            .collect();
        self.extra_unions[slot_idx].cases = erased_cases;
        Some(cloned_id)
    }

    fn erase_union(&mut self, uid: usize, args: &[Type]) -> (usize, Box<[Type]>) {
        if let Some(cloned) = self.maybe_clone_niche_union(uid, args) {
            (cloned, args.iter().map(|a| self.ty(a)).collect())
        } else if let Some(cloned) = self.maybe_specialize_phys_union(uid, args) {
            (cloned, Box::default())
        } else {
            (uid, args.iter().map(|a| self.ty(a)).collect())
        }
    }

    fn ty(&mut self, ty: &Type) -> Type {
        match ty {
            Type::Record(id, args) if self.erased_ids.contains(id) => {
                let fields = self.ctx.record_fields(*id, args);
                if let Some(inner) = fields.first() {
                    self.ty(inner)
                } else {
                    ty.clone()
                }
            }
            Type::Record(id, args) => {
                if let Some(cloned) = self.maybe_specialize_phys_record(*id, args) {
                    Type::Record(cloned, Box::default())
                } else {
                    Type::Record(*id, args.iter().map(|a| self.ty(a)).collect())
                }
            }
            Type::Union(id, args) => {
                let (target_id, new_args) = self.erase_union(*id, args);
                Type::Union(target_id, new_args)
            }
            Type::Array(e) => Type::Array(Box::new(self.ty(e))),
            Type::ArrayView(e) => Type::ArrayView(Box::new(self.ty(e))),
            Type::FixedArray(e, n) => Type::FixedArray(Box::new(self.ty(e)), n.clone()),
            Type::List(e) => Type::List(Box::new(self.ty(e))),
            Type::Vec(e) => Type::Vec(Box::new(self.ty(e))),
            Type::Tuple(es) => Type::Tuple(es.iter().map(|e| self.ty(e)).collect()),
            Type::Once(e) => Type::Once(Box::new(self.ty(e))),
            Type::Reference(e, m) => Type::Reference(Box::new(self.ty(e)), *m),
            Type::Shared(e, k) => Type::Shared(Box::new(self.ty(e)), *k),
            Type::FnPtr(e) => Type::FnPtr(Box::new(self.ty(e))),
            Type::Function(params, ret) => {
                let new_params = FunctionParameters {
                    types: params.types.iter().map(|t| self.ty(t)).collect(),
                    conventions: params.conventions.clone(),
                    pure: params.pure,
                };
                Type::Function(
                    std::sync::Arc::new(new_params),
                    std::sync::Arc::new(self.ty(ret)),
                )
            }
            _ => ty.clone(),
        }
    }

    fn signature(&mut self, sig: &Signature) -> Signature {
        let mut out = sig.clone();
        out.parameters = sig.parameters.iter().map(|t| self.ty(t)).collect();
        out.result = self.ty(&sig.result);
        out
    }

    fn func_ref(&mut self, fref: &mut FunctionRef) {
        if let FunctionRef::Builtin(inst) = fref {
            for arg in &mut inst.types {
                *arg = self.ty(arg);
            }
        }
    }

    fn expr(&mut self, expr: &mut TypedExpr) {
        // Erase direct calls to zero-cost `@newtype` identity helpers (`make`, `get`, `get_ref`)
        // straight to their single argument (0 instructions even at -O0 and in fast backend).
        if let TypedExprKind::Call(callee, args) = &mut expr.kind
            && args.len() == 1
            && matches!(
                callee.kind,
                TypedExprKind::Function(FunctionRef::User(id)) if self.identity_fns.contains(&id)
            )
        {
            let TypedExprKind::Call(_, mut args) =
                std::mem::replace(&mut expr.kind, TypedExprKind::Unit)
            else {
                unreachable!()
            };
            let mut inner = args.pop().unwrap();
            self.expr(&mut inner);
            *expr = inner;
            return;
        }
        // Erase single-field `@newtype` record construction: `Port { value: v }` -> `v`.
        if self.is_erased(&expr.ty)
            && matches!(&expr.kind, TypedExprKind::Record(fields) if fields.len() == 1)
        {
            let TypedExprKind::Record(mut fields) =
                std::mem::replace(&mut expr.kind, TypedExprKind::Unit)
            else {
                unreachable!()
            };
            let mut inner = fields.pop().unwrap().1;
            self.expr(&mut inner);
            *expr = inner;
            return;
        }
        // Erase single-field `@newtype` field access: `p.value` -> `p`.
        if let TypedExprKind::Field(base, 0) = &expr.kind
            && self.is_erased(&base.ty)
        {
            let TypedExprKind::Field(mut base, _) =
                std::mem::replace(&mut expr.kind, TypedExprKind::Unit)
            else {
                unreachable!()
            };
            self.expr(&mut base);
            *expr = *base;
            return;
        }

        expr.ty = self.ty(&expr.ty);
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
            TypedExprKind::Function(fref) => self.func_ref(fref),
            TypedExprKind::GenericFunction(_, args) => {
                for a in args {
                    *a = self.ty(a);
                }
            }
            TypedExprKind::Method(m) => m.2 = self.ty(&m.2),
            TypedExprKind::TypeFunction(tf) => tf.receiver = self.ty(&tf.receiver),
            TypedExprKind::CaseConstructor { union_id, args, .. } => {
                let (new_uid, new_args) = self.erase_union(*union_id, args);
                *union_id = new_uid;
                *args = new_args;
            }
            TypedExprKind::Return(inner)
            | TypedExprKind::Unary(_, inner)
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
            | TypedExprKind::UnionTag(inner)
            | TypedExprKind::Checked(inner) => self.expr(inner),
            TypedExprKind::FromEnd { offset, .. } => self.expr(offset),
            TypedExprKind::UnionPayload { value, .. } => self.expr(value),
            TypedExprKind::Construct {
                union_id, payload, ..
            } => {
                if let Type::Union(new_uid, _) = expr.ty {
                    *union_id = new_uid;
                }
                if let Some(p) = payload {
                    self.expr(p);
                }
            }
            TypedExprKind::Binary(_, l, r)
            | TypedExprKind::NewArray(l, r)
            | TypedExprKind::NewList(l, r)
            | TypedExprKind::Index(l, r)
            | TypedExprKind::Assign(l, r) => {
                self.expr(l);
                self.expr(r);
            }
            TypedExprKind::Call(callee, args) => {
                self.expr(callee);
                for a in args {
                    self.expr(a);
                }
            }
            TypedExprKind::HostCall(_, args)
            | TypedExprKind::Closure(_, args)
            | TypedExprKind::Parallel(_, args)
            | TypedExprKind::StructuralCompare(_, args)
            | TypedExprKind::StructuralHash(args)
            | TypedExprKind::StructuralDisplay(args)
            | TypedExprKind::Array(args)
            | TypedExprKind::List(args)
            | TypedExprKind::Tuple(args) => {
                for a in args {
                    self.expr(a);
                }
            }
            TypedExprKind::Lambda(lam) => {
                for p in &mut lam.parameters {
                    p.ty = self.ty(&p.ty);
                }
                for c in &mut lam.captures {
                    c.ty = self.ty(&c.ty);
                }
                for r in &mut lam.recursive {
                    r.ty = self.ty(&r.ty);
                }
                self.expr(&mut lam.body);
            }
            TypedExprKind::SelectWait(sw) => {
                for arm in &mut sw.arms {
                    if let Some(g) = &mut arm.guard {
                        self.expr(g);
                    }
                    self.expr(&mut arm.channel);
                    if let Some(s) = &mut arm.send {
                        self.expr(s);
                    }
                    arm.item = self.ty(&arm.item);
                }
            }
            TypedExprKind::Interpolated(interp) => {
                for hole in &mut interp.holes {
                    self.expr(&mut hole.operand);
                    if let Some(method) = &mut hole.method {
                        self.expr(method);
                    }
                }
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expr(condition);
                self.expr(then_branch);
                self.expr(else_branch);
            }
            TypedExprKind::While { condition, body } => {
                self.expr(condition);
                self.expr(body);
            }
            TypedExprKind::ForRange(fr) => {
                fr.local.ty = self.ty(&fr.local.ty);
                self.expr(&mut fr.start);
                self.expr(&mut fr.step);
                self.expr(&mut fr.finish);
                self.expr(&mut fr.body);
            }
            TypedExprKind::ForEach(fe) => {
                fe.owner.ty = self.ty(&fe.owner.ty);
                fe.local.ty = self.ty(&fe.local.ty);
                self.expr(&mut fe.source);
                self.expr(&mut fe.body);
            }
            TypedExprKind::Match(m) => {
                m.local.ty = self.ty(&m.local.ty);
                self.expr(&mut m.value);
                for arm in &mut m.arms {
                    for alt in &mut arm.alternatives {
                        for step in &mut alt.steps {
                            match step {
                                PatternStep::Test(e) => self.expr(e),
                                PatternStep::Bind(loc, e) => {
                                    loc.ty = self.ty(&loc.ty);
                                    self.expr(e);
                                }
                            }
                        }
                        for (loc, val) in &mut alt.bindings {
                            loc.ty = self.ty(&loc.ty);
                            self.expr(val);
                        }
                    }
                    if let Some(g) = &mut arm.guard {
                        self.expr(g);
                    }
                    self.expr(&mut arm.body);
                }
            }
            TypedExprKind::Block { bindings, result } => {
                for (loc, val) in bindings {
                    loc.ty = self.ty(&loc.ty);
                    self.expr(val);
                }
                self.expr(result);
            }
            TypedExprKind::Record(fields) => {
                for (_, val) in fields {
                    self.expr(val);
                }
            }
            TypedExprKind::RecordUpdate { base, fields } => {
                self.expr(base);
                for (_, val) in fields {
                    self.expr(val);
                }
            }
            TypedExprKind::Slice { value, start, end } => {
                self.expr(value);
                if let Some(s) = start {
                    self.expr(s);
                }
                if let Some(e) = end {
                    self.expr(e);
                }
            }
            TypedExprKind::Try(t) => {
                self.expr(&mut t.body);
                self.expr(&mut t.handler);
                if let Some(fin) = &mut t.finally {
                    self.expr(fin);
                }
            }
        }
    }
}

/// Small AST builder mirroring `SoaAst` in `src/soa.rs`.
struct NtAst {
    span: Span,
    nodes: Cell<usize>,
}

impl NtAst {
    fn ident(&self, text: impl Into<String>) -> Ident {
        Ident {
            text: text.into(),
            span: self.span,
            provenance: Provenance::Generated,
        }
    }

    fn make(&self, kind: ExprKind) -> Result<Expr, Diagnostic> {
        let sub = match &kind {
            ExprKind::Name(_) | ExprKind::QualifiedFunction(_) | ExprKind::Unit => 0,
            ExprKind::Field(v, _) | ExprKind::Borrow(v, ..) | ExprKind::Dereference(v, _) => {
                v.depth
            }
            ExprKind::Call(c, args) => args.iter().map(|a| a.depth).max().unwrap_or(0).max(c.depth),
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => condition
                .depth
                .max(then_branch.depth)
                .max(else_branch.depth),
            ExprKind::Record { fields, .. } => {
                fields.iter().map(|f| f.value.depth).max().unwrap_or(0)
            }
            _ => 1,
        };
        let depth = sub + 1;
        self.nodes.set(self.nodes.get() + 1);
        if depth > MAX_NESTING || self.nodes.get() > 32_768 {
            return Err(Diagnostic::of(
                DiagnosticKind::DerivingExpressionLimit,
                "'@newtype' companion synthesis exceeds the expression depth or node limit",
                self.span,
            ));
        }
        Ok(Expr {
            kind,
            span: self.span,
            depth,
        })
    }

    fn name(&self, text: &str) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Name(self.ident(text)))
    }

    fn field(&self, base: &str, name: &str) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Field(
            Box::new(self.name(base)?),
            self.ident(name),
        ))
    }

    fn record_field(&self, name: &str, value: Expr) -> RecordField {
        RecordField {
            name: self.ident(name),
            value,
            shorthand: false,
        }
    }

    fn record_lit(&self, key_name: &str, fields: Vec<RecordField>) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Record {
            name: Box::new(self.ident(key_name)),
            fields,
        })
    }

    fn conditional(
        &self,
        condition: Expr,
        then_branch: Expr,
        else_branch: Expr,
    ) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::If {
            condition: Box::new(condition),
            then_branch: Box::new(then_branch),
            else_branch: Box::new(else_branch),
        })
    }

    fn union_case(
        &self,
        union_qualified: &str,
        case_name: &str,
        payload: Option<Expr>,
    ) -> Result<Expr, Diagnostic> {
        let case_expr = self.make(ExprKind::Field(
            Box::new(self.name(&key_path(union_qualified))?),
            self.ident(case_name),
        ))?;
        match payload {
            Some(value) => self.make(ExprKind::Call(Box::new(case_expr), vec![value])),
            None => Ok(case_expr),
        }
    }
}
