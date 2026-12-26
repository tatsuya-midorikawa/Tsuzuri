//! The translation of a woven, specialized function to an SMT-LIB script of `QF_BV` (A21
//! Phase 5, appendix C of A21). Values are `Bool` and bit vectors only; traps are not values but
//! obligations, each the condition under which the expression that may trap is reached and traps.

use std::collections::{BTreeMap, BTreeSet};

use crate::check::{
    Builtin, CheckedFunction, CheckedModule, FunctionRef, Type, TypeContext, TypedExpr,
    TypedExprKind,
};
use crate::diagnostic::Span;
use crate::syntax::{BinaryOp, UnaryOp};

/// The most definitions of one script (appendix C.10).
pub(crate) const MAX_DEFINITIONS: usize = 50_000;
/// How deep calls are inlined.
const MAX_INLINE: usize = 8;

/// Creation identifier of a value whose type has a user `Drop` (GB05).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DropId {
    Known(usize),
    Choice(String, Vec<usize>),
}

/// A value of the script: SMT-LIB terms, with the widths of bit vectors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    Unit,
    Bool(String),
    Bits(String, u16),
    Tuple(Vec<Value>),
    Tracked(Box<Value>, DropId),
}

fn peel(mut value: &Value) -> &Value {
    while let Value::Tracked(inner, _) = value {
        value = inner;
    }
    value
}

fn collect_drops(value: &Value, known: &mut BTreeSet<usize>, choices: &mut Vec<String>) {
    match value {
        Value::Tracked(inner, DropId::Known(id)) => {
            known.insert(*id);
            collect_drops(inner, known, choices);
        }
        Value::Tracked(inner, DropId::Choice(term, _)) => {
            choices.push(term.clone());
            collect_drops(inner, known, choices);
        }
        Value::Tuple(elements) => {
            for element in elements {
                collect_drops(element, known, choices);
            }
        }
        Value::Unit | Value::Bool(_) | Value::Bits(..) => {}
    }
}

fn direct_child_drops(value: &Value, out: &mut Vec<usize>) {
    match value {
        Value::Tracked(_, DropId::Known(id)) => out.push(*id),
        Value::Tracked(_, DropId::Choice(_, ids)) => out.extend(ids.iter().copied()),
        Value::Tuple(elements) => {
            for element in elements {
                direct_child_drops(element, out);
            }
        }
        Value::Unit | Value::Bool(_) | Value::Bits(..) => {}
    }
}

fn collect_drop_ids(value: &Value, out: &mut BTreeSet<usize>) {
    match value {
        Value::Tracked(inner, id) => {
            match id {
                DropId::Known(id) => {
                    out.insert(*id);
                }
                DropId::Choice(_, ids) => out.extend(ids.iter().copied()),
            }
            collect_drop_ids(inner, out);
        }
        Value::Tuple(elements) => {
            for element in elements {
                collect_drop_ids(element, out);
            }
        }
        Value::Unit | Value::Bool(_) | Value::Bits(..) => {}
    }
}

struct CreatedDrop {
    id: usize,
    value: Value,
    ty: Type,
    path: String,
    span: Span,
    has_user_drop: bool,
    children: Vec<usize>,
}

/// Why a function cannot be proved: the English reason of appendix C.2 and C.3, and where.
#[derive(Clone, Debug)]
pub(crate) struct Unsupported {
    pub reason: String,
    pub span: Span,
}

/// A condition under which the program traps: the name of its definition and what traps.
#[derive(Clone, Debug)]
pub(crate) struct Obligation {
    pub name: String,
    pub what: &'static str,
}

/// The term of `value` (`width` bits) as SMT-LIB.
pub fn literal(value: u128, width: u16) -> String {
    let masked = if width >= 128 {
        value
    } else {
        value & ((1u128 << width) - 1)
    };
    format!("(_ bv{masked} {width})")
}

/// The term of `left operator right` on integers of `width` bits, signed or not, as the language
/// defines the operator (it wraps; the traps of `/` and `%` are obligations, not values). `None`
/// for an operator that is not an integer operation of the language.
pub fn binary_term(
    operator: BinaryOp,
    width: u16,
    signed: bool,
    left: &str,
    right: &str,
) -> Option<String> {
    let mask = || literal(u128::from(width - 1), width);
    Some(match operator {
        BinaryOp::Add => format!("(bvadd {left} {right})"),
        BinaryOp::Subtract => format!("(bvsub {left} {right})"),
        BinaryOp::Multiply => format!("(bvmul {left} {right})"),
        BinaryOp::Divide if signed => format!("(bvsdiv {left} {right})"),
        BinaryOp::Divide => format!("(bvudiv {left} {right})"),
        BinaryOp::Remainder if signed => format!("(bvsrem {left} {right})"),
        BinaryOp::Remainder => format!("(bvurem {left} {right})"),
        BinaryOp::Less if signed => format!("(bvslt {left} {right})"),
        BinaryOp::Less => format!("(bvult {left} {right})"),
        BinaryOp::LessEqual if signed => format!("(bvsle {left} {right})"),
        BinaryOp::LessEqual => format!("(bvule {left} {right})"),
        BinaryOp::Greater if signed => format!("(bvsgt {left} {right})"),
        BinaryOp::Greater => format!("(bvugt {left} {right})"),
        BinaryOp::GreaterEqual if signed => format!("(bvsge {left} {right})"),
        BinaryOp::GreaterEqual => format!("(bvuge {left} {right})"),
        BinaryOp::Equal => format!("(= {left} {right})"),
        BinaryOp::NotEqual => format!("(not (= {left} {right}))"),
        BinaryOp::BitAnd => format!("(bvand {left} {right})"),
        BinaryOp::BitOr => format!("(bvor {left} {right})"),
        BinaryOp::BitXor => format!("(bvxor {left} {right})"),
        BinaryOp::ShiftLeft => format!("(bvshl {left} (bvand {right} {}))", mask()),
        BinaryOp::ShiftRight if signed => format!("(bvashr {left} (bvand {right} {}))", mask()),
        BinaryOp::ShiftRight | BinaryOp::ShiftRightUnsigned => {
            format!("(bvlshr {left} (bvand {right} {}))", mask())
        }
        BinaryOp::And | BinaryOp::Or | BinaryOp::Power | BinaryOp::Pipe => return None,
    })
}

fn sort(width: u16) -> String {
    format!("(_ BitVec {width})")
}

