//! Stack and static storage for literals and bounded nonescaping strings and closures.
//!
//! A literal bound in this function (or used as a temporary operand) keeps its elements in
//! entry-block allocas; string literals keep their code units in the private constant. Bounded
//! concatenations and closure environments can also use entry-block allocas. Every frame
//! pointer lives only at its static position inside the value that received the literal, or in
//! arguments lent to a borrowing worker during one call, so a run-time address test identifies it
//! exactly even after moves, reassignment, or branch merges.
//! Moving such a value out of its slot copies the stack parts to the heap first.

use super::control::Arms;
use super::*;
use crate::check::{MAX_FRAME_BYTES, MAX_VALUE_BYTES};

const STRING_BUFFER_BYTES: usize = 256;
const MAX_ENVIRONMENT_BYTES: usize = 1024;
const MAX_PROMOTED_ARRAY_BYTES: usize = 1024;
const MAX_PROMOTED_VEC_BYTES: usize = 256;
const MAX_FUNCTION_BUFFER_BYTES: usize = 4096;

#[derive(Clone, Debug)]
pub(super) enum Frame {
    /// Array elements stored in the alloca `buffer`; `elements` is empty when no element owns
    /// nested stack storage, else has length `length` with one candidate list per element. `bytes`
    /// is the size of every alloca here, the extent of its lifetime markers (see `lifetime`).
    Array {
        buffer: String,
        length: usize,
        elements: Vec<Vec<Frame>>,
        bytes: Option<usize>,
    },
    /// PM29 Phase 2: non-escaping constant-capacity `Vec<T>` elements stored in a single
    /// entry-block `alloca [capacity x T], align 16` (`capacity * stride <= 256 B`). Elements are
    /// always heap-owned when pushed/stored so no nested stack element frames exist.
    Vec {
        buffer: String,
        capacity: usize,
        bytes: Option<usize>,
    },
    /// The storage of a list literal in the alloca `storage`; see `list_stack_storage`.
    List {
        storage: String,
        elements: Vec<Vec<Frame>>,
        bytes: Option<usize>,
    },
    /// String code units that stay in the literal constant `data`; `word` is the length word of
    /// the string that holds them.
    String { data: String, word: u64 },
    /// A concatenation buffer and a closure environment have no lifetime markers: an alloca that
    /// has them keeps LLVM's inliner from adding its own around the whole body of an inlined
    /// function, and these two are released on paths that carry no `end` (PM09, `docs/benchmarks.md`).
    Buffer { buffer: String },
    Environment {
        environment: String,
        ty: String,
        function: usize,
        count: usize,
    },
    /// GB91 Rule 2: captures of a caller-allocated closure environment whose `drop_runs_code`
    /// ownership transferred into this specialized worker.
    OwnedCaptures {
        function: usize,
        count: usize,
        captures: Vec<usize>,
    },
    /// Elements `0..count` of a heap array literal whose evaluation jumped out before finishing.
    ArrayPrefix { data: String, count: usize },
    /// Elements `0..count` of a heap list literal chunk whose evaluation jumped out before finishing.
    ListPrefix { chunk: String, count: usize },
    /// Record or tuple fields with stack parts, by field index.
    Aggregate(BTreeMap<usize, Vec<Frame>>),
}

pub(super) fn append_literal(left: &mut StringLiteral, right: StringLiteral) {
    match (left, right) {
        (StringLiteral::Utf16(left), StringLiteral::Utf16(right)) => left.extend(right),
        (StringLiteral::Utf8(left), StringLiteral::Utf8(right)) => left.push_str(&right),
        _ => unreachable!("string concatenation has one encoding"),
    }
}

pub(super) fn integer_to_string<'a>(
    expression: &'a TypedExpr,
    module: &CheckedModule,
) -> Option<(&'a TypedExpr, u16, bool)> {
    let TypedExprKind::Call(callee, arguments) = &expression.kind else {
        return None;
    };
    let callee = if let TypedExprKind::Function(FunctionRef::User(id)) = &callee.kind
        && module.functions[*id].module == "$builtin"
        && let TypedExprKind::Call(inner, _) = &module.functions[*id].body.kind
    {
        inner.as_ref()
    } else {
        callee.as_ref()
    };
    if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
        && instance.builtin == Builtin::ToString
        && let [Type::Integer(bits, signed)] = instance.types.as_slice()
        && *bits <= 64
        && let [value] = arguments.as_slice()
    {
        Some((value, *bits, *signed))
    } else {
        None
    }
}

pub(super) fn owned_string_identity<'a>(
    expression: &'a TypedExpr,
    module: &CheckedModule,
) -> Option<&'a TypedExpr> {
    let TypedExprKind::Call(callee, arguments) = &expression.kind else {
        return None;
    };
    let callee = if let TypedExprKind::Function(FunctionRef::User(id)) = &callee.kind
        && module.functions[*id].module == "$builtin"
        && let TypedExprKind::Call(inner, _) = &module.functions[*id].body.kind
    {
        inner.as_ref()
    } else {
        callee.as_ref()
    };
    if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
        && instance.builtin == Builtin::ToString
        && instance.types.as_slice() == [Type::String]
        && let [value] = arguments.as_slice()
    {
        Some(value)
    } else {
        None
    }
}

pub(super) fn literal_concat(
    expression: &TypedExpr,
    module: &CheckedModule,
) -> Option<StringLiteral> {
    let mut pending = vec![expression];
    let mut text = match expression.ty {
        Type::String => StringLiteral::Utf16(Vec::new()),
        Type::Utf8String => StringLiteral::Utf8(String::new()),
        _ => return None,
    };
    while let Some(expression) = pending.pop() {
        if let Some(value) = owned_string_identity(expression, module) {
            pending.push(value);
            continue;
        }
        match &expression.kind {
            TypedExprKind::String(value) => append_literal(&mut text, value.clone()),
            TypedExprKind::Binary(BinaryOp::Add, left, right) => {
                pending.push(right);
                pending.push(left);
            }
            _ => return None,
        }
    }
    Some(text)
}

/// Conservative stack bytes of one value, matching the documented value-layout rule.
pub(super) fn stack_size(ty: &Type, module: &CheckedModule) -> usize {
    if matches!(ty, Type::Union(..)) && module.types().recursive(ty) {
        return 8;
    }
    let fields = |types: &mut dyn Iterator<Item = &Type>| {
        types.fold(0usize, |total, ty| {
            total.saturating_add(stack_size(ty, module).next_multiple_of(16))
        })
    };
    // A Drop record or union also stores its live flag.
    let flag = if drop_flag(ty, module).is_some() {
        16
    } else {
        0
    };
    match ty {
        Type::Reference(..) if ty.is_descriptor_ref() => 16,
        Type::Record(id, _) if module.records[*id].packed.is_some() => module.records[*id]
            .packed
            .as_ref()
            .unwrap()
            .backing
            .bytes()
            .max(8),
        Type::Record(id, arguments) => {
            fields(&mut module.types().record_fields(*id, arguments).iter()).saturating_add(flag)
        }
        Type::Tuple(elements) => fields(&mut elements.iter()),
        // Inline elements at their own stride, as in `Layouts::size` (A16, A45).
        Type::FixedArray(element, _) => {
            let elem_bytes = crate::check::const_type_expr::fixed_scalar_stride(element)
                .unwrap_or_else(|| stack_size(element, module));
            elem_bytes.saturating_mul(fixed_length(ty))
        }
        Type::Union(id, arguments) => {
            let payload = module
                .types()
                .union_payloads(*id, arguments)
                .iter()
                .flatten()
                .map(|ty| stack_size(ty, module))
                .max();
            match (payload, flag) {
                (None, 0) => 8,
                (payload, _) => 16usize
                    .saturating_add(payload.unwrap_or(0).next_multiple_of(16))
                    .saturating_add(flag),
            }
        }
        Type::Simd(vector) => vector.bytes().max(16),
        Type::Rational(128) => 32,
        Type::Integer(128, _)
        | Type::Binary(128)
        | Type::Decimal(128)
        | Type::FixedPoint(128, _)
        | Type::Rational(64)
        | Type::String
        | Type::Utf8String
        | Type::Array(_)
        | Type::List(_)
        | Type::Dyn(_) => 16,
        Type::Function(..) | Type::Once(_) | Type::Vec(_) => 32,
        _ => 8,
    }
}

/// Stack bytes that `frame_value` would reserve for the literal tree of `expression`. A list counts
/// a node of 16 bytes and its element for each element, as it did before a list became chunks. The
/// chunk is a 24-byte header and the elements, which is below this estimate, except for a literal
/// of one element whose size is a multiple of 16 (above it by at most 16 bytes).
pub(crate) fn frame_bytes(expression: &TypedExpr, module: &CheckedModule) -> usize {
    let sum = |values: &mut dyn Iterator<Item = &TypedExpr>| {
        values.fold(0usize, |total, value| {
            total.saturating_add(frame_bytes(value, module))
        })
    };
    match (&expression.kind, &expression.ty) {
        (TypedExprKind::Array(elements), Type::Array(element)) => elements
            .len()
            .saturating_mul(stack_size(element, module))
            .saturating_add(sum(&mut elements.iter())),
        (TypedExprKind::List(elements), Type::List(element)) => elements
            .len()
            .saturating_mul(16 + stack_size(element, module).next_multiple_of(16))
            .saturating_add(sum(&mut elements.iter())),
        (TypedExprKind::Record(fields), _) => sum(&mut fields.iter().map(|(_, value)| value)),
        (TypedExprKind::Tuple(elements), _) => sum(&mut elements.iter()),
        (
            TypedExprKind::If {
                then_branch,
                else_branch,
                ..
            },
            _,
        ) => sum(&mut [then_branch.as_ref(), else_branch.as_ref()].into_iter()),
        (TypedExprKind::Block { result, .. }, _) => frame_bytes(result, module),
        (TypedExprKind::Match(m), _) => sum(&mut m.arms.iter().map(|arm| &arm.body)),
        _ => 0,
    }
}