/// One script under construction: declarations, definitions and obligations, in order.
pub(crate) struct Translator<'a> {
    module: &'a CheckedModule,
    types: TypeContext<'a>,
    pub(crate) declarations: Vec<String>,
    pub(crate) definitions: Vec<String>,
    pub(crate) obligations: Vec<Obligation>,
    /// The arguments' constants and types, for the counterexample.
    pub(crate) arguments: Vec<(Value, Type)>,
    /// Premises that the arguments' types give (a union's tag is below its case count).
    pub(crate) premises: Vec<String>,
    environment: BTreeMap<usize, Value>,
    inlined: Vec<usize>,
    next: usize,
    /// Inside the condition of a contract line: a division there is not supported.
    in_contract: bool,
    drops: Vec<CreatedDrop>,
    next_drop: usize,
}

type Translated = Result<Value, Unsupported>;

fn unsupported(reason: impl Into<String>, span: Span) -> Unsupported {
    Unsupported {
        reason: reason.into(),
        span,
    }
}

impl<'a> Translator<'a> {
    pub(crate) fn new(module: &'a CheckedModule) -> Self {
        Self {
            module,
            types: module.types(),
            declarations: Vec::new(),
            definitions: Vec::new(),
            obligations: Vec::new(),
            arguments: Vec::new(),
            premises: Vec::new(),
            environment: BTreeMap::new(),
            inlined: Vec::new(),
            next: 0,
            in_contract: false,
            drops: Vec::new(),
            next_drop: 0,
        }
    }

    fn define(&mut self, sort: &str, term: String, span: Span) -> Result<String, Unsupported> {
        if self.definitions.len() >= MAX_DEFINITIONS {
            return Err(unsupported("a proof script that is too large", span));
        }
        let name = format!("t{}", self.next);
        self.next += 1;
        self.definitions
            .push(format!("(define-fun {name} () {sort} {term})"));
        Ok(name)
    }

    fn boolean(&mut self, term: String, span: Span) -> Result<String, Unsupported> {
        if term.starts_with('(') {
            self.define("Bool", term, span)
        } else {
            Ok(term)
        }
    }

    fn bits(&mut self, term: String, width: u16, span: Span) -> Result<String, Unsupported> {
        if term.starts_with('(') && !term.starts_with("(_ bv") {
            self.define(&sort(width), term, span)
        } else {
            Ok(term)
        }
    }

    /// Records that the program traps when `condition` holds on `path`.
    fn obligation(&mut self, path: &str, condition: &str, what: &'static str) {
        let name = format!("o{}", self.obligations.len());
        let condition = if path == "true" {
            condition.to_owned()
        } else {
            format!("(and {path} {condition})")
        };
        self.definitions
            .push(format!("(define-fun {name} () Bool {condition})"));
        self.obligations.push(Obligation { name, what });
    }

    /// The value of a type: `None` with the reason when the type is not supported (C.2).
    fn shape(&self, ty: &Type) -> Result<Shape, String> {
        Ok(match ty {
            Type::Integer(width, _) | Type::FixedPoint(width, _) => Shape::Bits(*width),
            Type::Bool => Shape::Bool,
            Type::Unit => Shape::Unit,
            Type::Reference(inner, false) => self.shape(inner)?,
            Type::Reference(_, true) => return Err("a mutable reference".into()),
            Type::Tuple(elements) => Shape::Tuple(
                elements
                    .iter()
                    .map(|element| self.shape(element))
                    .collect::<Result<_, _>>()?,
            ),
            Type::Record(id, arguments) => {
                if self.types.records[*id].packed.is_some() {
                    return Err("a packed record".into());
                }
                if self.types.recursive(ty) {
                    return Err("a recursive type".into());
                }
                Shape::Tuple(
                    self.types
                        .record_fields(*id, arguments)
                        .iter()
                        .map(|field| self.shape(field))
                        .collect::<Result<_, _>>()?,
                )
            }
            Type::Union(id, arguments) => {
                let payloads = self.types.union_payloads(*id, arguments);
                if payloads.iter().any(Option::is_some) || self.types.recursive(ty) {
                    return Err("a union with a payload".into());
                }
                Shape::Tag(payloads.len())
            }
            Type::Binary(_) | Type::Decimal(_) | Type::Simd(_) => {
                return Err("a floating-point value".into());
            }
            Type::Char | Type::Utf8Char => return Err("a character".into()),
            Type::Rational(_) => return Err("a rational value".into()),
            Type::String | Type::Utf8String => return Err("a string".into()),
            Type::Array(_)
            | Type::ArrayView(_)
            | Type::FixedArray(..)
            | Type::List(_)
            | Type::Vec(_) => return Err("an array or list".into()),
            Type::Function(..) => return Err("a closure".into()),
            Type::Once(_) => return Err("a tzroutine body".into()),
            Type::Dyn(_) => return Err("a dyn value".into()),
            Type::Shared(..) => return Err("a shared pointer".into()),
            Type::Handle(..) => return Err("an extern handle".into()),
            Type::FnPtr(_) => return Err("a function pointer".into()),
            Type::Length(_)
            | Type::Application(..)
            | Type::Partial(_)
            | Type::Variable(_)
            | Type::Infer(_)
            | Type::Error => return Err("an unresolved type".into()),
        })
    }

    /// Declares the constants of an argument of type `ty` named `name`.
    fn declare(&mut self, name: &str, shape: &Shape) -> Value {
        match shape {
            Shape::Unit => Value::Unit,
            Shape::Bool => {
                self.declarations
                    .push(format!("(declare-const {name} Bool)"));
                Value::Bool(name.into())
            }
            Shape::Bits(width) => {
                self.declarations
                    .push(format!("(declare-const {name} {})", sort(*width)));
                Value::Bits(name.into(), *width)
            }
            Shape::Tag(count) => {
                self.declarations
                    .push(format!("(declare-const {name} {})", sort(32)));
                self.premises
                    .push(format!("(bvult {name} {})", literal(*count as u128, 32)));
                Value::Bits(name.into(), 32)
            }
            Shape::Tuple(elements) => Value::Tuple(
                elements
                    .iter()
                    .enumerate()
                    .map(|(index, element)| self.declare(&format!("{name}_{index}"), element))
                    .collect(),
            ),
        }
    }

    fn track(&mut self, value: Value, ty: &Type, path: &str, span: Span) -> Translated {
        let has_user_drop =
            ty.has_user_drop(&self.types) && self.module.user_drops.contains_key(ty);
        let mut children = Vec::new();
        if matches!(ty, Type::Record(..) | Type::Tuple(..)) {
            direct_child_drops(&value, &mut children);
        }
        if !has_user_drop && children.is_empty() {
            return Ok(value);
        }
        let id = self.next_drop;
        self.next_drop += 1;
        self.drops.push(CreatedDrop {
            id,
            value: value.clone(),
            ty: ty.clone(),
            path: path.to_owned(),
            span,
            has_user_drop,
            children,
        });
        if has_user_drop {
            Ok(Value::Tracked(Box::new(value), DropId::Known(id)))
        } else {
            Ok(value)
        }
    }

    fn track_parameter(&mut self, value: Value, ty: &Type, span: Span) -> Translated {
        match (value, ty) {
            (value, Type::Reference(..)) => Ok(value),
            (Value::Tuple(elements), Type::Tuple(types)) => {
                let tracked = elements
                    .into_iter()
                    .zip(types.iter())
                    .map(|(element, element_ty)| self.track_parameter(element, element_ty, span))
                    .collect::<Result<Vec<_>, _>>()?;
                self.track(Value::Tuple(tracked), ty, "true", span)
            }
            (Value::Tuple(elements), Type::Record(id, arguments)) => {
                let fields = self.types.record_fields(*id, arguments);
                let tracked = elements
                    .into_iter()
                    .zip(fields)
                    .map(|(element, field_ty)| self.track_parameter(element, &field_ty, span))
                    .collect::<Result<Vec<_>, _>>()?;
                self.track(Value::Tuple(tracked), ty, "true", span)
            }
            (value, ty) => self.track(value, ty, "true", span),
        }
    }

    fn expand_drop(
        &mut self,
        item: CreatedDrop,
        drop_path: &str,
        span: Span,
    ) -> Result<(), Unsupported> {
        let Some(&drop_fn) = self.module.user_drops.get(&item.ty) else {
            return Ok(());
        };
        let start = self.drops.len();
        let _ = self.inline_call(drop_fn, vec![item.value], drop_path, span)?;
        self.drop_scope(start, &Value::Unit, span)
    }

    fn expand_drops(
        &mut self,
        tail: Vec<CreatedDrop>,
        choices: &[String],
    ) -> Result<(), Unsupported> {
        let pos_by_id: BTreeMap<usize, usize> = tail
            .iter()
            .enumerate()
            .map(|(index, item)| (item.id, index))
            .collect();
        let mut owned_children = BTreeSet::new();
        for item in &tail {
            for child in &item.children {
                if pos_by_id.contains_key(child) {
                    owned_children.insert(*child);
                }
            }
        }
        let mut entries: Vec<Option<CreatedDrop>> = tail.into_iter().map(Some).collect();
        for index in (0..entries.len()).rev() {
            let Some(id) = entries[index].as_ref().map(|item| item.id) else {
                continue;
            };
            if owned_children.contains(&id) {
                continue;
            }
            self.expand_drop_tree(index, &pos_by_id, &mut entries, choices)?;
        }
        Ok(())
    }

    fn expand_drop_tree(
        &mut self,
        index: usize,
        pos_by_id: &BTreeMap<usize, usize>,
        entries: &mut [Option<CreatedDrop>],
        choices: &[String],
    ) -> Result<(), Unsupported> {
        let Some(item) = entries[index].take() else {
            return Ok(());
        };
        let children = item.children.clone();
        if item.has_user_drop {
            let mut drop_path = item.path.clone();
            let id_lit = literal(item.id as u128, 64);
            let item_span = item.span;
            for choice in choices {
                let not_returned = format!("(not (= {choice} {id_lit}))");
                drop_path = if drop_path == "true" {
                    self.boolean(not_returned, item_span)?
                } else {
                    self.boolean(format!("(and {drop_path} {not_returned})"), item_span)?
                };
            }
            self.expand_drop(item, &drop_path, item_span)?;
        }
        for child_id in children {
            if let Some(&child_index) = pos_by_id.get(&child_id) {
                self.expand_drop_tree(child_index, pos_by_id, entries, choices)?;
            }
        }
        Ok(())
    }

    fn drop_scope(
        &mut self,
        start: usize,
        escaping: &Value,
        _span: Span,
    ) -> Result<(), Unsupported> {
        if start >= self.drops.len() {
            return Ok(());
        }
        let mut known = BTreeSet::new();
        let mut choices = Vec::new();
        collect_drops(escaping, &mut known, &mut choices);
        if !choices.is_empty() {
            return Ok(());
        }
        let tail = self.drops.split_off(start);
        let mut retained = known;
        let mut to_drop = Vec::new();
        for item in tail {
            if retained.contains(&item.id)
                || (!item.has_user_drop && item.children.iter().any(|c| retained.contains(c)))
            {
                retained.insert(item.id);
                self.drops.push(item);
            } else {
                to_drop.push(item);
            }
        }
        self.expand_drops(to_drop, &[])
    }

    /// Expands `Drop.drop` for every tracked value not returned from the function (GB05).
    pub(crate) fn drop_remaining(
        &mut self,
        escaping: &Value,
        _span: Span,
    ) -> Result<(), Unsupported> {
        let mut known = BTreeSet::new();
        let mut choices = Vec::new();
        collect_drops(escaping, &mut known, &mut choices);
        let tail = std::mem::take(&mut self.drops)
            .into_iter()
            .filter(|item| !known.contains(&item.id))
            .collect();
        self.expand_drops(tail, &choices)
    }

    /// Binds the parameters of `function` to fresh constants `p0`, `p1`, ...
    pub(crate) fn parameters(&mut self, function: &CheckedFunction) -> Result<(), Unsupported> {
        for (index, parameter) in function.parameters.iter().enumerate() {
            let shape = self
                .shape(&parameter.ty)
                .map_err(|reason| unsupported(reason, parameter.span))?;
            let value = self.declare(&format!("p{index}"), &shape);
            let value = self.track_parameter(value, &parameter.ty, parameter.span)?;
            self.environment.insert(parameter.id, value.clone());
            self.arguments.push((value, parameter.ty.clone()));
        }
        Ok(())
    }

    pub(crate) fn bind(&mut self, local: usize, value: Value) {
        self.environment.insert(local, value);
    }

    /// A contract line's condition, where a division is not supported (C.10).
    pub(crate) fn condition(
        &mut self,
        expression: &TypedExpr,
        path: &str,
    ) -> Result<String, Unsupported> {
        self.in_contract = true;
        let value = self.translate(expression, path);
        self.in_contract = false;
        match value? {
            Value::Bool(term) => Ok(term),
            _ => Err(unsupported("an unresolved expression", expression.span)),
        }
    }