impl FunctionEmitter<'_, '_> {
    /// The stack bytes that this function may still reserve: the string buffers and closure
    /// environments (`reserve_buffer`) and the literals (`frame_value`) share `MAX_FRAME_BYTES`.
    fn frame_bytes_left(&self) -> usize {
        MAX_FRAME_BYTES
            .saturating_sub(self.frame_bytes_used)
            .saturating_sub(self.buffer_bytes)
    }

    /// Evaluates a value that stays in this frame: a binding's initializer or a temporary operand.
    /// A literal tree above the value-layout limit, or one that the function has no room left for
    /// in its frame, keeps the heap path to bound stack use.
    pub(super) fn frame_value(&mut self, expression: &TypedExpr) -> (String, Vec<Frame>) {
        if self.reserve_frame(expression) {
            self.frame_inner(expression)
        } else {
            (self.expression(expression), Vec::new())
        }
    }

    /// Takes the stack bytes for the literals in the value of `expression`, if there is room for them.
    pub(super) fn reserve_frame(&mut self, expression: &TypedExpr) -> bool {
        let bytes = frame_bytes(expression, self.module);
        let fits = bytes <= MAX_VALUE_BYTES && bytes <= self.frame_bytes_left();
        if fits {
            self.frame_bytes_used += bytes;
        }
        fits
    }

    pub(super) fn frame_inner(&mut self, expression: &TypedExpr) -> (String, Vec<Frame>) {
        let previous = std::mem::replace(&mut self.current_span, expression.span);
        let base = self.temporaries.len();
        let (value, frames) = self.emit_frame_inner(expression);
        self.temporaries.truncate(base);
        self.remember_temporary(&expression.ty, &value, &frames);
        self.current_span = previous;
        (value, frames)
    }