    fn ite(&mut self, condition: &str, then: Value, otherwise: Value, span: Span) -> Translated {
        Ok(match (then, otherwise) {
            (Value::Unit, Value::Unit) => Value::Unit,
            (Value::Bool(a), Value::Bool(b)) => {
                Value::Bool(self.define("Bool", format!("(ite {condition} {a} {b})"), span)?)
            }
            (Value::Bits(a, width), Value::Bits(b, _)) => Value::Bits(
                self.define(&sort(width), format!("(ite {condition} {a} {b})"), span)?,
                width,
            ),
            (Value::Tuple(a), Value::Tuple(b)) => Value::Tuple(
                a.into_iter()
                    .zip(b)
                    .map(|(a, b)| self.ite(condition, a, b, span))
                    .collect::<Result<_, _>>()?,
            ),
            (Value::Tracked(a, id_a), Value::Tracked(b, id_b)) => {
                let inner = self.ite(condition, *a, *b, span)?;
                let id = if id_a == id_b {
                    id_a
                } else {
                    let mut ids = Vec::new();
                    let term_a = match id_a {
                        DropId::Known(id) => {
                            ids.push(id);
                            literal(id as u128, 64)
                        }
                        DropId::Choice(term, branch_ids) => {
                            ids.extend(branch_ids);
                            term
                        }
                    };
                    let term_b = match id_b {
                        DropId::Known(id) => {
                            if !ids.contains(&id) {
                                ids.push(id);
                            }
                            literal(id as u128, 64)
                        }
                        DropId::Choice(term, branch_ids) => {
                            for id in branch_ids {
                                if !ids.contains(&id) {
                                    ids.push(id);
                                }
                            }
                            term
                        }
                    };
                    DropId::Choice(
                        self.define(
                            &sort(64),
                            format!("(ite {condition} {term_a} {term_b})"),
                            span,
                        )?,
                        ids,
                    )
                };
                Value::Tracked(Box::new(inner), id)
            }
            _ => return Err(unsupported("an unresolved expression", span)),
        })
    }

    fn equal(&mut self, left: &Value, right: &Value, span: Span) -> Result<String, Unsupported> {
        Ok(match (peel(left), peel(right)) {
            (Value::Unit, Value::Unit) => "true".into(),
            (Value::Bool(a), Value::Bool(b)) | (Value::Bits(a, _), Value::Bits(b, _)) => {
                self.boolean(format!("(= {a} {b})"), span)?
            }
            (Value::Tuple(a), Value::Tuple(b)) => {
                let parts = a
                    .iter()
                    .zip(b)
                    .map(|(a, b)| self.equal(a, b, span))
                    .collect::<Result<Vec<_>, _>>()?;
                if parts.is_empty() {
                    "true".into()
                } else {
                    self.boolean(format!("(and {})", parts.join(" ")), span)?
                }
            }
            _ => return Err(unsupported("an unresolved expression", span)),
        })
    }

    /// The value of `expression`, evaluated where `path` holds (C.1, C.3).
    pub(crate) fn translate(&mut self, expression: &TypedExpr, path: &str) -> Translated {
        use TypedExprKind as K;
        let span = expression.span;
        match &expression.kind {
            K::Int(value) => match self.shape(&expression.ty) {
                Ok(Shape::Bits(width)) => Ok(Value::Bits(literal(*value, width), width)),
                _ => Err(unsupported("an unresolved expression", span)),
            },
            K::Bool(value) => Ok(Value::Bool(value.to_string())),
            K::Unit => Ok(Value::Unit),
            K::Local(id) => self
                .environment
                .get(id)
                .cloned()
                .ok_or_else(|| unsupported("an unresolved expression", span)),
            K::Unary(operator, value) => {
                let value = self.translate(value, path)?;
                match (operator, value) {
                    (UnaryOp::Not, Value::Bool(term)) => {
                        Ok(Value::Bool(self.boolean(format!("(not {term})"), span)?))
                    }
                    (UnaryOp::Negate, Value::Bits(term, width)) => Ok(Value::Bits(
                        self.bits(format!("(bvneg {term})"), width, span)?,
                        width,
                    )),
                    (UnaryOp::BitNot, Value::Bits(term, width)) => Ok(Value::Bits(
                        self.bits(format!("(bvnot {term})"), width, span)?,
                        width,
                    )),
                    (UnaryOp::Plus, value) => Ok(value),
                    _ => Err(unsupported("an unresolved expression", span)),
                }
            }
            K::Binary(operator, left, right) => {
                self.binary(*operator, left, right, &expression.ty, path, span)
            }
            K::Call(callee, arguments) => self.call(callee, arguments, expression, path),
            K::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let Value::Bool(condition) = self.translate(condition, path)? else {
                    return Err(unsupported("an unresolved expression", span));
                };
                let then_path = self.boolean(format!("(and {path} {condition})"), span)?;
                let then = self.translate(then_branch, &then_path)?;
                let else_path = self.boolean(format!("(and {path} (not {condition}))"), span)?;
                let otherwise = self.translate(else_branch, &else_path)?;
                self.ite(&condition, then, otherwise, span)
            }
            K::Block { bindings, result } => {
                let start = self.drops.len();
                for (local, value) in bindings {
                    let value = self.translate(value, path)?;
                    self.environment.insert(local.id, value);
                }
                let result = self.translate(result, path)?;
                self.drop_scope(start, &result, span)?;
                Ok(result)
            }
            K::Match(m) => {
                let (local, value, arms) = (&m.local, &m.value, &m.arms);
                let value = self.translate(value, path)?;
                self.environment.insert(local.id, value);
                let mut reached = path.to_owned();
                let mut results: Vec<(String, Value)> = Vec::new();
                for (index, arm) in arms.iter().enumerate() {
                    if arm.alternatives.len() > 1
                        && arm.alternatives.iter().any(|alternative| {
                            !alternative.bindings.is_empty()
                                || alternative
                                    .steps
                                    .iter()
                                    .any(|step| matches!(step, crate::check::PatternStep::Bind(..)))
                        })
                    {
                        return Err(unsupported("a pattern with alternatives that bind", span));
                    }
                    let mut alternatives = Vec::new();
                    let mut alt_start = reached.clone();
                    for (alt_index, alternative) in arm.alternatives.iter().enumerate() {
                        let mut tests = Vec::new();
                        let mut current_path = alt_start.clone();
                        for step in &alternative.steps {
                            match step {
                                crate::check::PatternStep::Test(test) => {
                                    let Value::Bool(term) = self.translate(test, &current_path)?
                                    else {
                                        return Err(unsupported("an unresolved expression", span));
                                    };
                                    tests.push(term);
                                    current_path = self.boolean(
                                        format!("(and {alt_start} {})", tests.join(" ")),
                                        span,
                                    )?;
                                }
                                crate::check::PatternStep::Bind(local, value) => {
                                    let value = self.translate(value, &current_path)?;
                                    self.environment.insert(local.id, value);
                                }
                            }
                        }
                        for (local, value) in &alternative.bindings {
                            let value = self.translate(value, &current_path)?;
                            self.environment.insert(local.id, value);
                        }
                        let alt_matched = match tests.len() {
                            0 => "true".to_owned(),
                            1 => tests.pop().unwrap(),
                            _ => self.boolean(format!("(and {})", tests.join(" ")), span)?,
                        };
                        if alt_index + 1 < arm.alternatives.len() {
                            alt_start = self
                                .boolean(format!("(and {alt_start} (not {alt_matched}))"), span)?;
                        }
                        alternatives.push(alt_matched);
                    }
                    let mut matched = match alternatives.len() {
                        0 => "true".to_owned(),
                        1 => alternatives.pop().unwrap(),
                        _ => self.boolean(format!("(or {})", alternatives.join(" ")), span)?,
                    };
                    if let Some(guard) = &arm.guard {
                        let guard_path =
                            self.boolean(format!("(and {reached} {matched})"), span)?;
                        let Value::Bool(term) = self.translate(guard, &guard_path)? else {
                            return Err(unsupported("an unresolved expression", span));
                        };
                        matched = self.boolean(format!("(and {matched} {term})"), span)?;
                    }
                    let last = index + 1 == arms.len();
                    let body_path = self.boolean(format!("(and {reached} {matched})"), span)?;
                    let body = self.translate(&arm.body, &body_path)?;
                    // The value of the last arm stands for every path that reaches it, since
                    // the paths that it does not match trap.
                    results.push((if last { "true".into() } else { matched.clone() }, body));
                    reached = self.boolean(format!("(and {reached} (not {matched}))"), span)?;
                    // A value that no arm matches traps: the checker proves an explicit `match`
                    // exhaustive, but not the patterns and `when` guards of lambda parameters.
                    if last && matched != "true" {
                        self.obligation(&reached, "true", "pattern mismatch");
                    }
                }
                let Some((_, mut value)) = results.pop() else {
                    return Err(unsupported("an unresolved expression", span));
                };
                while let Some((condition, then)) = results.pop() {
                    value = self.ite(&condition, then, value, span)?;
                }
                Ok(value)
            }
            K::Record(fields) => {
                if matches!(
                    &expression.ty,
                    Type::Record(id, _) if self.types.records[*id].packed.is_some()
                ) {
                    return Err(unsupported("a packed record", span));
                }
                let mut values = vec![Value::Unit; fields.len()];
                for (index, value) in fields {
                    let value = self.translate(value, path)?;
                    if let Some(slot) = values.get_mut(*index) {
                        *slot = value;
                    }
                }
                self.track(Value::Tuple(values), &expression.ty, path, span)
            }
            K::RecordUpdate { base, fields } => {
                if matches!(
                    &expression.ty,
                    Type::Record(id, _) if self.types.records[*id].packed.is_some()
                ) {
                    return Err(unsupported("a packed record", span));
                }
                let mut base = self.translate(base, path)?;
                while let Value::Tracked(inner, _) = base {
                    base = *inner;
                }
                let Value::Tuple(mut values) = base else {
                    return Err(unsupported("an unresolved expression", span));
                };
                for (index, value) in fields {
                    let value = self.translate(value, path)?;
                    if let Some(slot) = values.get_mut(*index) {
                        *slot = value;
                    }
                }
                self.track(Value::Tuple(values), &expression.ty, path, span)
            }
            K::Tuple(values) => {
                let values = values
                    .iter()
                    .map(|value| self.translate(value, path))
                    .collect::<Result<_, _>>()?;
                self.track(Value::Tuple(values), &expression.ty, path, span)
            }
            K::Field(value, index) => {
                let mut base = self.translate(value, path)?;
                while let Value::Tracked(inner, _) = base {
                    base = *inner;
                }
                match base {
                    Value::Tuple(mut values) if *index < values.len() => {
                        Ok(values.swap_remove(*index))
                    }
                    _ => Err(unsupported("an unresolved expression", span)),
                }
            }
            K::Borrow(value, false)
            | K::BorrowOperand(value)
            | K::Dereference(value)
            | K::ReferenceOperand(value) => self.translate(value, path),
            K::Borrow(_, true) => Err(unsupported("a mutable reference", span)),
            K::Cast(value) => {
                let (Type::Integer(to, _), Type::Integer(from, signed)) =
                    (&expression.ty, &value.ty)
                else {
                    return Err(unsupported(
                        format!("a cast of '{}'", value.ty.display(&self.types)),
                        span,
                    ));
                };
                let Value::Bits(term, _) = self.translate(value, path)? else {
                    return Err(unsupported("an unresolved expression", span));
                };
                let term = match to.cmp(from) {
                    std::cmp::Ordering::Equal => return Ok(Value::Bits(term, *to)),
                    std::cmp::Ordering::Less => format!("((_ extract {} 0) {term})", to - 1),
                    std::cmp::Ordering::Greater if *signed => {
                        format!("((_ sign_extend {}) {term})", to - from)
                    }
                    std::cmp::Ordering::Greater => {
                        format!("((_ zero_extend {}) {term})", to - from)
                    }
                };
                Ok(Value::Bits(self.define(&sort(*to), term, span)?, *to))
            }
            K::Construct {
                case_id,
                payload: None,
                ..
            } => self.track(
                Value::Bits(literal(*case_id as u128, 32), 32),
                &expression.ty,
                path,
                span,
            ),
            K::Construct {
                payload: Some(_), ..
            }
            | K::UnionPayload { .. } => Err(unsupported("a union with a payload", span)),
            K::UnionTag(value) => {
                let mut value = self.translate(value, path)?;
                while let Value::Tracked(inner, _) = value {
                    value = *inner;
                }
                Ok(value)
            }
            K::StructuralCompare(operator, values) => match (operator, values.as_slice()) {
                (BinaryOp::Equal | BinaryOp::NotEqual, [left, right]) => {
                    let left = self.translate(left, path)?;
                    let right = self.translate(right, path)?;
                    let equal = self.equal(&left, &right, span)?;
                    Ok(Value::Bool(if *operator == BinaryOp::Equal {
                        equal
                    } else {
                        self.boolean(format!("(not {equal})"), span)?
                    }))
                }
                (
                    BinaryOp::Equal
                    | BinaryOp::NotEqual
                    | BinaryOp::Less
                    | BinaryOp::LessEqual
                    | BinaryOp::Greater
                    | BinaryOp::GreaterEqual,
                    [left, right, methods @ ..],
                ) if !methods.is_empty() => {
                    self.structural_compare(*operator, left, right, methods, path, span)
                }
                _ => Err(unsupported("a structural comparison", span)),
            },
            K::Function(_) => Err(unsupported("a function value", span)),
            K::Error
            | K::GenericFunction(..)
            | K::Method(..)
            | K::TypeFunction(..)
            | K::GenericInteger(..)
            | K::GenericFloat(_)
            | K::ConstParam(_)
            | K::CaseConstructor { .. }
            | K::SaturatingIndex(_)
            | K::FromEnd { .. } => Err(unsupported("an unresolved expression", span)),
            K::Float(_) => Err(unsupported("a floating-point value", span)),
            K::Rational(_) => Err(unsupported("a rational value", span)),
            K::String(_) | K::StringLength(_) => Err(unsupported("a string", span)),
            K::StructuralHash(_) => Err(unsupported("a hash", span)),
            K::StructuralDisplay(_) | K::Interpolated(_) => {
                Err(unsupported("a text conversion", span))
            }
            K::Return(_) => Err(unsupported("an early return", span)),
            K::Break | K::Continue | K::While { .. } | K::ForRange(..) | K::ForEach(..) => {
                Err(unsupported("a loop", span))
            }
            K::Lambda(..) | K::Closure(..) => Err(unsupported("a closure", span)),
            K::RoutineGo(_) | K::Parallel(..) => {
                Err(unsupported("a tzroutine or a parallel operation", span))
            }
            K::SelectWait(_) => Err(unsupported("a select", span)),
            K::HostCall(..) => Err(unsupported("an extern call", span)),
            K::Static(_) => Err(unsupported("a static value", span)),
            K::Array(_)
            | K::ByteString(_)
            | K::List(_)
            | K::ListTail(..)
            | K::NewArray(..)
            | K::NewList(..)
            | K::NewLiteral(_)
            | K::Index(..)
            | K::Slice { .. }
            | K::Length(_) => Err(unsupported("an array or list", span)),
            K::Assign(..) => Err(unsupported("an assignment", span)),
            K::Checked(_) => Err(unsupported("a '@checked' operation", span)),
            K::Try(_) | K::RaisedException | K::Reraise => Err(unsupported("an exception", span)),
            K::DynDispatch { .. } => Err(unsupported("a dyn call", span)),
        }
    }

    fn structural_compare(
        &mut self,
        operator: BinaryOp,
        left_expr: &TypedExpr,
        right_expr: &TypedExpr,
        methods: &[TypedExpr],
        path: &str,
        span: Span,
    ) -> Translated {
        let Type::Reference(ty, _) = &left_expr.ty else {
            return Err(unsupported("a structural comparison", span));
        };
        let Type::Tuple(elements) = ty.as_ref() else {
            return Err(unsupported("a structural comparison", span));
        };
        let equality = matches!(operator, BinaryOp::Equal | BinaryOp::NotEqual);
        let stride = if equality { 1 } else { 2 };
        if methods.len() != elements.len() * stride {
            return Err(unsupported("a structural comparison", span));
        }
        let left_value = self.translate(left_expr, path)?;
        let right_value = self.translate(right_expr, path)?;
        let (Value::Tuple(left_items), Value::Tuple(right_items)) =
            (peel(&left_value), peel(&right_value))
        else {
            return Err(unsupported("a structural comparison", span));
        };
        if left_items.len() != elements.len() || right_items.len() != elements.len() {
            return Err(unsupported("a structural comparison", span));
        }
        let mut current_path = path.to_owned();
        let mut steps = Vec::with_capacity(elements.len());
        for (index, element) in elements.iter().enumerate() {
            let pair_methods = &methods[index * stride..][..stride];
            let borrowed = Type::Reference(Box::new(element.clone()), false);
            let eq_args = vec![
                (left_items[index].clone(), &borrowed),
                (right_items[index].clone(), &borrowed),
            ];
            let Value::Bool(equal) = self.call_values(
                &pair_methods[0],
                eq_args,
                &Type::Bool,
                &current_path,
                span,
                self.drops.len(),
            )?
            else {
                return Err(unsupported("a structural comparison", span));
            };
            let different_path =
                self.boolean(format!("(and {current_path} (not {equal}))"), span)?;
            let compared = match operator {
                BinaryOp::Equal => "false".into(),
                BinaryOp::NotEqual => "true".into(),
                _ => {
                    let cmp_args = vec![
                        (left_items[index].clone(), &borrowed),
                        (right_items[index].clone(), &borrowed),
                    ];
                    let Value::Bool(result) = self.call_values(
                        &pair_methods[1],
                        cmp_args,
                        &Type::Bool,
                        &different_path,
                        span,
                        self.drops.len(),
                    )?
                    else {
                        return Err(unsupported("a structural comparison", span));
                    };
                    result
                }
            };
            steps.push((equal.clone(), compared));
            current_path = self.boolean(format!("(and {current_path} {equal})"), span)?;
        }
        let mut result = matches!(
            operator,
            BinaryOp::Equal | BinaryOp::LessEqual | BinaryOp::GreaterEqual
        )
        .to_string();
        while let Some((equal, compared)) = steps.pop() {
            result = self.boolean(format!("(ite {equal} {result} {compared})"), span)?;
        }
        Ok(Value::Bool(result))
    }

    fn collect_pipe_callee<'e>(
        &self,
        callee: &'e TypedExpr,
    ) -> Option<(&'e TypedExpr, Vec<&'e TypedExpr>)> {
        let mut groups: Vec<&'e [TypedExpr]> = Vec::new();
        let mut head = callee;
        while let TypedExprKind::Call(inner, arguments) = &head.kind {
            groups.push(arguments.as_slice());
            head = inner;
        }
        match head.kind {
            TypedExprKind::Function(FunctionRef::User(id)) => {
                let arity = self.module.functions[id].parameters.len();
                let mut prefix = Vec::new();
                for group in groups.iter().rev() {
                    prefix.extend(group.iter());
                    if prefix.len() >= arity {
                        return None;
                    }
                }
                if prefix.len() + 1 != arity {
                    return None;
                }
                Some((head, prefix))
            }
            TypedExprKind::Function(FunctionRef::Builtin(_)) => {
                let mut prefix = Vec::new();
                for group in groups.into_iter().rev() {
                    prefix.extend(group.iter());
                }
                Some((head, prefix))
            }
            _ => None,
        }
    }

    fn binary(
        &mut self,
        operator: BinaryOp,
        left: &TypedExpr,
        right: &TypedExpr,
        result_ty: &Type,
        path: &str,
        span: Span,
    ) -> Translated {
        match operator {
            BinaryOp::And | BinaryOp::Or => {
                let Value::Bool(left) = self.translate(left, path)? else {
                    return Err(unsupported("an unresolved expression", span));
                };
                let right_path = if operator == BinaryOp::And {
                    self.boolean(format!("(and {path} {left})"), span)?
                } else {
                    self.boolean(format!("(and {path} (not {left}))"), span)?
                };
                let Value::Bool(right) = self.translate(right, &right_path)? else {
                    return Err(unsupported("an unresolved expression", span));
                };
                let word = if operator == BinaryOp::And {
                    "and"
                } else {
                    "or"
                };
                return Ok(Value::Bool(
                    self.boolean(format!("({word} {left} {right})"), span)?,
                ));
            }
            BinaryOp::Power => return Err(unsupported("a power operator", span)),
            BinaryOp::Pipe => {
                let Some((callee, prefix)) = self.collect_pipe_callee(right) else {
                    return Err(unsupported("a closure call", span));
                };
                let start = self.drops.len();
                let left_value = self.translate(left, path)?;
                let mut values = Vec::with_capacity(prefix.len() + 1);
                for argument in prefix {
                    values.push((self.translate(argument, path)?, &argument.ty));
                }
                values.push((left_value, &left.ty));
                return self.call_values(callee, values, result_ty, path, span, start);
            }
            _ => {}
        }
        let left_value = self.translate(left, path)?;
        let right_value = self.translate(right, path)?;
        match (&left_value, &right_value) {
            (Value::Bits(a, width), Value::Bits(b, right_width)) => {
                let is_fixed = matches!(left.ty, Type::FixedPoint(..))
                    || matches!(&left.ty, Type::Reference(inner, _) if matches!(**inner, Type::FixedPoint(..)));
                if is_fixed {
                    let scaled_mul = operator == BinaryOp::Multiply
                        && match &left.ty {
                            Type::FixedPoint(_, s) => !matches!(**s, Type::Length(0)),
                            Type::Reference(inner, _) => match &**inner {
                                Type::FixedPoint(_, s) => !matches!(**s, Type::Length(0)),
                                _ => true,
                            },
                            _ => true,
                        };
                    if scaled_mul || operator == BinaryOp::Divide {
                        return Err(unsupported(
                            "scaled fixed-point multiplication or division",
                            span,
                        ));
                    }
                }
                let signed = is_fixed
                    || matches!(left.ty, Type::Integer(_, true))
                    || matches!(&left.ty, Type::Reference(inner, _) if matches!(**inner, Type::Integer(_, true)));
                let width = *width;
                if matches!(operator, BinaryOp::Divide | BinaryOp::Remainder) {
                    if self.in_contract {
                        return Err(unsupported("a division in a contract", span));
                    }
                    let zero = literal(0, width);
                    self.obligation(path, &format!("(= {b} {zero})"), "integer division by zero");
                    if signed {
                        let minimum = literal(1u128 << (width - 1), width);
                        let minus_one = literal(u128::MAX, width);
                        self.obligation(
                            path,
                            &format!("(and (= {a} {minimum}) (= {b} {minus_one}))"),
                            "integer division overflow",
                        );
                    }
                }
                let resized;
                let right_term: &str = if matches!(
                    operator,
                    BinaryOp::ShiftLeft | BinaryOp::ShiftRight | BinaryOp::ShiftRightUnsigned
                ) && *right_width != width
                {
                    let expr = if width < *right_width {
                        format!("((_ extract {} 0) {b})", width - 1)
                    } else {
                        format!("((_ zero_extend {}) {b})", width - *right_width)
                    };
                    resized = self.define(&sort(width), expr, span)?;
                    &resized
                } else {
                    b
                };
                let term = binary_term(operator, width, signed, a, right_term)
                    .ok_or_else(|| unsupported("an unresolved expression", span))?;
                Ok(match operator {
                    BinaryOp::Less
                    | BinaryOp::LessEqual
                    | BinaryOp::Greater
                    | BinaryOp::GreaterEqual
                    | BinaryOp::Equal
                    | BinaryOp::NotEqual => Value::Bool(self.boolean(term, span)?),
                    _ => Value::Bits(self.define(&sort(width), term, span)?, width),
                })
            }
            (Value::Bool(a), Value::Bool(b)) => match operator {
                BinaryOp::Equal => Ok(Value::Bool(self.boolean(format!("(= {a} {b})"), span)?)),
                BinaryOp::NotEqual => Ok(Value::Bool(
                    self.boolean(format!("(not (= {a} {b}))"), span)?,
                )),
                _ => Err(unsupported("an unresolved expression", span)),
            },
            (Value::Unit, Value::Unit) => match operator {
                BinaryOp::Equal | BinaryOp::LessEqual | BinaryOp::GreaterEqual => {
                    Ok(Value::Bool("true".into()))
                }
                BinaryOp::NotEqual | BinaryOp::Less | BinaryOp::Greater => {
                    Ok(Value::Bool("false".into()))
                }
                _ => Err(unsupported("an unresolved expression", span)),
            },
            _ => Err(unsupported("an unresolved expression", span)),
        }
    }

    fn inline_call(&mut self, id: usize, values: Vec<Value>, path: &str, span: Span) -> Translated {
        let function = &self.module.functions[id];
        if self.inlined.contains(&id) {
            return Err(unsupported("a recursive call", span));
        }
        if self.inlined.len() >= MAX_INLINE {
            return Err(unsupported(
                format!("a call deeper than {MAX_INLINE}"),
                span,
            ));
        }
        // The callee's locals are numbered in their own function, so they would overwrite
        // the caller's: the callee sees only its parameters, and the caller's environment
        // comes back whole.
        let mut callee = BTreeMap::new();
        for (parameter, value) in function.parameters.iter().zip(values) {
            callee.insert(parameter.id, value);
        }
        let saved = std::mem::replace(&mut self.environment, callee);
        self.inlined.push(id);
        let outer = std::mem::replace(&mut self.in_contract, false);
        let result = self.translate(&function.body, path);
        self.in_contract = outer;
        self.inlined.pop();
        self.environment = saved;
        result
    }

    fn call(
        &mut self,
        callee: &TypedExpr,
        arguments: &[TypedExpr],
        expression: &TypedExpr,
        path: &str,
    ) -> Translated {
        let span = expression.span;
        if !matches!(callee.kind, TypedExprKind::Function(_)) {
            return Err(unsupported("a closure call", span));
        }
        if let TypedExprKind::Function(FunctionRef::User(id)) = &callee.kind
            && arguments.len() != self.module.functions[*id].parameters.len()
        {
            return Err(unsupported("a function value", span));
        }
        let start = self.drops.len();
        let values = arguments
            .iter()
            .map(|argument| Ok((self.translate(argument, path)?, &argument.ty)))
            .collect::<Result<Vec<_>, Unsupported>>()?;
        self.call_values(callee, values, &expression.ty, path, span, start)
    }

    fn call_values(
        &mut self,
        callee: &TypedExpr,
        values: Vec<(Value, &Type)>,
        result_ty: &Type,
        path: &str,
        span: Span,
        start: usize,
    ) -> Translated {
        match &callee.kind {
            TypedExprKind::Function(FunctionRef::User(id)) => {
                let function = &self.module.functions[*id];
                if values.len() != function.parameters.len() {
                    return Err(unsupported("a function value", span));
                }
                let values: Vec<Value> = values.into_iter().map(|(value, _)| value).collect();
                let mut owned = BTreeSet::new();
                for (parameter, value) in function.parameters.iter().zip(&values) {
                    if !matches!(parameter.ty, Type::Reference(..)) {
                        collect_drop_ids(value, &mut owned);
                    }
                }
                let call_start = if owned.is_empty() {
                    start
                } else {
                    let after = self.drops.split_off(start);
                    let before_ids: BTreeSet<usize> =
                        self.drops.iter().map(|item| item.id).collect();
                    let mut kept = Vec::new();
                    let mut moved = Vec::new();
                    for item in self.drops.drain(..) {
                        let is_owned_group = !item.has_user_drop
                            && item.children.iter().any(|c| owned.contains(c))
                            && item
                                .children
                                .iter()
                                .all(|c| owned.contains(c) || !before_ids.contains(c));
                        if owned.contains(&item.id) || is_owned_group {
                            owned.insert(item.id);
                            moved.push(item);
                        } else {
                            kept.push(item);
                        }
                    }
                    let call_start = kept.len();
                    self.drops = kept;
                    self.drops.extend(moved);
                    self.drops.extend(after);
                    call_start
                };
                let result = self.inline_call(*id, values, path, span)?;
                self.drop_scope(call_start, &result, span)?;
                Ok(result)
            }
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                let name = instance.builtin.name();
                let signed = values
                    .first()
                    .is_some_and(|(_, ty)| matches!(ty, Type::Integer(_, true)));
                let values: Vec<Value> = values.into_iter().map(|(value, _)| value).collect();
                match (instance.builtin, values.as_slice()) {
                    (
                        Builtin::Assert | Builtin::ContractRequires | Builtin::ContractEnsures,
                        [Value::Bool(condition)],
                    ) => {
                        let what = match instance.builtin {
                            Builtin::ContractRequires => "contract requires failed",
                            Builtin::ContractEnsures => "contract ensures failed",
                            _ => "assertion failed",
                        };
                        self.obligation(path, &format!("(not {condition})"), what);
                        Ok(Value::Unit)
                    }
                    (Builtin::Unreachable, _) if *result_ty == Type::Unit => {
                        self.obligation(path, "true", "unreachable code reached");
                        Ok(Value::Unit)
                    }
                    (Builtin::Not, [Value::Bool(value)]) => {
                        Ok(Value::Bool(self.boolean(format!("(not {value})"), span)?))
                    }
                    (Builtin::BoolLikely | Builtin::BoolUnlikely, [Value::Bool(value)]) => {
                        Ok(Value::Bool(value.clone()))
                    }
                    (
                        Builtin::IntSelect,
                        [Value::Bool(cond), Value::Bits(a, width), Value::Bits(b, _)],
                    ) => {
                        let width = *width;
                        Ok(Value::Bits(
                            self.define(&sort(width), format!("(ite {cond} {a} {b})"), span)?,
                            width,
                        ))
                    }
                    (
                        Builtin::IntMin | Builtin::IntMax,
                        [Value::Bits(a, width), Value::Bits(b, _)],
                    ) => {
                        let compare = match (instance.builtin, signed) {
                            (Builtin::IntMin, true) => "bvsle",
                            (Builtin::IntMin, false) => "bvule",
                            (_, true) => "bvsge",
                            (_, false) => "bvuge",
                        };
                        let width = *width;
                        Ok(Value::Bits(
                            self.define(
                                &sort(width),
                                format!("(ite ({compare} {a} {b}) {a} {b})"),
                                span,
                            )?,
                            width,
                        ))
                    }
                    (Builtin::IntAbs, [Value::Bits(a, width)]) if signed => {
                        let width = *width;
                        let zero = literal(0, width);
                        Ok(Value::Bits(
                            self.define(
                                &sort(width),
                                format!("(ite (bvslt {a} {zero}) (bvneg {a}) {a})"),
                                span,
                            )?,
                            width,
                        ))
                    }
                    (
                        Builtin::IntWrappingAdd | Builtin::IntWrappingSub | Builtin::IntWrappingMul,
                        [Value::Bits(a, width), Value::Bits(b, _)],
                    ) => {
                        let operator = match instance.builtin {
                            Builtin::IntWrappingAdd => BinaryOp::Add,
                            Builtin::IntWrappingSub => BinaryOp::Subtract,
                            _ => BinaryOp::Multiply,
                        };
                        let width = *width;
                        let term =
                            binary_term(operator, width, signed, a, b).expect("integer arithmetic");
                        Ok(Value::Bits(self.bits(term, width, span)?, width))
                    }
                    (Builtin::IntWrappingNeg, [Value::Bits(a, width)]) => {
                        let width = *width;
                        Ok(Value::Bits(
                            self.bits(format!("(bvneg {a})"), width, span)?,
                            width,
                        ))
                    }
                    _ => Err(unsupported(format!("a call of '{name}'"), span)),
                }
            }
            TypedExprKind::Closure(..) | TypedExprKind::Local(_) => {
                Err(unsupported("a closure call", span))
            }
            _ => Err(unsupported("a closure call", span)),
        }
    }
}