    fn emit_frame_inner(&mut self, expression: &TypedExpr) -> (String, Vec<Frame>) {
        if let TypedExprKind::Cast(value) = &expression.kind
            && expression.ty.function_purity().is_some()
        {
            return self.frame_inner(value);
        }
        if let Some(value) = owned_string_identity(expression, self.module) {
            return self.take_operand(value);
        }
        if expression.ty == Type::String
            && self.globals.strings == strings::StringForm::Compact
            && let Some((arg, bits, signed)) = integer_to_string(expression, self.module)
            && self.reserve_buffer(40)
        {
            // PM16: format non-escaping `to_string <int>` (up to 20 digits) into a stack buffer
            // so short-lived format+parse loops (e.g. `cpp/format_parse` with 19-20 digit u64)
            // perform zero heap allocations. Escaping branches promote via `heap_copy` -> SSO/heap.
            let raw = self.expression(arg);
            let wide = if bits == 64 {
                raw
            } else {
                let ext = if signed { "sext" } else { "zext" };
                self.value(format!("{ext} i{bits} {raw} to i64"))
            };
            let buffer = self.fresh();
            self.allocas
                .push(format!("{buffer} = alloca [40 x i8], align 16"));
            let end = self.value(format!("getelementptr inbounds i8, ptr {buffer}, i64 40"));
            let count = self.value(format!(
                "call i32 @tz.integer.format(ptr {end}, i64 {wide}, i1 {signed})"
            ));
            let length = self.value(format!("zext i32 {count} to i64"));
            let offset = self.value(format!("sub i64 40, {length}"));
            let text = self.value(format!(
                "getelementptr inbounds i8, ptr {buffer}, i64 {offset}"
            ));
            self.vector_copy_slots(&Type::Integer(8, false), &buffer, &text, &length, false);
            let word = self.value(format!("or i64 {length}, {}", strings::LATIN1));
            let first = self.value(format!(
                "insertvalue %tz.string zeroinitializer, ptr {buffer}, 0"
            ));
            let value = self.value(format!("insertvalue %tz.string {first}, i64 {word}, 1"));
            self.mark_unowned_ssa(&value);
            return (value, vec![Frame::Buffer { buffer }]);
        }
        if matches!(expression.kind, TypedExprKind::Binary(BinaryOp::Add, ..))
            && expression.ty.is_string()
        {
            if let Some(text) = literal_concat(expression, self.module) {
                return self.frame_inner(&TypedExpr {
                    kind: TypedExprKind::String(text),
                    ty: expression.ty.clone(),
                    span: expression.span,
                });
            }
            if self.reserve_buffer(STRING_BUFFER_BYTES) {
                let TypedExprKind::Binary(_, left, right) = &expression.kind else {
                    unreachable!()
                };
                return self.frame_concat(left, right);
            }
        }
        let closure_captures = match &expression.kind {
            TypedExprKind::Closure(id, captures) => Some((*id, captures.as_slice())),
            TypedExprKind::Call(callee, captures)
                if matches!(callee.kind, TypedExprKind::Function(FunctionRef::User(id))
                    if captures.len() < self.module.functions[id].parameters.len()) =>
            {
                let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind else {
                    unreachable!()
                };
                Some((id, captures.as_slice()))
            }
            _ => None,
        };
        if let Some((id, captures)) = closure_captures {
            if matches!(expression.ty, Type::Function(..))
                && !captures.is_empty()
                && !immediate_capture(&self.module.functions[id], captures.len(), self.globals)
            {
                let bytes = self.module.functions[id].signature.parameters[..captures.len()]
                    .iter()
                    .map(|ty| storage_layout(ty, self.module).0.next_multiple_of(16))
                    .sum::<usize>();
                if bytes <= MAX_ENVIRONMENT_BYTES && self.reserve_buffer(bytes) {
                    return self.frame_closure(id, captures, expression.span);
                }
            }
        }
        if let Some(promoted) = self.promoted_array(expression)
            && let Some(result) = self.frame_promoted_array(expression, promoted)
        {
            return result;
        }
        if let Some(max_pushes) = self.vec_max_pushes
            && let Some(promoted) = self.promoted_vec(expression, max_pushes)
            && let Some(result) = self.frame_promoted_vec(expression, promoted)
        {
            return result;
        }
        match &expression.kind {
            TypedExprKind::Array(elements) if !elements.is_empty() => {
                self.frame_array(expression, elements)
            }
            TypedExprKind::List(elements) if !elements.is_empty() => {
                self.frame_list(expression, elements)
            }
            TypedExprKind::String(text) if !text.is_empty() => {
                let (data, word) = self.string_literal(text);
                let ty = self.ty(&expression.ty);
                let value = self.value(format!("insertvalue {ty} zeroinitializer, ptr {data}, 0"));
                let value = self.value(format!("insertvalue {ty} {value}, i64 {word}, 1"));
                self.mark_unowned_ssa(&value);
                (value, vec![Frame::String { data, word }])
            }
            TypedExprKind::ByteString(bytes) if !bytes.is_empty() => {
                let data = self.byte_string_constant(bytes);
                let word = bytes.len() as u64;
                let value = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
                ));
                let value = self.value(format!("insertvalue %tz.array {value}, i64 {word}, 1"));
                self.mark_unowned_ssa(&value);
                (value, vec![Frame::String { data, word }])
            }
            TypedExprKind::Record(_) if self.packed_layout(&expression.ty).is_some() => {
                (self.expression(expression), Vec::new())
            }
            TypedExprKind::Record(fields) => {
                let fields: Vec<_> = fields
                    .iter()
                    .map(|(index, value)| (*index, value))
                    .collect();
                self.frame_aggregate(&expression.ty, &fields)
            }
            TypedExprKind::Tuple(elements) => {
                let elements: Vec<_> = elements.iter().enumerate().collect();
                self.frame_aggregate(&expression.ty, &elements)
            }
            TypedExprKind::If { .. } | TypedExprKind::Match(_)
                if self.stays_in_slot(&expression.ty) =>
            {
                let (slot, frames) = self.meet_in_slot(expression, true, None);
                let value = self.value(format!("load {}, ptr {slot}", self.ty(&expression.ty)));
                (value, frames)
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let [
                    ((then_value, mut frames), then_end),
                    ((else_value, else_frames), else_end),
                ] = self.meet_branches(condition, then_branch, else_branch, |this, branch| {
                    this.unmarked_frames += 1;
                    let value = this.frame_inner(branch);
                    this.unmarked_frames -= 1;
                    value
                });
                frames.extend(else_frames);
                let value = self.value(format!(
                    "phi {} [ {then_value}, %{then_end} ], [ {else_value}, %{else_end} ]",
                    self.ty(&expression.ty),
                ));
                (value, frames)
            }
            TypedExprKind::Block { bindings, result } => {
                self.scopes.push(Vec::new());
                let created_virtual = self.bind_with_next(bindings, Some(result));
                let (value, frames) = self.frame_inner(result);
                for id in created_virtual {
                    self.virtual_concats.remove(&id);
                }
                let scope = self.scopes.pop().unwrap();
                self.drop_scope(&scope);
                (value, frames)
            }
            TypedExprKind::Match(m) => {
                let mut frames = Vec::new();
                let value = self.match_expression(
                    &m.local,
                    &m.value,
                    &m.arms,
                    &expression.ty,
                    Arms::Meet(Some(&mut frames)),
                );
                (value, frames)
            }
            _ => (self.expression(expression), Vec::new()),
        }
    }

    fn reserve_buffer(&mut self, bytes: usize) -> bool {
        if self.heap_initializer
            || self.function.is_once
            || self
                .globals
                .recursive_functions
                .get(self.function_id)
                .copied()
                .unwrap_or(true)
            || self.buffer_bytes.saturating_add(bytes) > MAX_FUNCTION_BUFFER_BYTES
            || bytes > self.frame_bytes_left()
        {
            return false;
        }
        self.buffer_bytes += bytes;
        true
    }

    /// Reserves stack buffer budget for a PM12 constant-length promoted array on all hosts and
    /// WebAssembly (sharing `MAX_FUNCTION_BUFFER_BYTES` and `MAX_FRAME_BYTES` with `reserve_buffer`).
    fn reserve_array_buffer(&mut self, bytes: usize) -> bool {
        if self.array_heap_initializer
            || self.function.is_once
            || self
                .globals
                .recursive_functions
                .get(self.function_id)
                .copied()
                .unwrap_or(true)
            || self.buffer_bytes.saturating_add(bytes) > MAX_FUNCTION_BUFFER_BYTES
            || bytes > self.frame_bytes_left()
        {
            return false;
        }
        self.buffer_bytes += bytes;
        true
    }

    /// Reserves stack buffer budget for a PM29 Phase 2 non-escaping constant-capacity `Vec<T>`
    /// (single entry-block `alloca`, capped at `MAX_PROMOTED_VEC_BYTES` = 256 B).
    fn reserve_vec_buffer(&mut self, bytes: usize) -> bool {
        if self.function.is_once
            || self
                .globals
                .recursive_functions
                .get(self.function_id)
                .copied()
                .unwrap_or(true)
            || self.buffer_bytes.saturating_add(bytes) > MAX_FUNCTION_BUFFER_BYTES
            || bytes > self.frame_bytes_left()
        {
            return false;
        }
        self.buffer_bytes += bytes;
        true
    }

    fn constant_array_length(&self, expression: &TypedExpr) -> Option<usize> {
        self.constant_i64_inner(expression, 0)
            .and_then(|value| usize::try_from(value).ok())
    }

    fn constant_i64_inner(&self, expression: &TypedExpr, depth: usize) -> Option<i64> {
        if depth > 16 || expression.ty != Type::I64 {
            return None;
        }
        match &expression.kind {
            TypedExprKind::Int(value) => i64::try_from(*value).ok(),
            TypedExprKind::Block { bindings, result } if bindings.is_empty() => {
                self.constant_i64_inner(result, depth + 1)
            }
            TypedExprKind::Call(callee, arguments) if arguments.is_empty() => {
                let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind else {
                    return None;
                };
                let function = self.module.functions.get(id)?;
                function
                    .parameters
                    .is_empty()
                    .then(|| self.constant_i64_inner(&function.body, depth + 1))
                    .flatten()
            }
            TypedExprKind::Binary(op, left, right) => {
                let l = self.constant_i64_inner(left, depth + 1)?;
                let r = self.constant_i64_inner(right, depth + 1)?;
                match op {
                    BinaryOp::Add => l.checked_add(r),
                    BinaryOp::Subtract => l.checked_sub(r),
                    BinaryOp::Multiply => l.checked_mul(r),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn promoted_array<'e>(&self, expression: &'e TypedExpr) -> Option<PromotedArray<'e>> {
        if !matches!(expression.ty, Type::Array(_)) {
            return None;
        }
        let std_array = |id: usize| -> Option<&str> {
            let function = self.module.functions.get(id)?;
            if function.module != "Array" || function.origin.module != ModuleOrigin::Std {
                return None;
            }
            Some(
                function
                    .name
                    .split(".$mono.")
                    .next()
                    .unwrap_or(&function.name),
            )
        };
        match &expression.kind {
            TypedExprKind::NewArray(length, initializer) => Some(PromotedArray::Init {
                count: self.constant_array_length(length)?,
                initializer,
            }),
            TypedExprKind::Call(callee, arguments) => {
                let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind else {
                    return None;
                };
                match (std_array(id)?, arguments.as_slice()) {
                    ("zero_create", [count]) => Some(PromotedArray::ZeroCreate {
                        count: self.constant_array_length(count)?,
                        wrapper_id: id,
                    }),
                    ("create" | "replicate", [count, value]) => Some(PromotedArray::Fill {
                        count: self.constant_array_length(count)?,
                        value,
                    }),
                    ("init", [count, initializer]) => Some(PromotedArray::Init {
                        count: self.constant_array_length(count)?,
                        initializer,
                    }),
                    _ => None,
                }
            }
            TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => match &callee.kind {
                TypedExprKind::Function(FunctionRef::User(id))
                    if std_array(*id) == Some("zero_create") =>
                {
                    Some(PromotedArray::ZeroCreate {
                        count: self.constant_array_length(argument)?,
                        wrapper_id: *id,
                    })
                }
                TypedExprKind::Call(inner, partial)
                    if matches!(inner.kind, TypedExprKind::Function(FunctionRef::User(_)))
                        && partial.len() == 1 =>
                {
                    let TypedExprKind::Function(FunctionRef::User(id)) = inner.kind else {
                        unreachable!()
                    };
                    let count = self.constant_array_length(&partial[0])?;
                    match std_array(id)? {
                        "create" | "replicate" => Some(PromotedArray::Fill {
                            count,
                            value: argument,
                        }),
                        "init" => Some(PromotedArray::Init {
                            count,
                            initializer: argument,
                        }),
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn promoted_vec<'e>(
        &self,
        expression: &'e TypedExpr,
        max_pushes: usize,
    ) -> Option<PromotedVec<'e>> {
        if !matches!(expression.ty, Type::Vec(_)) {
            return None;
        }
        let (builtin, arg) = match &expression.kind {
            TypedExprKind::Call(callee, arguments) if arguments.len() == 1 => (
                crate::kg::sites::called_builtin(self.module, callee)?,
                &arguments[0],
            ),
            TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => (
                crate::kg::sites::called_builtin(self.module, callee)?,
                argument.as_ref(),
            ),
            _ => return None,
        };
        match builtin {
            Builtin::VecWithCapacity => {
                let capacity = self.constant_array_length(arg)?;
                (capacity > 0 && max_pushes <= capacity).then_some(PromotedVec::WithCap(capacity))
            }
            Builtin::VecOfArray if max_pushes == 0 => {
                if let TypedExprKind::Array(elements) = &arg.kind {
                    return (!elements.is_empty()).then_some(PromotedVec::OfLiteral(elements));
                }
                self.promoted_array(arg).and_then(|promoted| {
                    let count = match promoted {
                        PromotedArray::Init { count, .. }
                        | PromotedArray::ZeroCreate { count, .. }
                        | PromotedArray::Fill { count, .. } => count,
                    };
                    (count > 0).then_some(PromotedVec::OfArray(promoted))
                })
            }
            _ => None,
        }
    }

    fn frame_promoted_vec(
        &mut self,
        expression: &TypedExpr,
        promoted: PromotedVec<'_>,
    ) -> Option<(String, Vec<Frame>)> {
        if self.function.is_once
            || self
                .globals
                .recursive_functions
                .get(self.function_id)
                .copied()
                .unwrap_or(true)
        {
            return None;
        }
        let Type::Vec(element) = &expression.ty else {
            unreachable!()
        };
        let count = match promoted {
            PromotedVec::WithCap(capacity) => capacity,
            PromotedVec::OfLiteral(elements) => elements.len(),
            PromotedVec::OfArray(
                PromotedArray::Init { count, .. }
                | PromotedArray::ZeroCreate { count, .. }
                | PromotedArray::Fill { count, .. },
            ) => count,
        };
        if count == 0 {
            return None;
        }
        let (elem_size, elem_align) = storage_layout(element, self.module);
        let stride = elem_size.next_multiple_of(elem_align.max(1));
        let payload_bytes = count.checked_mul(stride)?;
        if payload_bytes > MAX_PROMOTED_VEC_BYTES {
            return None;
        }
        let zero_init_lambda = match promoted {
            PromotedVec::OfArray(PromotedArray::ZeroCreate { wrapper_id, .. })
                if !is_zero_bit_default(element) =>
            {
                let TypedExprKind::NewArray(_, init) = &self.module.functions[wrapper_id].body.kind
                else {
                    return None;
                };
                let TypedExprKind::Closure(lambda_id, captures) = &init.kind else {
                    return None;
                };
                if !captures.is_empty() {
                    return None;
                }
                Some(*lambda_id)
            }
            _ => None,
        };
        if !self.reserve_vec_buffer(payload_bytes.saturating_add(16)) {
            return None;
        }
        let ty = self.ty(element);
        let buffer = self.fresh();
        self.allocas
            .push(format!("{buffer} = alloca [{count} x {ty}], align 16"));
        let bytes = self.slots_bytes((0, 1), element, count);
        let count_text = count.to_string();
        let initial_len = match promoted {
            PromotedVec::WithCap(_) => {
                self.lifetime(true, &buffer, bytes);
                0
            }
            PromotedVec::OfLiteral(elements) => {
                self.lifetime(true, &buffer, bytes);
                for (index, item) in elements.iter().enumerate() {
                    let evaluated = self.expression(item);
                    let pointer = self.element_pointer(element, &buffer, &index.to_string());
                    self.instruction(format!("store {ty} {evaluated}, ptr {pointer}"));
                }
                elements.len()
            }
            PromotedVec::OfArray(PromotedArray::ZeroCreate { .. }) => {
                self.lifetime(true, &buffer, bytes);
                if let Some(lambda_id) = zero_init_lambda {
                    let symbol = format!("@tz.fn.{}", self.globals.function_name(lambda_id));
                    self.array_loop(&count_text, |emitter, index| {
                        let value = emitter.emit_fastcc_call(
                            lambda_id,
                            0,
                            &symbol,
                            &[format!("i64 {index}")],
                            None,
                        );
                        let pointer = emitter.element_pointer(element, &buffer, index);
                        emitter.instruction(format!("store {ty} {value}, ptr {pointer}"));
                    });
                } else {
                    let byte_len = self.value(format!(
                        "mul i64 {count}, ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64)"
                    ));
                    self.memset_bytes(&buffer, "0", &byte_len);
                }
                count
            }
            PromotedVec::OfArray(PromotedArray::Fill { value, .. }) => {
                let evaluated = self.expression(value);
                self.lifetime(true, &buffer, bytes);
                if element.needs_drop(&self.module.types()) {
                    self.array_loop(&count_text, |emitter, index| {
                        let cloned = emitter.clone_value(element, &evaluated);
                        let pointer = emitter.element_pointer(element, &buffer, index);
                        emitter.instruction(format!("store {ty} {cloned}, ptr {pointer}"));
                    });
                    self.drop_value(element, &evaluated);
                } else {
                    self.fill_slots(element, &buffer, &evaluated, &count_text);
                }
                count
            }
            PromotedVec::OfArray(PromotedArray::Init { initializer, .. }) => {
                let direct = self.prepare_known_call(initializer, 1);
                let dynamic = direct.is_none().then(|| self.take_operand(initializer));
                self.lifetime(true, &buffer, bytes);
                self.array_loop(&count_text, |emitter, index| {
                    let value = if let Some(call) = &direct {
                        emitter.emit_borrowed_call(call, &[index.to_owned()])
                    } else {
                        let (callee, _) = dynamic.as_ref().unwrap();
                        emitter
                            .apply_value(callee, &initializer.ty, Some((&Type::I64, index)), true)
                            .0
                    };
                    let pointer = emitter.element_pointer(element, &buffer, index);
                    emitter.instruction(format!("store {ty} {value}, ptr {pointer}"));
                });
                if let Some(call) = &direct {
                    self.finish_borrowed_call(call);
                } else if let Some((callee, frames)) = &dynamic {
                    self.drop_framed(&initializer.ty, callee, frames);
                }
                count
            }
        };
        let vector = self.make_vector(&buffer, &initial_len.to_string(), &count_text);
        if !element.needs_drop(&self.module.types()) {
            self.mark_unowned_ssa(&vector);
        }
        Some((
            vector,
            vec![Frame::Vec {
                buffer,
                capacity: count,
                bytes,
            }],
        ))
    }

    fn frame_promoted_array(
        &mut self,
        expression: &TypedExpr,
        promoted: PromotedArray<'_>,
    ) -> Option<(String, Vec<Frame>)> {
        if self.array_heap_initializer
            || self.function.is_once
            || self
                .globals
                .recursive_functions
                .get(self.function_id)
                .copied()
                .unwrap_or(true)
        {
            return None;
        }
        let Type::Array(element) = &expression.ty else {
            unreachable!()
        };
        let count = match promoted {
            PromotedArray::Init { count, .. }
            | PromotedArray::ZeroCreate { count, .. }
            | PromotedArray::Fill { count, .. } => count,
        };
        if count == 0 {
            match promoted {
                PromotedArray::ZeroCreate { .. } => {}
                PromotedArray::Fill { value, .. } => {
                    let evaluated = self.expression(value);
                    self.drop_value(element, &evaluated);
                }
                PromotedArray::Init { initializer, .. } => {
                    if let Some(call) = self.prepare_known_call(initializer, 1) {
                        self.finish_borrowed_call(&call);
                    } else {
                        let (callee, frames) = self.take_operand(initializer);
                        self.drop_framed(&initializer.ty, &callee, &frames);
                    }
                }
            }
            return Some(("zeroinitializer".to_owned(), Vec::new()));
        }
        let (elem_size, elem_align) = storage_layout(element, self.module);
        let stride = elem_size.next_multiple_of(elem_align.max(1));
        let total_bytes = count
            .checked_mul(stride)
            .and_then(|bytes| bytes.checked_add(16))?;
        if total_bytes > MAX_PROMOTED_ARRAY_BYTES {
            return None;
        }
        // For non-zero-bit `Default` types in `Array.zero_create`, verify the wrapper carries a
        // zero-capture initializer lambda before consuming buffer budget.
        let zero_init_lambda = match promoted {
            PromotedArray::ZeroCreate { wrapper_id, .. } if !is_zero_bit_default(element) => {
                let TypedExprKind::NewArray(_, init) = &self.module.functions[wrapper_id].body.kind
                else {
                    return None;
                };
                let TypedExprKind::Closure(lambda_id, captures) = &init.kind else {
                    return None;
                };
                if !captures.is_empty() {
                    return None;
                }
                Some(*lambda_id)
            }
            _ => None,
        };
        if !self.reserve_array_buffer(total_bytes) {
            return None;
        }
        let ty = self.ty(element);
        let buffer = self.fresh();
        self.allocas
            .push(format!("{buffer} = alloca [{count} x {ty}], align 16"));
        let bytes = self.slots_bytes((0, 1), element, count);
        let count_text = count.to_string();
        match promoted {
            PromotedArray::ZeroCreate { .. } => {
                self.lifetime(true, &buffer, bytes);
                if let Some(lambda_id) = zero_init_lambda {
                    let symbol = format!("@tz.fn.{}", self.globals.function_name(lambda_id));
                    self.array_loop(&count_text, |emitter, index| {
                        let value = emitter.emit_fastcc_call(
                            lambda_id,
                            0,
                            &symbol,
                            &[format!("i64 {index}")],
                            None,
                        );
                        let pointer = emitter.element_pointer(element, &buffer, index);
                        emitter.instruction(format!("store {ty} {value}, ptr {pointer}"));
                    });
                } else {
                    let byte_len = self.value(format!(
                        "mul i64 {count}, ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64)"
                    ));
                    self.memset_bytes(&buffer, "0", &byte_len);
                }
            }
            PromotedArray::Fill { value, .. } => {
                let evaluated = self.expression(value);
                self.lifetime(true, &buffer, bytes);
                if element.needs_drop(&self.module.types()) {
                    self.array_loop(&count_text, |emitter, index| {
                        let cloned = emitter.clone_value(element, &evaluated);
                        let pointer = emitter.element_pointer(element, &buffer, index);
                        emitter.instruction(format!("store {ty} {cloned}, ptr {pointer}"));
                    });
                    self.drop_value(element, &evaluated);
                } else {
                    self.fill_slots(element, &buffer, &evaluated, &count_text);
                }
            }
            PromotedArray::Init { initializer, .. } => {
                let direct = self.prepare_known_call(initializer, 1);
                let dynamic = direct.is_none().then(|| self.take_operand(initializer));
                self.lifetime(true, &buffer, bytes);
                self.array_loop(&count_text, |emitter, index| {
                    let value = if let Some(call) = &direct {
                        emitter.emit_borrowed_call(call, &[index.to_owned()])
                    } else {
                        let (callee, _) = dynamic.as_ref().unwrap();
                        emitter
                            .apply_value(callee, &initializer.ty, Some((&Type::I64, index)), true)
                            .0
                    };
                    let pointer = emitter.element_pointer(element, &buffer, index);
                    emitter.instruction(format!("store {ty} {value}, ptr {pointer}"));
                });
                if let Some(call) = &direct {
                    self.finish_borrowed_call(call);
                } else if let Some((callee, frames)) = &dynamic {
                    self.drop_framed(&initializer.ty, callee, frames);
                }
            }
        }
        let array = self.value(format!(
            "insertvalue %tz.array zeroinitializer, ptr {buffer}, 0"
        ));
        let array = self.value(format!("insertvalue %tz.array {array}, i64 {count}, 1"));
        if !element.needs_drop(&self.module.types()) {
            self.mark_unowned_ssa(&array);
        }
        Some((
            array,
            vec![Frame::Array {
                buffer,
                length: count,
                elements: Vec::new(),
                bytes,
            }],
        ))
    }

    /// `layout_bound` for the target: 32-bit pointers on wasm32, the 64-bit layout everywhere else
    /// (native code assumes 64-bit pointers).
    fn target_layout(&self, ty: &Type) -> (usize, usize) {
        layout_bound(ty, self.module, self.globals.wasm && !self.globals.memory64)
    }

    /// Whether every LLVM that builds this code gives a structure that holds `ty` the size that
    /// `target_layout` works out, so that a marker can carry the exact size of the alloca. Not for a
    /// 128-bit number, which x86-64 LLVM before 18 aligns to 8 instead of 16, nor for a SIMD
    /// vector: `layout_bound` gives a vector the portable alignment of at most 8 where wasm32
    /// aligns a 16-byte vector to 16, and a target aligns a wider vector by its own rules.
    fn layout_is_settled(&self, ty: &Type) -> bool {
        !self.module.types().reaches(ty, |ty| {
            matches!(
                ty,
                Type::Integer(128, _)
                    | Type::Decimal(128)
                    | Type::FixedPoint(128, _)
                    | Type::Rational(_)
                    | Type::Binary(128)
                    | Type::Simd(_)
            )
        })
    }

    /// The size of an alloca that holds a header, `(bytes, alignment)`, and `count` slots of
    /// `element` after it, aligned like their type, or `None` if that size is not settled, or if
    /// the frame must not have markers.
    ///
    /// A frame test compares a value's address with the addresses of the frames that it may
    /// hold, and LLVM may give two allocas whose lifetimes do not overlap the same stack slot. So
    /// two frames that one value may hold (the arms of an `if` or a `match`) have no markers
    /// (`unmarked_frames`): after the merge the test of the first would also pass for a value in
    /// the second, and the code that the test guards would read the wrong frame.
    pub(super) fn slots_bytes(
        &self,
        header: (usize, usize),
        element: &Type,
        count: usize,
    ) -> Option<usize> {
        (self.unmarked_frames == 0 && self.layout_is_settled(element)).then(|| {
            let (size, align) = self.target_layout(element);
            header
                .0
                .next_multiple_of(align)
                .saturating_add(count.saturating_mul(size))
                .next_multiple_of(align.max(header.1))
        })
    }

    fn frame_concat(&mut self, left: &TypedExpr, right: &TypedExpr) -> (String, Vec<Frame>) {
        let buffer = self.fresh();
        self.allocas.push(format!(
            "{buffer} = alloca [{STRING_BUFFER_BYTES} x i8], align 16"
        ));
        let left_borrowed = matches!(left.kind, TypedExprKind::ReferenceOperand(_));
        let right_borrowed = matches!(right.kind, TypedExprKind::ReferenceOperand(_));
        let (lhs, left_frames) = if left_borrowed {
            self.read_operand(left)
        } else {
            self.take_operand(left)
        };
        let (rhs, right_frames) = if right_borrowed {
            self.read_operand(right)
        } else {
            self.take_operand(right)
        };
        let ty = self.ty(&left.ty);
        let capacity = if left.ty == Type::String {
            STRING_BUFFER_BYTES / 2
        } else {
            STRING_BUFFER_BYTES
        };
        let value = self.value(format!(
            "call {ty} @{}.concat_into(ptr {buffer}, i64 {capacity}, {ty} {lhs}, {ty} {rhs})",
            &ty[1..],
        ));
        if left_borrowed {
            self.release_operand(left, &lhs, &left_frames);
        } else {
            self.drop_framed(&left.ty, &lhs, &left_frames);
        }
        if right_borrowed {
            self.release_operand(right, &rhs, &right_frames);
        } else {
            self.drop_framed(&right.ty, &rhs, &right_frames);
        }
        (value, vec![Frame::Buffer { buffer }])
    }

    pub(super) fn concat_length(&mut self, left: &TypedExpr, right: &TypedExpr) -> String {
        let mut left_source = left;
        while let Some(value) = owned_string_identity(left_source, self.module) {
            left_source = value;
        }
        let (a, left_drop) = if let TypedExprKind::Binary(BinaryOp::Add, l1, l2) = &left_source.kind
        {
            let previous = std::mem::replace(&mut self.current_span, left_source.span);
            let len = self.concat_length(l1, l2);
            self.current_span = previous;
            (len, None)
        } else {
            let left_borrowed = matches!(left.kind, TypedExprKind::ReferenceOperand(_));
            let (lhs, left_frames) = if left_borrowed {
                self.read_operand(left)
            } else {
                self.take_operand(left)
            };
            let len = self.string_length(&left.ty, &lhs);
            (len, Some((left_borrowed, lhs, left_frames)))
        };
        let mut right_source = right;
        while let Some(value) = owned_string_identity(right_source, self.module) {
            right_source = value;
        }
        let (b, right_drop) =
            if let TypedExprKind::Binary(BinaryOp::Add, r1, r2) = &right_source.kind {
                let previous = std::mem::replace(&mut self.current_span, right_source.span);
                let len = self.concat_length(r1, r2);
                self.current_span = previous;
                (len, None)
            } else {
                let right_borrowed = matches!(right.kind, TypedExprKind::ReferenceOperand(_));
                let (rhs, right_frames) = if right_borrowed {
                    self.read_operand(right)
                } else {
                    self.take_operand(right)
                };
                let len = self.string_length(&right.ty, &rhs);
                (len, Some((right_borrowed, rhs, right_frames)))
            };
        let length = self.value(format!("add i64 {a}, {b}"));
        let overflow = self.value(format!("icmp ult i64 {length}, {a}"));
        let valid = self.value(format!("xor i1 {overflow}, 1"));
        self.guard(&valid, TrapKind::StringConcatOverflow);
        if left.ty == Type::String {
            let fits = self.value(format!("icmp ule i64 {length}, 9007199254740991"));
            self.guard(&fits, TrapKind::AllocationSize);
            if self.globals.wasm_limited_heap {
                if self.globals.strings == strings::StringForm::Compact {
                    self.instruction(format!("call void @tz.string.latin1_fits(i64 {length})"));
                } else {
                    let bytes = self.value(format!("shl i64 {length}, 1"));
                    self.instruction(format!("call void @tz.wasm.heap_fits(i64 {bytes})"));
                }
            }
        } else if self.globals.wasm_limited_heap {
            self.instruction(format!("call void @tz.wasm.heap_fits(i64 {length})"));
        }
        if let Some((left_borrowed, lhs, left_frames)) = left_drop {
            if left_borrowed {
                self.release_operand(left, &lhs, &left_frames);
            } else {
                self.drop_framed(&left.ty, &lhs, &left_frames);
            }
        }
        if let Some((right_borrowed, rhs, right_frames)) = right_drop {
            if right_borrowed {
                self.release_operand(right, &rhs, &right_frames);
            } else {
                self.drop_framed(&right.ty, &rhs, &right_frames);
            }
        }
        length
    }

    fn frame_closure(
        &mut self,
        id: usize,
        captures: &[TypedExpr],
        span: Span,
    ) -> (String, Vec<Frame>) {
        let values = self.owned_capture_values(captures, span);
        let count = captures.len();
        let ty = environment_type(&self.module.functions[id], count, self.module);
        let environment = self.fresh();
        self.allocas
            .push(format!("{environment} = alloca {ty}, align 16"));
        for (index, value) in values.iter().enumerate() {
            let pointer = self.value(format!(
                "getelementptr inbounds {ty}, ptr {environment}, i32 0, i32 {index}"
            ));
            self.instruction(format!(
                "store {} {value}, ptr {pointer}",
                self.ty(&captures[index].ty)
            ));
        }
        let value = self.closure_descriptor(id, count, &environment);
        (
            value,
            vec![Frame::Environment {
                environment,
                ty,
                function: id,
                count,
            }],
        )
    }

    fn frame_array(
        &mut self,
        expression: &TypedExpr,
        elements: &[TypedExpr],
    ) -> (String, Vec<Frame>) {
        let Type::Array(element) = &expression.ty else {
            unreachable!()
        };
        let ty = self.ty(element);
        let buffer = self.fresh();
        self.allocas.push(format!(
            "{buffer} = alloca [{} x {ty}], align 16",
            elements.len()
        ));
        let bytes = self.slots_bytes((0, 1), element, elements.len());
        self.lifetime(true, &buffer, bytes);
        let mut frames = Vec::with_capacity(elements.len());
        for (index, value) in elements.iter().enumerate() {
            let (value, element_frames) = self.frame_inner(value);
            let pointer = self.element_pointer(element, &buffer, &index.to_string());
            self.instruction(format!("store {ty} {value}, ptr {pointer}"));
            frames.push(element_frames);
        }
        let array = self.value(format!(
            "insertvalue %tz.array zeroinitializer, ptr {buffer}, 0"
        ));
        let array = self.value(format!(
            "insertvalue %tz.array {array}, i64 {}, 1",
            elements.len()
        ));
        if !element.needs_drop(&self.module.types()) {
            self.mark_unowned_ssa(&array);
        }
        let has_nested = frames.iter().any(|candidates| !candidates.is_empty());
        (
            array,
            vec![Frame::Array {
                buffer,
                length: elements.len(),
                elements: if has_nested { frames } else { Vec::new() },
                bytes,
            }],
        )
    }

    fn frame_list(
        &mut self,
        expression: &TypedExpr,
        elements: &[TypedExpr],
    ) -> (String, Vec<Frame>) {
        let Type::List(element) = &expression.ty else {
            unreachable!()
        };
        let storage = self.list_stack_storage(element, elements.len());
        let mut frames = Vec::with_capacity(elements.len());
        for (index, value) in elements.iter().enumerate() {
            let (value, element_frames) = self.frame_inner(value);
            self.list_stack_store(element, &storage, index, &value);
            frames.push(element_frames);
        }
        let list = self.list_stack_descriptor(&storage, elements.len());
        (
            list,
            vec![Frame::List {
                storage,
                elements: frames,
                bytes: self.list_stack_bytes(element, elements.len()),
            }],
        )
    }

    fn frame_aggregate(
        &mut self,
        ty: &Type,
        fields: &[(usize, &TypedExpr)],
    ) -> (String, Vec<Frame>) {
        let llvm = self.ty(ty);
        let mut aggregate = "zeroinitializer".to_owned();
        let mut frames = BTreeMap::new();
        for (index, field) in fields {
            let (value, field_frames) = self.frame_inner(field);
            let slot = self.field_slot(ty, *index);
            aggregate = self.value(format!(
                "insertvalue {llvm} {aggregate}, {} {value}, {slot}",
                self.ty(&field.ty)
            ));
            if !field_frames.is_empty() {
                frames.insert(*index, field_frames);
            }
        }
        let aggregate = self.mark_live(ty, aggregate);
        if frames.is_empty() {
            (aggregate, Vec::new())
        } else {
            (aggregate, vec![Frame::Aggregate(frames)])
        }
    }

    /// The stack parts that may be stored at `expression`, a place rooted at a local.
    pub(super) fn frame_of_place(&self, expression: &TypedExpr) -> Vec<Frame> {
        match &expression.kind {
            TypedExprKind::Local(id) => self.frame_locals.get(id).cloned().unwrap_or_default(),
            TypedExprKind::Field(value, index) => self
                .frame_of_place(value)
                .into_iter()
                .flat_map(|frame| match frame {
                    Frame::Aggregate(mut fields) => fields.remove(index).unwrap_or_default(),
                    _ => Vec::new(),
                })
                .collect(),
            TypedExprKind::Index(value, index) if matches!(value.ty, Type::List(_)) => {
                let TypedExprKind::Int(index) = index.kind else {
                    return Vec::new();
                };
                let Ok(mut position) = usize::try_from(index) else {
                    return Vec::new();
                };
                let mut list = value.as_ref();
                while let TypedExprKind::ListTail(inner, skipped) = &list.kind {
                    position += skipped;
                    list = inner;
                }
                self.frame_of_place(list)
                    .into_iter()
                    .flat_map(|frame| match frame {
                        Frame::List { mut elements, .. } if position < elements.len() => {
                            elements.swap_remove(position)
                        }
                        _ => Vec::new(),
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn frame_of_store_place(&self, expression: &TypedExpr) -> Vec<Frame> {
        match &expression.kind {
            TypedExprKind::Field(value, index) => self
                .frame_of_store_place(value)
                .into_iter()
                .flat_map(|frame| match frame {
                    Frame::Aggregate(mut fields) => fields.remove(index).unwrap_or_default(),
                    _ => Vec::new(),
                })
                .collect(),
            TypedExprKind::Index(value, _) => self
                .frame_of_store_place(value)
                .into_iter()
                .flat_map(|frame| match frame {
                    Frame::Array { elements, .. } | Frame::List { elements, .. } => {
                        elements.into_iter().flatten().collect()
                    }
                    Frame::Aggregate(fields) => fields.into_values().flatten().collect(),
                    _ => Vec::new(),
                })
                .collect(),
            _ => self.frame_of_place(expression),
        }
    }

    /// Records that the value bound to `local` may contain the given stack parts.
    pub(super) fn bind_frames(&mut self, local: &Local, frames: Vec<Frame>) {
        if !frames.is_empty() {
            // A local without a slot owns nothing, so no drop asks for the frames of its storage.
            if let Some(slot) = self.locals.get(&local.id) {
                self.frame_slots.insert(slot.clone(), frames.clone());
                // A drop tests the slot for the storage of the frame.
                self.make_dynamic(local.id);
            }
            self.frame_locals.insert(local.id, frames);
        }
    }

    /// Reads an operand that is only inspected; temporaries may use stack storage.
    pub(super) fn read_operand(&mut self, expression: &TypedExpr) -> (String, Vec<Frame>) {
        let previous = std::mem::replace(&mut self.heap_initializer, false);
        let previous_array = std::mem::replace(&mut self.array_heap_initializer, false);
        let previous_vec = self.vec_max_pushes.take();
        let result = self.read_frame_operand(expression);
        self.vec_max_pushes = previous_vec;
        self.array_heap_initializer = previous_array;
        self.heap_initializer = previous;
        result
    }

    fn read_frame_operand(&mut self, expression: &TypedExpr) -> (String, Vec<Frame>) {
        if let Some(reference) = Self::shared_array_deref(expression) {
            return (self.expression_mode(reference, false), Vec::new());
        }
        if self.is_place(expression) {
            (self.read_place(expression, false, false), Vec::new())
        } else {
            self.frame_value(expression)
        }
    }

    /// Takes an operand that is destroyed, or only lent out, before this frame's storage is reused.
    pub(super) fn take_operand(&mut self, expression: &TypedExpr) -> (String, Vec<Frame>) {
        let previous = std::mem::replace(&mut self.heap_initializer, false);
        let previous_array = std::mem::replace(&mut self.array_heap_initializer, false);
        let previous_vec = self.vec_max_pushes.take();
        let result = self.take_frame_operand(expression);
        self.vec_max_pushes = previous_vec;
        self.array_heap_initializer = previous_array;
        self.heap_initializer = previous;
        result
    }

    fn take_frame_operand(&mut self, expression: &TypedExpr) -> (String, Vec<Frame>) {
        if self.is_place(expression) {
            let frames = if self.clones_on_take(expression) {
                Vec::new()
            } else {
                self.frame_of_place(expression)
            };
            let value = self.read_place(expression, true, false);
            self.remember_temporary(&expression.ty, &value, &frames);
            (value, frames)
        } else {
            self.frame_value(expression)
        }
    }

    /// Releases an operand from `read_operand`; places stay with their owner.
    pub(super) fn release_operand(
        &mut self,
        expression: &TypedExpr,
        value: &str,
        frames: &[Frame],
    ) {
        if !self.is_place(expression) {
            self.drop_framed(&expression.ty, value, frames);
        }
    }

    fn field_types(&self, ty: &Type) -> Option<Vec<Type>> {
        match ty {
            Type::Record(id, arguments) => Some(self.module.types().record_fields(*id, arguments)),
            Type::Tuple(elements) => Some(elements.clone()),
            // A fixed-length array literal places nested literals like a tuple (A16).
            Type::FixedArray(element, _) => Some(vec![(**element).clone(); fixed_length(ty)]),
            _ => None,
        }
    }

    /// Candidate stack parts of each field, merged over the aggregate's candidates.
    pub(super) fn field_frames(frames: &[Frame]) -> BTreeMap<usize, Vec<Frame>> {
        let mut fields: BTreeMap<usize, Vec<Frame>> = BTreeMap::new();
        for frame in frames {
            let Frame::Aggregate(map) = frame else {
                unreachable!("record and tuple values only have aggregate frames")
            };
            for (index, candidates) in map {
                fields
                    .entry(*index)
                    .or_default()
                    .extend(candidates.iter().cloned());
            }
        }
        fields
    }

    /// True when `value` still holds exactly this frame's storage.
    fn frame_test(&mut self, ty: &Type, value: &str, frame: &Frame) -> String {
        match frame {
            Frame::Buffer { buffer, .. } => {
                let llvm = self.ty(ty);
                let pointer = self.value(format!("extractvalue {llvm} {value}, 0"));
                let same = self.value(format!("icmp eq ptr {pointer}, {buffer}"));
                let length = self.value(format!("extractvalue {llvm} {value}, 1"));
                let nonempty = self.value(format!("icmp ne i64 {length}, 0"));
                let hit = self.value(format!("and i1 {same}, {nonempty}"));
                if *ty == Type::String && self.uses_sso() {
                    let is_inline = self.string_is_inline(&length);
                    let not_inline = self.value(format!("xor i1 {is_inline}, true"));
                    return self.value(format!("and i1 {hit}, {not_inline}"));
                }
                return hit;
            }
            Frame::Environment { environment, .. } => {
                let pointer = self.value(format!("extractvalue %tz.closure {value}, 1"));
                return self.value(format!("icmp eq ptr {pointer}, {environment}"));
            }
            Frame::OwnedCaptures { .. } => {
                let pointer = self.value(format!("extractvalue %tz.closure {value}, 1"));
                return self.value(format!("icmp ne ptr {pointer}, null"));
            }
            Frame::ArrayPrefix { data: buffer, .. } | Frame::ListPrefix { chunk: buffer, .. } => {
                let llvm = self.ty(ty);
                let pointer = self.value(format!("extractvalue {llvm} {value}, 0"));
                return self.value(format!("icmp eq ptr {pointer}, {buffer}"));
            }
            Frame::Vec {
                buffer, capacity, ..
            } => {
                let pointer = self.value(format!("extractvalue %tz.vec {value}, 0"));
                let same = self.value(format!("icmp eq ptr {pointer}, {buffer}"));
                let actual_cap = self.value(format!("extractvalue %tz.vec {value}, 2"));
                let whole = self.value(format!("icmp eq i64 {actual_cap}, {capacity}"));
                return self.value(format!("and i1 {same}, {whole}"));
            }
            _ => {}
        }
        let (address, length) = match frame {
            Frame::Array { buffer, length, .. } => (buffer.as_str(), *length as u64),
            Frame::List {
                storage, elements, ..
            } => (storage.as_str(), elements.len() as u64),
            Frame::String { data, word } => (data.as_str(), *word),
            Frame::Aggregate(_) => unreachable!("aggregates are tested field by field"),
            Frame::Buffer { .. }
            | Frame::Environment { .. }
            | Frame::OwnedCaptures { .. }
            | Frame::Vec { .. }
            | Frame::ArrayPrefix { .. }
            | Frame::ListPrefix { .. } => unreachable!(),
        };
        let llvm = self.ty(ty);
        let pointer = self.value(format!("extractvalue {llvm} {value}, 0"));
        let same = self.value(format!("icmp eq ptr {pointer}, {address}"));
        // A moved-out slot is zero; the length keeps it distinct even from an alloca at address 0.
        let actual = self.value(format!("extractvalue {llvm} {value}, 1"));
        let whole = self.value(format!("icmp eq i64 {actual}, {length}"));
        self.value(format!("and i1 {same}, {whole}"))
    }

    /// For a place containing one or more `Index` projections (A51), returns the base place of
    /// the outermost `Index` so nested stack/literal frames inside the indexed array or fixed
    /// array are relocated to heap storage before the element pointer is computed.
    pub(super) fn indexed_place_root(mut expression: &TypedExpr) -> Option<&TypedExpr> {
        let mut root = None;
        loop {
            match &expression.kind {
                TypedExprKind::Field(value, _) => expression = value,
                TypedExprKind::Index(value, _) => {
                    root = Some(value.as_ref());
                    expression = value;
                }
                _ => return root,
            }
        }
    }

    /// Moves the stack parts of the array place `value` to the heap before an exclusive slice or
    /// element borrow of it lets callees drop and replace its elements, which may own stack
    /// storage too (C08, A51). When no element holds nested stack storage (`elements.is_empty()`),
    /// an exclusive slice or element borrow can safely overwrite and drop elements in place
    /// without relocating the backing `alloca` (PM12).
    pub(super) fn own_heap_storage(&mut self, value: &TypedExpr) {
        let value = Self::indexed_place_root(value).unwrap_or(value);
        let frames = self.frame_of_place(value);
        if frames.is_empty()
            || frames.iter().all(|frame| {
                matches!(
                    frame,
                    Frame::Array { elements, .. } if elements.is_empty()
                ) || matches!(frame, Frame::Vec { .. })
            })
        {
            return;
        }
        let slot = self.place(value);
        let ty = self.ty(&value.ty);
        let current = self.value(format!("load {ty}, ptr {slot}"));
        let moved = self.relocate(&value.ty, &current, &frames);
        self.instruction(format!("store {ty} {moved}, ptr {slot}"));
    }

    /// Copies the stack parts of `value` to the heap so that it can leave this frame.
    pub(super) fn relocate(&mut self, ty: &Type, value: &str, frames: &[Frame]) -> String {
        if frames.is_empty() {
            return value.to_owned();
        }
        if let Some(types) = self.field_types(ty) {
            let llvm = self.ty(ty);
            let mut result = value.to_owned();
            for (index, candidates) in Self::field_frames(frames) {
                let slot = self.field_slot(ty, index);
                let field = self.value(format!("extractvalue {llvm} {value}, {slot}"));
                let moved = self.relocate(&types[index], &field, &candidates);
                result = self.value(format!(
                    "insertvalue {llvm} {result}, {} {moved}, {slot}",
                    self.ty(&types[index])
                ));
            }
            return result;
        }
        let done = self.label();
        let mut incoming = Vec::new();
        for frame in frames {
            let test = self.frame_test(ty, value, frame);
            let copy = self.label();
            let next = self.label();
            self.branch(&test, &copy, &next);
            self.begin(&copy);
            let moved = self.heap_copy(ty, value, frame);
            incoming.push(format!("[ {moved}, %{} ]", self.block));
            self.jump(&done);
            self.begin(&next);
        }
        incoming.push(format!("[ {value}, %{} ]", self.block));
        self.jump(&done);
        self.begin(&done);
        self.value(format!("phi {} {}", self.ty(ty), incoming.join(", ")))
    }

    /// Moves a frame's elements into new heap storage; element ownership moves along bitwise.
    fn heap_copy(&mut self, ty: &Type, value: &str, frame: &Frame) -> String {
        match (ty, frame) {
            (Type::String | Type::Utf8String, Frame::Buffer { buffer, .. }) => {
                let llvm = self.ty(ty);
                let length = self.value(format!("extractvalue {llvm} {value}, 1"));
                self.value(format!(
                    "call {llvm} @{}.new(ptr {buffer}, i64 {length})",
                    &llvm[1..]
                ))
            }
            (
                Type::Function(..),
                Frame::Environment {
                    environment, ty, ..
                },
            ) => {
                let heap = self.value(format!("call ptr @tz.alloc(i64 ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64))"));
                let captures = self.value(format!("load {ty}, ptr {environment}"));
                self.instruction(format!("store {ty} {captures}, ptr {heap}"));
                self.value(format!("insertvalue %tz.closure {value}, ptr {heap}, 1"))
            }
            (
                Type::Function(..),
                Frame::OwnedCaptures {
                    function,
                    count,
                    captures,
                },
            ) => {
                let environment = self.value(format!("extractvalue %tz.closure {value}, 1"));
                let ty = environment_type(&self.module.functions[*function], *count, self.module);
                let heap = self.value(format!(
                    "call ptr @tz.alloc(i64 ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64))"
                ));
                for index in 0..*count {
                    let capture = &self.module.functions[*function].signature.parameters[index];
                    let src = self.value(format!(
                        "getelementptr inbounds {ty}, ptr {environment}, i32 0, i32 {index}"
                    ));
                    let loaded = self.value(format!("load {}, ptr {src}", self.ty(capture)));
                    let stored = if captures.contains(&index) {
                        loaded
                    } else {
                        self.clone_value(capture, &loaded)
                    };
                    let dst = self.value(format!(
                        "getelementptr inbounds {ty}, ptr {heap}, i32 0, i32 {index}"
                    ));
                    self.instruction(format!("store {} {stored}, ptr {dst}", self.ty(capture)));
                }
                self.value(format!("insertvalue %tz.closure {value}, ptr {heap}, 1"))
            }
            (Type::String | Type::Utf8String, Frame::String { data, word }) => {
                let ty = self.ty(ty);
                self.value(format!(
                    "call {ty} @{}.new(ptr {data}, i64 {word})",
                    &ty[1..]
                ))
            }
            (Type::Array(element), Frame::String { data, word }) => {
                let length = word.to_string();
                let (array, dst) = self.allocate_array(element, &length);
                self.copy_static_bytes(&dst, data, *word as usize);
                array
            }
            (
                Type::Array(element),
                Frame::Array {
                    buffer,
                    length,
                    elements,
                    ..
                },
            ) => {
                let length = length.to_string();
                let (array, data) = self.allocate_array(element, &length);
                let llvm = self.ty(element);
                self.array_loop(&length, |emitter, index| {
                    let source = emitter.element_pointer(element, buffer, index);
                    let value = emitter.value(format!("load {llvm}, ptr {source}"));
                    let target = emitter.element_pointer(element, &data, index);
                    emitter.instruction(format!("store {llvm} {value}, ptr {target}"));
                });
                for (index, candidates) in elements.iter().enumerate() {
                    if candidates.is_empty() {
                        continue;
                    }
                    let pointer = self.element_pointer(element, &data, &index.to_string());
                    let value = self.value(format!("load {llvm}, ptr {pointer}"));
                    let moved = self.relocate(element, &value, candidates);
                    self.instruction(format!("store {llvm} {moved}, ptr {pointer}"));
                }
                array
            }
            (
                Type::Vec(element),
                Frame::Vec {
                    buffer, capacity, ..
                },
            ) => {
                let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
                let cap_text = capacity.to_string();
                let data = self.vector_buffer(element, &cap_text);
                let llvm = self.ty(element);
                self.array_loop(&length, |emitter, index| {
                    let source = emitter.element_pointer(element, buffer, index);
                    let item = emitter.value(format!("load {llvm}, ptr {source}"));
                    let target = emitter.element_pointer(element, &data, index);
                    emitter.instruction(format!("store {llvm} {item}, ptr {target}"));
                });
                self.make_vector(&data, &length, &cap_text)
            }
            (
                Type::List(element),
                Frame::List {
                    storage, elements, ..
                },
            ) => {
                let length = elements.len().to_string();
                let llvm = self.ty(element);
                let builder = self.list_builder(element, &length);
                if elements.iter().all(Vec::is_empty) {
                    self.list_loop(element, storage, &length, |emitter, pointer, index| {
                        let value = emitter.value(format!("load {llvm}, ptr {pointer}"));
                        emitter.list_append(element, &builder, index, &value);
                    });
                } else {
                    for (index, candidates) in elements.iter().enumerate() {
                        let pointer = self.list_stack_slot(element, storage, index);
                        let value = self.value(format!("load {llvm}, ptr {pointer}"));
                        let moved = self.relocate(element, &value, candidates);
                        self.list_append(element, &builder, &index.to_string(), &moved);
                    }
                }
                self.list_finish(element, &builder, &length)
            }
            _ => unreachable!("frame kinds follow their value types"),
        }
    }

    /// Drops a value that may still use the given stack parts; stack storage is never freed.
    pub(super) fn drop_framed(&mut self, ty: &Type, value: &str, frames: &[Frame]) {
        self.forget_temporary(value);
        if self.is_unowned_ssa(ty, value) {
            for frame in frames {
                self.end_frame(frame);
            }
            return;
        }
        if frames.is_empty() {
            return self.drop_value(ty, value);
        }
        if let Some(types) = self.field_types(ty) {
            let value = &self
                .user_drop(ty, value)
                .unwrap_or_else(|| value.to_owned());
            let llvm = self.ty(ty);
            let fields = Self::field_frames(frames);
            for (index, field) in types.iter().enumerate() {
                if !field.needs_drop(&self.module.types()) {
                    continue;
                }
                let slot = self.field_slot(ty, index);
                let extracted = self.value(format!("extractvalue {llvm} {value}, {slot}"));
                match fields.get(&index) {
                    Some(candidates) => self.drop_framed(field, &extracted, candidates),
                    None => self.drop_value(field, &extracted),
                }
            }
            return;
        }
        let done = self.label();
        for frame in frames {
            let test = self.frame_test(ty, value, frame);
            let stack = self.label();
            let next = self.label();
            self.branch(&test, &stack, &next);
            self.begin(&stack);
            self.drop_frame_contents(ty, value, frame);
            // The stack storage has one owner, which is dropped here, so nothing can read it
            // again. Frames that a move or an assignment left (the other branch) get no end.
            self.end_frame(frame);
            self.jump(&done);
            self.begin(&next);
        }
        self.drop_value(ty, value);
        self.jump(&done);
        self.begin(&done);
    }

    /// Ends the lifetime of the stack storage of `frame`, if it has markers (an array, vec, or list).
    pub(super) fn end_frame(&mut self, frame: &Frame) {
        match frame {
            Frame::Array {
                buffer: address,
                bytes,
                ..
            }
            | Frame::Vec {
                buffer: address,
                bytes,
                ..
            }
            | Frame::List {
                storage: address,
                bytes,
                ..
            } => self.lifetime(false, address, *bytes),
            Frame::String { .. }
            | Frame::Buffer { .. }
            | Frame::Environment { .. }
            | Frame::OwnedCaptures { .. }
            | Frame::ArrayPrefix { .. }
            | Frame::ListPrefix { .. }
            | Frame::Aggregate(_) => {}
        }
    }

    /// Starts (`start`) or ends the lifetime of the entry-block alloca `address`, so that LLVM can
    /// give disjoint frames of one function the same stack slot when it optimizes. `bytes` is the
    /// size of the alloca, which a sanitizer reads as the extent of the marker; a frame without a
    /// settled size (see `layout_is_settled`) has no markers. Both lines go to `lines` directly:
    /// `instruction` would number them as trap sites.
    pub(super) fn lifetime(&mut self, start: bool, address: &str, bytes: Option<usize>) {
        let Some(bytes) = bytes else { return };
        let name = if start { "start" } else { "end" };
        self.intrinsics.insert(format!(
            "declare void @llvm.lifetime.{name}.p0(i64 immarg, ptr)"
        ));
        self.lines.push(format!(
            "  call void @llvm.lifetime.{name}.p0(i64 {bytes}, ptr {address})"
        ));
    }

    fn drop_frame_contents(&mut self, ty: &Type, value: &str, frame: &Frame) {
        match (ty, frame) {
            (
                Type::String | Type::Utf8String | Type::Array(_),
                Frame::String { .. } | Frame::Buffer { .. },
            ) => {}
            (Type::Vec(element), Frame::Vec { buffer, .. }) => {
                if !element.needs_drop(&self.module.types()) {
                    return;
                }
                let llvm = self.ty(element);
                let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
                self.array_loop(&length, |emitter, index| {
                    let pointer = emitter.element_pointer(element, buffer, index);
                    let item = emitter.value(format!("load {llvm}, ptr {pointer}"));
                    emitter.drop_value(element, &item);
                });
            }
            (
                Type::Function(..),
                Frame::Environment {
                    environment,
                    ty,
                    function,
                    count,
                    ..
                },
            ) => {
                for index in 0..*count {
                    let capture = &self.module.functions[*function].signature.parameters[index];
                    if capture.needs_drop(&self.module.types()) {
                        let pointer = self.value(format!(
                            "getelementptr inbounds {ty}, ptr {environment}, i32 0, i32 {index}"
                        ));
                        let value = self.value(format!("load {}, ptr {pointer}", self.ty(capture)));
                        self.drop_value(capture, &value);
                    }
                }
            }
            (
                Type::Function(..),
                Frame::OwnedCaptures {
                    function,
                    count,
                    captures,
                },
            ) => {
                let environment = self.value(format!("extractvalue %tz.closure {value}, 1"));
                let ty = environment_type(&self.module.functions[*function], *count, self.module);
                for &index in captures {
                    let capture = &self.module.functions[*function].signature.parameters[index];
                    let pointer = self.value(format!(
                        "getelementptr inbounds {ty}, ptr {environment}, i32 0, i32 {index}"
                    ));
                    let value = self.value(format!("load {}, ptr {pointer}", self.ty(capture)));
                    self.drop_value(capture, &value);
                }
            }
            (
                Type::Array(element),
                Frame::Array {
                    buffer,
                    length,
                    elements,
                    ..
                },
            ) => {
                if !element.needs_drop(&self.module.types()) {
                    return;
                }
                let llvm = self.ty(element);
                if elements.is_empty() {
                    self.array_loop(&length.to_string(), |emitter, index| {
                        let pointer = emitter.element_pointer(element, buffer, index);
                        let value = emitter.value(format!("load {llvm}, ptr {pointer}"));
                        emitter.drop_value(element, &value);
                    });
                } else {
                    for (index, candidates) in elements.iter().enumerate() {
                        let pointer = self.element_pointer(element, buffer, &index.to_string());
                        let value = self.value(format!("load {llvm}, ptr {pointer}"));
                        self.drop_framed(element, &value, candidates);
                    }
                }
            }
            (
                Type::List(element),
                Frame::List {
                    storage, elements, ..
                },
            ) => {
                if !element.needs_drop(&self.module.types()) {
                    return;
                }
                let llvm = self.ty(element);
                if elements.iter().all(Vec::is_empty) {
                    self.list_each(
                        element,
                        storage,
                        &elements.len().to_string(),
                        |emitter, pointer| {
                            let value = emitter.value(format!("load {llvm}, ptr {pointer}"));
                            emitter.drop_value(element, &value);
                        },
                    );
                } else {
                    for (index, candidates) in elements.iter().enumerate() {
                        let pointer = self.list_stack_slot(element, storage, index);
                        let value = self.value(format!("load {llvm}, ptr {pointer}"));
                        self.drop_framed(element, &value, candidates);
                    }
                }
            }
            (Type::Array(element), Frame::ArrayPrefix { data, count }) => {
                if element.needs_drop(&self.module.types()) && *count > 0 {
                    let llvm = self.ty(element);
                    self.array_loop_reverse(&count.to_string(), |emitter, index| {
                        let pointer = emitter.element_pointer(element, data, index);
                        let value = emitter.value(format!("load {llvm}, ptr {pointer}"));
                        emitter.drop_value(element, &value);
                    });
                }
                self.instruction(format!("call void @tz.free(ptr {data})"));
            }
            (Type::List(element), Frame::ListPrefix { chunk, count }) => {
                if element.needs_drop(&self.module.types()) && *count > 0 {
                    let llvm = self.ty(element);
                    self.array_loop_reverse(&count.to_string(), |emitter, index| {
                        let pointer = emitter.list_slot(element, chunk, index);
                        let value = emitter.value(format!("load {llvm}, ptr {pointer}"));
                        emitter.drop_value(element, &value);
                    });
                }
                self.instruction(format!("call void @tz.free(ptr {chunk})"));
            }
            _ => unreachable!("frame kinds follow their value types"),
        }
    }
}

enum PromotedArray<'a> {
    Init {
        count: usize,
        initializer: &'a TypedExpr,
    },
    ZeroCreate {
        count: usize,
        wrapper_id: usize,
    },
    Fill {
        count: usize,
        value: &'a TypedExpr,
    },
}

enum PromotedVec<'a> {
    WithCap(usize),
    OfLiteral(&'a [TypedExpr]),
    OfArray(PromotedArray<'a>),
}

/// Types whose built-in `Default.default()` is bitwise all-zero (`zeroinitializer`).
fn is_zero_bit_default(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Bool
            | Type::Char
            | Type::Utf8Char
            | Type::Integer(..)
            | Type::Binary(..)
            | Type::FixedPoint(..)
            | Type::String
            | Type::Utf8String
            | Type::Array(_)
            | Type::List(_)
    )
}