/// How a value of a type is represented (C.2).
#[derive(Clone, Debug)]
enum Shape {
    Unit,
    Bool,
    Bits(u16),
    /// A union without payloads, with its number of cases.
    Tag(usize),
    Tuple(Vec<Shape>),
}

/// The constants of `value`, in order: what `get-value` asks for.
pub(crate) fn constants(value: &Value, into: &mut Vec<String>) {
    match value {
        Value::Unit => {}
        Value::Bool(term) | Value::Bits(term, _) => into.push(term.clone()),
        Value::Tuple(values) => values.iter().for_each(|value| constants(value, into)),
        Value::Tracked(inner, _) => constants(inner, into),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_width_shifts_resize_rhs_to_lhs_bitvec_width() {
        let source = "\
def narrow_lhs :: i16u -> i64 -> i16u
fn narrow_lhs x n = x <<< n

def wide_lhs :: i64u -> i8 -> i64u
fn wide_lhs x n = x >>> n
";
        let module = crate::analyze(source).unwrap();
        let narrow = module
            .functions
            .iter()
            .find(|f| f.module == "Main" && f.name == "narrow_lhs")
            .unwrap();
        let mut t1 = Translator::new(&module);
        t1.parameters(narrow).unwrap();
        let out1 = t1.translate(&narrow.body, "true").unwrap();
        assert!(matches!(out1, Value::Bits(_, 16)));
        assert!(
            t1.definitions
                .iter()
                .any(|d| d.contains("((_ extract 15 0) p1)")),
            "{:?}",
            t1.definitions
        );

        let wide = module
            .functions
            .iter()
            .find(|f| f.module == "Main" && f.name == "wide_lhs")
            .unwrap();
        let mut t2 = Translator::new(&module);
        t2.parameters(wide).unwrap();
        let out2 = t2.translate(&wide.body, "true").unwrap();
        assert!(matches!(out2, Value::Bits(_, 64)));
        assert!(
            t2.definitions
                .iter()
                .any(|d| d.contains("((_ zero_extend 56) p1)")),
            "{:?}",
            t2.definitions
        );
    }
}
