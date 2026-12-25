//! Value layout (PM01): how a union stores its tag and payload (`UnionLayout`, with the niches),
//! in what order a record keeps its fields (`record_slots`), the models of how many bytes a type
//! takes, and the emitter methods that read and write a union's tag. Every reader of a tag goes
//! through `tag_value` or `load_tag`, every writer through `construct_value` or, in text IR,
//! `tag_type`, so the width of the tag is decided in one place; every reader and writer of a
//! record's field goes through `field_slot`. A layout that depends on the target reads it from
//! `target_scope`, which `emit_program` opens, together with the memo of the layouts it works out.
use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// The kind of provably invalid bit pattern inside a payload type that an outer union can reuse
/// to encode nullary (or `unit`-payload) cases without an outer tag byte (PM01 D5, PM28 Phase 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NicheKind {
    /// A string, `utf8string`, or array `{ ptr, i64 }`: any negative `i64` length is invalid.
    /// `base` is the first unused negative length (`-1` for a direct payload, `-2` after an inner
    /// union already claimed `-1`, and so on); encoding `j` uses `base - j`.
    NegativeLength { base: i64 },
    /// A non-null pointer (`Reference` non-descriptor, `Handle`, or non-nullable recursive union
    /// node pointer) on native targets (`!webassembly()`): `null` is invalid (capacity 1).
    NullPointer,
    /// A function value or a tzroutine body `{ ptr, ptr }`: a null descriptor pointer at field 0
    /// is invalid on every target (PM02, capacity 1).
    NullDescriptor,
    /// A single byte whose valid payload values are strictly `< unused_start` (`0..unused_start`),
    /// leaving `unused_count` consecutive invalid values `unused_start ..= unused_start + unused_count - 1`:
    /// - `bool`: `unused_start = 2, unused_count = 254, is_bool = true`.
    /// - Inner non-`@repr(C)`, non-`user_drop` union tag byte: `unused_start = cases, unused_count = 256 - cases, is_bool = false`.
    ///
    /// When `is_bool` is `true`, the outer union's LLVM type widens that `i1` leaf to `i8` (same
    /// size 1, alignment 1) so SSA loads/stores never truncate high bits or produce `i1` poison.
    ByteRange {
        unused_start: u8,
        unused_count: u8,
        is_bool: bool,
    },
    /// A60 Phase 4: excluded integer sentinel range derived from a refined `@newtype`
    /// (e.g. `Port = { v: i32 | v >= 1 && v <= 65535 }` -> `Maybe<Port>` stored as bare `i32`
    /// with `65536` encoding `None`).
    IntRange(crate::refinement::IntNiche),
}

impl NicheKind {
    /// Maximum number of nullary cases this niche can encode.
    pub(crate) fn capacity(self) -> usize {
        match self {
            NicheKind::NegativeLength { base } => {
                // Cap cleanly at 255 consecutive negative lengths while staying well above i64::MIN.
                if base > i64::MIN + 256 { 255 } else { 0 }
            }
            NicheKind::NullPointer | NicheKind::NullDescriptor => 1,
            NicheKind::ByteRange { unused_count, .. } => usize::from(unused_count),
            NicheKind::IntRange(niche) => niche.capacity(),
        }
    }

    pub(crate) fn is_bool(self) -> bool {
        matches!(self, NicheKind::ByteRange { is_bool: true, .. })
    }
}

/// Location and encoding of a niche within a payload type (PM28 Phase 1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NicheInfo {
    /// Byte offset from the start of the payload to the niche scalar on the active target.
    pub(crate) byte_offset: usize,
    /// Path of LLVM aggregate field indices from the root of the payload to the niche scalar.
    pub(crate) field_path: Vec<usize>,
    pub(crate) kind: NicheKind,
}

impl NicheInfo {
    /// Whether the outer union's LLVM representation is simply `i8` (a bare `bool` payload).
    pub(crate) fn is_bare_bool(&self) -> bool {
        self.kind.is_bool() && self.field_path.is_empty()
    }

    /// Whether the outer union needs its own named LLVM struct type that widens the `i1` leaf at
    /// `field_path` to `i8` while preserving every byte offset of the payload.
    pub(crate) fn needs_widened_type(&self) -> bool {
        self.kind.is_bool() && !self.field_path.is_empty()
    }

    /// The LLVM scalar type of the niche leaf inside the outer union's LLVM representation.
    pub(crate) fn scalar_llvm_type(&self) -> &'static str {
        match self.kind {
            NicheKind::NegativeLength { .. } => "i64",
            NicheKind::NullPointer | NicheKind::NullDescriptor => "ptr",
            NicheKind::ByteRange { .. } => "i8",
            NicheKind::IntRange(niche) => match niche.bits {
                8 => "i8",
                16 => "i16",
                32 => "i32",
                _ => "i64",
            },
        }
    }

    /// The LLVM scalar constant for nullary encoding index `slot` (`0..nullary.len()`).
    pub(crate) fn scalar_nullary_const(&self, slot: usize) -> String {
        match self.kind {
            NicheKind::NegativeLength { base } => (base - slot as i64).to_string(),
            NicheKind::NullPointer | NicheKind::NullDescriptor => "null".into(),
            NicheKind::ByteRange { unused_start, .. } => {
                (usize::from(unused_start) + slot).to_string()
            }
            NicheKind::IntRange(niche) => niche.sentinel_value(slot).to_string(),
        }
    }
}

thread_local! {
    /// Whether the program that this thread is emitting targets WebAssembly (`wasm32` or `wasm64`).
    /// Layouts that depend on WebAssembly linear memory semantics (`Niche::NullPointer`) read it,
    /// because `union_layout` and `llvm_type` are called with a module alone.
    static WEBASSEMBLY: Cell<bool> = const { Cell::new(false) };
    /// Whether the active WebAssembly target uses 64-bit pointers (`wasm64`).
    static MEMORY64: Cell<bool> = const { Cell::new(false) };
    /// The layouts that the program being emitted has worked out so far (see `Memo`).
    static MEMO: RefCell<Option<Memo>> = const { RefCell::new(None) };
}

/// The layouts of one kind of type, found by its id and then by its type arguments.
type Table<T> = HashMap<usize, Vec<(Box<[Type]>, T)>>;

/// The layouts of the unions and records of one module, for one target. A layout is a pure
/// function of the module, the type and the target, and the emitter asks for it at every use of a
/// type, so it is worked out once. The memo lives as long as its `target_scope`, which is shorter
/// than the module it belongs to.
#[derive(Default)]
struct Memo {
    /// The address of the module that the entries belong to.
    module: usize,
    unions: Table<UnionLayout>,
    records: Table<Option<Rc<[usize]>>>,
}

/// The result of `compute` for the type `id` at `arguments`, from the table that `table` picks
/// when the current scope has seen it. Nothing is borrowed while `compute` runs, because it asks
/// for the layouts of other types.
fn memoized<T: Clone>(
    module: &CheckedModule,
    id: usize,
    arguments: &[Type],
    table: fn(&mut Memo) -> &mut Table<T>,
    compute: impl FnOnce() -> T,
) -> T {
    let address = std::ptr::from_ref(module) as usize;
    let seen = MEMO.with_borrow_mut(|memo| {
        let memo = memo.as_mut()?;
        if memo.module != address {
            *memo = Memo {
                module: address,
                ..Memo::default()
            };
        }
        table(memo)
            .get(&id)?
            .iter()
            .find(|(key, _)| **key == *arguments)
            .map(|(_, value)| value.clone())
    });
    if let Some(value) = seen {
        return value;
    }
    let value = compute();
    MEMO.with_borrow_mut(|memo| {
        if let Some(memo) = memo.as_mut().filter(|memo| memo.module == address) {
            table(memo)
                .entry(id)
                .or_default()
                .push((arguments.into(), value.clone()));
        }
    });
    value
}

/// Marks the emission of a program for WebAssembly (`wasm`, with `memory64` for `wasm64`) or a
/// native target until the guard is dropped; the previous target and layouts come back then.
pub(crate) fn target_scope_for(wasm: bool, memory64: bool) -> TargetScope {
    TargetScope {
        wasm: WEBASSEMBLY.replace(wasm),
        memory64: MEMORY64.replace(wasm && memory64),
        memo: MEMO.replace(Some(Memo::default())),
    }
}

/// Marks the emission of a program for `wasm32` (`wasm = true`) or a native target (`wasm = false`).
pub(crate) fn target_scope(wasm: bool) -> TargetScope {
    target_scope_for(wasm, false)
}

pub(crate) struct TargetScope {
    wasm: bool,
    memory64: bool,
    memo: Option<Memo>,
}

impl Drop for TargetScope {
    fn drop(&mut self) {
        WEBASSEMBLY.set(self.wasm);
        MEMORY64.set(self.memory64);
        MEMO.set(self.memo.take());
    }
}

/// Whether the program being emitted targets WebAssembly (`wasm32` or `wasm64`).
fn webassembly() -> bool {
    WEBASSEMBLY.get()
}

/// Whether the active target uses 32-bit pointers (`wasm32` only; `wasm64` and native use 64-bit).
fn ptr32_target() -> bool {
    WEBASSEMBLY.get() && !MEMORY64.get()
}

/// How a union instance stores its tag and payload.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum UnionLayout {
    /// Every case is nullary, so the value is its tag.
    Enum,
    /// Every payload has the LLVM type of this one: `{ iT, T }`.
    Common(Type),
    /// Payloads of different LLVM types share an area of `units` integers of `unit` bytes,
    /// `{ iT, [units x i{8*unit}] }`. `unit` is the largest alignment of a payload, at most 16 (the
    /// one an `i128` has), so every payload stores at the area's own alignment, and `units`
    /// make the area hold the largest payload.
    General { unit: usize, units: usize },
    /// One non-trivial payload case `some` and `K >= 1` nullary (or `unit`-payload) cases encoded
    /// into a provably invalid bit pattern inside `payload` (`niche`), with zero outer tag bytes
    /// (PM01 + PM28 Phase 1).
    Niche {
        niche: NicheInfo,
        payload: Type,
        some: usize,
        /// `(case_id, has_unit_payload)` in encoding order (`slot = 0..nullary.len()`).
        nullary: Box<[(usize, bool)]>,
    },
    /// Non-`user_drop`, non-recursive union whose `i8`/`i16` tag sits inside shared padding of
    /// every payload case at `tag_offset` (PM28 Phase 2).
    /// - When `flat_payload` is `Some((payload, tag_field))`, every payload case shares the single
    ///   `Tuple`/`Record` type `payload` and the LLVM type is `{ f_0, ..., iT, ..., f_{n-1} }`
    ///   with the tag at struct index `tag_field` (preserving every field's exact byte offset).
    /// - When `flat_payload` is `None` (multi-payload union), the LLVM type is
    ///   `{ [units x i{8*unit}] }`, which has zero padding of its own so SSA copies preserve every
    ///   byte including the tag at `tag_offset`.
    TagInPadding {
        unit: usize,
        units: usize,
        tag_offset: usize,
        flat_payload: Option<(Type, usize)>,
    },
}

impl UnionLayout {
    /// Whether a value of this layout is an LLVM aggregate that holds a tag and a payload
    /// (`Common`, `General`, `TagInPadding`). An enum is its tag alone and a niche union is its
    /// payload alone, so neither is one. Passes that only need the coarse shape of a union value,
    /// such as a return slot for aggregates, ask this.
    pub(crate) fn is_aggregate(&self) -> bool {
        matches!(
            self,
            UnionLayout::Common(_) | UnionLayout::General { .. } | UnionLayout::TagInPadding { .. }
        )
    }

    /// Whether this union is a direct single-pointer `NullPointer` niche (native `Maybe<Handle>` /
    /// `Maybe<ref T>`), used by FFI nullable handle lowering (`llvm_abi.rs`).
    pub(crate) fn is_bare_null_pointer_niche(&self) -> bool {
        matches!(
            self,
            UnionLayout::Niche {
                niche: NicheInfo {
                    kind: NicheKind::NullPointer,
                    field_path,
                    ..
                },
                ..
            } if field_path.is_empty()
        )
    }

    /// The LLVM type of the payload area of a `General` or word-backed `TagInPadding` layout.
    pub(crate) fn area(unit: usize, units: usize) -> String {
        format!("[{units} x i{}]", 8 * unit)
    }
}

/// The bytes of the stored tag of a union with `cases` cases: the smallest of 1, 2 and 4 that
/// holds every tag (PM01 D1).
pub(crate) fn tag_bytes(cases: usize) -> usize {
    match cases {
        0..=0x100 => 1,
        0x101..=0x1_0000 => 2,
        _ => 4,
    }
}

/// The bytes of the stored tag of the union `ty`. The node of a recursive union keeps an `i32` tag
/// next to its header pointers.
pub(crate) fn tag_width(ty: &Type, module: &CheckedModule) -> usize {
    let Type::Union(id, _) = ty else {
        unreachable!("tags belong to union types")
    };
    if module.types().recursive(ty) {
        if super::recursive::has_node_tag(ty, module) {
            4
        } else {
            0
        }
    } else {
        tag_bytes(module.unions[*id].cases.len())
    }
}

/// The LLVM type of the stored tag of the union `ty`.
pub(super) fn tag_type(ty: &Type, module: &CheckedModule) -> &'static str {
    match tag_width(ty, module) {
        1 => "i8",
        2 => "i16",
        _ => "i32",
    }
}

/// Size and alignment in bytes of a type's LLVM representation on 64-bit
/// targets with 16-byte `i128`, which bound those of wasm32 and older layouts.
pub(crate) fn storage_layout(ty: &Type, module: &CheckedModule) -> (usize, usize) {
    layout_bound(ty, module, false)
}

/// Target-specific size and alignment in bytes of a type's LLVM representation: 32-bit pointers on
/// `wasm32` and 64-bit pointers on native/`wasm64`, preserving 16-byte `i128` and native vector
/// alignments on both ABIs.
pub(crate) fn target_storage_layout(
    ty: &Type,
    module: &CheckedModule,
    wasm32: bool,
) -> (usize, usize) {
    compute_layout(ty, module, wasm32, false)
}

/// Exact LLVM byte size of `ty` on the active target (`wasm32 = ptr32`) when its size is invariant
/// across wide-alignment (`i128` / SIMD) host ABI differences, so `@llvm.memcpy` can receive a
/// literal integer byte count instead of an opaque `ptrtoint(getelementptr ...)`.
pub(crate) fn exact_memcpy_size(ty: &Type, module: &CheckedModule, wasm32: bool) -> Option<usize> {
    let full = compute_layout(ty, module, wasm32, false);
    let capped = compute_layout(ty, module, wasm32, true);
    (full == capped && full.0 > 0).then_some(full.0)
}

/// The size and alignment of a structure that stores `fields`, each a `(size, alignment)`, in this
/// order.
fn aggregate(fields: &mut dyn Iterator<Item = (usize, usize)>) -> (usize, usize) {
    let (size, align) = fields.fold((0usize, 1usize), |(size, align), (field, field_align)| {
        (
            size.next_multiple_of(field_align) + field,
            align.max(field_align),
        )
    });
    (size.next_multiple_of(align), align)
}

/// Portable lower bounds for reference guarantees, or the existing allocation upper bounds.
/// Explicit slots and heap blocks are aligned to 16, even for 256-bit SIMD values.
pub(crate) fn layout_bound(ty: &Type, module: &CheckedModule, lower: bool) -> (usize, usize) {
    compute_layout(ty, module, lower, lower)
}

fn compute_layout(
    ty: &Type,
    module: &CheckedModule,
    ptr32: bool,
    cap_wide_align: bool,
) -> (usize, usize) {
    match ty {
        Type::Simd(vector) => (
            vector.bytes(),
            if cap_wide_align {
                vector.bytes().min(8)
            } else {
                vector.bytes()
            },
        ),
        Type::Integer(bits, _)
        | Type::Binary(bits)
        | Type::Decimal(bits)
        | Type::FixedPoint(bits, _) => {
            let bytes = usize::from(*bits).div_ceil(8);
            (bytes, if cap_wide_align { bytes.min(8) } else { bytes })
        }
        Type::Rational(bits) => {
            let comp = usize::from(*bits).div_ceil(8);
            (comp * 2, if cap_wide_align { comp.min(8) } else { comp })
        }
        Type::Bool | Type::Unit => (1, 1),
        Type::Char => (2, 2),
        Type::Utf8Char => (4, 4),
        Type::String | Type::Utf8String | Type::Array(_) | Type::List(_) => (16, 8),
        Type::Function(..) | Type::Once(_) => {
            if ptr32 {
                (8, 4)
            } else {
                (16, 8)
            }
        }
        Type::Vec(_) => (24, 8),
        Type::Dyn(_) => {
            if ptr32 {
                (8, 4)
            } else {
                (16, 8)
            }
        }
        Type::Reference(..) if ty.is_descriptor_ref() => (16, 8),
        Type::Reference(..) | Type::Handle(..) | Type::FnPtr(_) | Type::Shared(..) => {
            if ptr32 {
                (4, 4)
            } else {
                (8, 8)
            }
        }
        Type::ArrayView(_) => unreachable!("an exclusive slice target is not a value"),
        Type::Length(_) => unreachable!("a length is not a value"),
        // The stride of `[N x T]` is the element's size, already a multiple of its alignment.
        Type::FixedArray(element, _) => {
            let (size, align) = compute_layout(element, module, ptr32, cap_wide_align);
            (size * fixed_length(ty), align)
        }
        Type::Tuple(elements) => aggregate(
            &mut elements
                .iter()
                .map(|ty| compute_layout(ty, module, ptr32, cap_wide_align)),
        ),
        Type::Record(id, _) if module.records[*id].packed.is_some() => {
            let bits = module.records[*id].packed.as_ref().unwrap().backing.bits();
            compute_layout(&Type::Integer(bits, false), module, ptr32, cap_wide_align)
        }
        Type::Record(..) => aggregate(
            &mut physical_fields(ty, module)
                .iter()
                .map(|(_, field)| compute_layout(field, module, ptr32, cap_wide_align))
                .chain(drop_flag(ty, module).map(|_| (1, 1))),
        ),
        Type::Union(..) if module.types().recursive(ty) => {
            if ptr32 {
                (4, 4)
            } else {
                (8, 8)
            }
        }
        Type::Union(id, arguments) => {
            let tag = (tag_width(ty, module), tag_width(ty, module));
            match union_layout(*id, arguments, module) {
                UnionLayout::Enum => tag,
                UnionLayout::Common(payload) => aggregate(
                    &mut [tag, compute_layout(&payload, module, ptr32, cap_wide_align)]
                        .into_iter()
                        .chain(drop_flag(ty, module).map(|_| (1, 1))),
                ),
                // The area aligns like its integers: exactly `unit` up to 8 bytes, and 16 for an
                // `i128`, which older x86-64 LLVM aligns to 8.
                UnionLayout::General { unit, units } => aggregate(
                    &mut [
                        tag,
                        (
                            unit * units,
                            if cap_wide_align && unit == 16 {
                                8
                            } else {
                                unit
                            },
                        ),
                    ]
                    .into_iter()
                    .chain(drop_flag(ty, module).map(|_| (1, 1))),
                ),
                UnionLayout::Niche { payload, .. } => {
                    compute_layout(&payload, module, ptr32, cap_wide_align)
                }
                UnionLayout::TagInPadding {
                    unit,
                    units,
                    flat_payload,
                    ..
                } => match flat_payload {
                    Some((payload, tag_field)) => {
                        let fields = flat_payload_field_types(&payload, module);
                        let mut sizes = Vec::with_capacity(fields.len() + 1);
                        for (index, field) in fields.iter().enumerate() {
                            if index == tag_field {
                                sizes.push(tag);
                            }
                            sizes.push(compute_layout(field, module, ptr32, cap_wide_align));
                        }
                        if tag_field == fields.len() {
                            sizes.push(tag);
                        }
                        aggregate(&mut sizes.into_iter())
                    }
                    None => (
                        unit * units,
                        if cap_wide_align && unit == 16 {
                            8
                        } else {
                            unit
                        },
                    ),
                },
            }
        }
        Type::Error
        | Type::Variable(_)
        | Type::Infer(_)
        | Type::Partial(_)
        | Type::Application(..) => {
            unreachable!("erroneous and polymorphic types cannot reach LLVM")
        }
    }
}

pub(crate) fn union_layout(id: usize, arguments: &[Type], module: &CheckedModule) -> UnionLayout {
    memoized(
        module,
        id,
        arguments,
        |memo| &mut memo.unions,
        || work_out_union_layout(id, arguments, module),
    )
}

fn work_out_union_layout(id: usize, arguments: &[Type], module: &CheckedModule) -> UnionLayout {
    let cases = module.types().union_payloads(id, arguments);
    if let Some(niche) = niche_layout(id, arguments, &cases, module) {
        return niche;
    }
    let payloads: Vec<_> = cases.iter().flatten().cloned().collect();
    let Some(first) = payloads.first() else {
        // A Drop union keeps its live flag after the tag, so it is never a bare tag.
        return if module.unions[id].user_drop {
            UnionLayout::General { unit: 1, units: 0 }
        } else {
            UnionLayout::Enum
        };
    };
    let llvm = llvm_type(first, module);
    let same_llvm = payloads.iter().all(|ty| llvm_type(ty, module) == llvm);
    if let Some(packed) = tag_in_padding_layout(id, arguments, &cases, &payloads, same_llvm, module)
    {
        return packed;
    }
    if same_llvm {
        return UnionLayout::Common(first.clone());
    }
    let (bytes, alignment) = payloads.iter().map(|ty| storage_layout(ty, module)).fold(
        (0, 1),
        |(bytes, alignment): (usize, usize), (size, align)| (bytes.max(size), alignment.max(align)),
    );
    let unit = alignment.min(16);
    UnionLayout::General {
        unit,
        units: bytes.div_ceil(unit),
    }
}

/// Physical field types of a non-packed `Tuple` or `Record` payload flattened by `TagInPadding`.
pub(crate) fn flat_payload_field_types(ty: &Type, module: &CheckedModule) -> Vec<Type> {
    match ty {
        Type::Tuple(elements) => elements.to_vec(),
        Type::Record(..) => physical_fields(ty, module)
            .into_iter()
            .map(|(_, field)| field)
            .collect(),
        _ => unreachable!("flat_payload is always a non-packed Tuple or Record"),
    }
}

/// Discovers the best provably invalid bit pattern inside `ty` on the active target, recursing
/// through tuples, non-packed records, and inner non-`user_drop` unions with cycle protection
/// (PM28 Phase 1). Candidate order is deterministic: largest niche capacity first, tie-breaking by
/// smallest byte offset, then lexicographically smallest `field_path`.
pub(crate) fn type_niche(ty: &Type, module: &CheckedModule) -> Option<NicheInfo> {
    let mut visiting = Vec::new();
    type_niche_inner(ty, module, &mut visiting, 0)
}

fn type_niche_inner(
    ty: &Type,
    module: &CheckedModule,
    visiting: &mut Vec<Type>,
    depth: usize,
) -> Option<NicheInfo> {
    if depth > 32 || visiting.contains(ty) {
        return None;
    }
    let ptr32 = ptr32_target();
    let ptr_size = if ptr32 { 4usize } else { 8 };
    match ty {
        Type::Bool => Some(NicheInfo {
            byte_offset: 0,
            field_path: Vec::new(),
            kind: NicheKind::ByteRange {
                unused_start: 2,
                unused_count: 254,
                is_bool: true,
            },
        }),
        Type::String | Type::Utf8String | Type::Array(_) => Some(NicheInfo {
            byte_offset: ptr_size.next_multiple_of(8),
            field_path: vec![1],
            kind: NicheKind::NegativeLength { base: -1 },
        }),
        Type::Reference(inner, false) if **inner == Type::Utf8String => Some(NicheInfo {
            byte_offset: ptr_size.next_multiple_of(8),
            field_path: vec![1],
            kind: NicheKind::NegativeLength { base: -1 },
        }),
        // A reference to a slice is a pointer and a length, which is not a null-pointer niche.
        // Disable NullPointer niches on all WebAssembly targets (both wasm32 and wasm64), where
        // linear memory address 0 can be valid.
        Type::Reference(..) if !ty.is_descriptor_ref() && !webassembly() => Some(NicheInfo {
            byte_offset: 0,
            field_path: Vec::new(),
            kind: NicheKind::NullPointer,
        }),
        // NS01: native extern handles are non-null, so Maybe<H> is a single ptr with null = None.
        Type::Handle(..) if !webassembly() => Some(NicheInfo {
            byte_offset: 0,
            field_path: Vec::new(),
            kind: NicheKind::NullPointer,
        }),
        Type::Function(..) | Type::Once(_) => Some(NicheInfo {
            byte_offset: 0,
            field_path: vec![0],
            kind: NicheKind::NullDescriptor,
        }),
        Type::Union(..) if module.types().recursive(ty) => {
            if !webassembly() && super::recursive::empty_case(ty, module).is_none() {
                Some(NicheInfo {
                    byte_offset: 0,
                    field_path: Vec::new(),
                    kind: NicheKind::NullPointer,
                })
            } else {
                None
            }
        }
        Type::Union(id, arguments) => {
            if module.unions[*id].user_drop {
                return None;
            }
            let cases = module.unions[*id].cases.len();
            if cases == 0 || cases >= 256 {
                return None;
            }
            visiting.push(ty.clone());
            let inner_layout = union_layout(*id, arguments, module);
            visiting.pop();
            match inner_layout {
                UnionLayout::Enum => Some(NicheInfo {
                    byte_offset: 0,
                    field_path: Vec::new(),
                    kind: NicheKind::ByteRange {
                        unused_start: cases as u8,
                        unused_count: (256 - cases) as u8,
                        is_bool: false,
                    },
                }),
                UnionLayout::Common(_) | UnionLayout::General { .. } => Some(NicheInfo {
                    byte_offset: 0,
                    field_path: vec![0],
                    kind: NicheKind::ByteRange {
                        unused_start: cases as u8,
                        unused_count: (256 - cases) as u8,
                        is_bool: false,
                    },
                }),
                UnionLayout::TagInPadding {
                    tag_offset,
                    flat_payload: Some((_, tag_field)),
                    ..
                } => Some(NicheInfo {
                    byte_offset: tag_offset,
                    field_path: vec![tag_field],
                    kind: NicheKind::ByteRange {
                        unused_start: cases as u8,
                        unused_count: (256 - cases) as u8,
                        is_bool: false,
                    },
                }),
                UnionLayout::TagInPadding {
                    flat_payload: None, ..
                } => None,
                UnionLayout::Niche { niche, nullary, .. } => {
                    let used = nullary.len();
                    match niche.kind {
                        NicheKind::ByteRange {
                            unused_start,
                            unused_count,
                            ..
                        } if used < usize::from(unused_count) => Some(NicheInfo {
                            byte_offset: niche.byte_offset,
                            field_path: niche.field_path,
                            // Inner niche union already widened any `i1` leaf to `i8`.
                            kind: NicheKind::ByteRange {
                                unused_start: unused_start + used as u8,
                                unused_count: unused_count - used as u8,
                                is_bool: false,
                            },
                        }),
                        NicheKind::NegativeLength { base }
                            if base
                                .checked_sub(used as i64)
                                .is_some_and(|b| b > i64::MIN + 256) =>
                        {
                            Some(NicheInfo {
                                byte_offset: niche.byte_offset,
                                field_path: niche.field_path,
                                kind: NicheKind::NegativeLength {
                                    base: base - used as i64,
                                },
                            })
                        }
                        NicheKind::IntRange(int_niche) if used < int_niche.capacity() => {
                            let new_start = int_niche.sentinel_start + used as i128;
                            let new_count = int_niche.sentinel_count - used as u64;
                            let uses_zero = new_start <= 0 && new_start + i128::from(new_count) > 0;
                            Some(NicheInfo {
                                byte_offset: niche.byte_offset,
                                field_path: niche.field_path,
                                kind: NicheKind::IntRange(crate::refinement::IntNiche {
                                    bits: int_niche.bits,
                                    signed: int_niche.signed,
                                    sentinel_start: new_start,
                                    sentinel_count: new_count,
                                    uses_zero,
                                }),
                            })
                        }
                        _ => None,
                    }
                }
            }
        }
        Type::Tuple(elements) => {
            visiting.push(ty.clone());
            let mut offset = 0usize;
            let mut best: Option<NicheInfo> = None;
            let types = module.types();
            for (slot, element) in elements.iter().enumerate() {
                let (size, align) = compute_layout(element, module, ptr32, false);
                offset = offset.next_multiple_of(align);
                if let Some(mut inner) = type_niche_inner(element, module, visiting, depth + 1) {
                    // Partial moves zero a moved field in place; if a null-encoded niche field is
                    // zeroed while a sibling still needs Drop, the enclosing union's tag would flip
                    // to nullary and skip dropping the live sibling at scope exit.
                    let blocked_by_sibling_drop = matches!(
                        inner.kind,
                        NicheKind::NullPointer
                            | NicheKind::NullDescriptor
                            | NicheKind::IntRange(crate::refinement::IntNiche {
                                uses_zero: true,
                                ..
                            })
                    ) && elements
                        .iter()
                        .enumerate()
                        .any(|(other, elem)| other != slot && elem.needs_drop(&types));
                    if !blocked_by_sibling_drop {
                        inner.byte_offset += offset;
                        inner.field_path.insert(0, slot);
                        pick_better_niche(&mut best, inner);
                    }
                }
                offset += size;
            }
            visiting.pop();
            best
        }
        Type::Record(id, _) => {
            let record = &module.records[*id];
            if record.packed.is_some() || record.opaque() {
                return None;
            }
            visiting.push(ty.clone());
            let fields = physical_fields(ty, module);
            let mut offset = 0usize;
            let mut best: Option<NicheInfo> = None;
            let types = module.types();
            for (slot, (_, field_ty)) in fields.iter().enumerate() {
                let (size, align) = compute_layout(field_ty, module, ptr32, false);
                offset = offset.next_multiple_of(align);
                if let Some(mut inner) = type_niche_inner(field_ty, module, visiting, depth + 1) {
                    let blocked_by_sibling_drop = matches!(
                        inner.kind,
                        NicheKind::NullPointer
                            | NicheKind::NullDescriptor
                            | NicheKind::IntRange(crate::refinement::IntNiche {
                                uses_zero: true,
                                ..
                            })
                    ) && fields
                        .iter()
                        .enumerate()
                        .any(|(other, (_, other_ty))| other != slot && other_ty.needs_drop(&types));
                    if !blocked_by_sibling_drop {
                        inner.byte_offset += offset;
                        inner.field_path.insert(0, slot);
                        pick_better_niche(&mut best, inner);
                    }
                }
                offset += size;
            }
            visiting.pop();
            best
        }
        _ => None,
    }
}

fn pick_better_niche(best: &mut Option<NicheInfo>, candidate: NicheInfo) {
    let replace = match best {
        None => true,
        Some(current) => {
            (
                std::cmp::Reverse(candidate.kind.capacity()),
                candidate.byte_offset,
                &candidate.field_path,
            ) < (
                std::cmp::Reverse(current.kind.capacity()),
                current.byte_offset,
                &current.field_path,
            )
        }
    };
    if replace {
        *best = Some(candidate);
    }
}

/// The niche layout of union `id` at `arguments`, if it has one (PM01 + PM28 Phase 1):
/// non-recursive, non-`user_drop`, exactly 1 non-trivial payload case and `K >= 1` nullary (or
/// `unit`-payload) cases, where the payload exposes a provably invalid bit pattern with capacity
/// `>= K`.
fn niche_layout(
    id: usize,
    arguments: &[Type],
    cases: &[Option<Type>],
    module: &CheckedModule,
) -> Option<UnionLayout> {
    if module.unions[id].user_drop || module.types().recursive(&Type::Union(id, arguments.into())) {
        return None;
    }
    let mut payload_case: Option<(usize, &Type)> = None;
    let mut nullary: Vec<(usize, bool)> = Vec::new();
    for (case_id, payload) in cases.iter().enumerate() {
        match payload {
            None => nullary.push((case_id, false)),
            Some(Type::Unit) => nullary.push((case_id, true)),
            Some(ty) => {
                if payload_case.is_some() {
                    return None;
                }
                payload_case = Some((case_id, ty));
            }
        }
    }
    let (some, payload) = payload_case?;
    if nullary.is_empty() {
        return None;
    }
    let niche = module.unions[id]
        .payload_niche
        .and_then(|int_niche| {
            matches!(
                payload,
                Type::Integer(bits, signed) if *bits == int_niche.bits && *signed == int_niche.signed
            )
            .then_some(NicheInfo {
                byte_offset: 0,
                field_path: Vec::new(),
                kind: NicheKind::IntRange(int_niche),
            })
        })
        .or_else(|| type_niche(payload, module))?;
    if niche.kind.capacity() < nullary.len() {
        return None;
    }
    Some(UnionLayout::Niche {
        niche,
        payload: payload.clone(),
        some,
        nullary: nullary.into_boxed_slice(),
    })
}

/// Marks every non-padding byte of `ty` placed at `base` as `true` in `live`.
/// Runtime aggregates (`string`, `[T]`, `Vec`, `List`, `Function`, `Dyn`), `user_drop` records,
/// non-user stdlib records, and inner unions are marked completely live so outer tags never
/// overlap storage that runtime helpers or whole-value copies touch.
fn mark_live_bytes(
    ty: &Type,
    base: usize,
    live: &mut [bool],
    module: &CheckedModule,
    ptr32: bool,
    cap_wide_align: bool,
) {
    let (size, _) = compute_layout(ty, module, ptr32, cap_wide_align);
    let mark_all = |live: &mut [bool]| {
        let end = (base + size).min(live.len());
        for byte in &mut live[base..end] {
            *byte = true;
        }
    };
    match ty {
        Type::Tuple(elements) => {
            let mut offset = 0usize;
            for element in elements {
                let (sz, align) = compute_layout(element, module, ptr32, cap_wide_align);
                offset = offset.next_multiple_of(align);
                mark_live_bytes(element, base + offset, live, module, ptr32, cap_wide_align);
                offset += sz;
            }
        }
        Type::Record(id, _) => {
            let record = &module.records[*id];
            if record.packed.is_some()
                || record.user_drop
                || record.origin != ModuleOrigin::User
                || record.opaque()
            {
                mark_all(live);
                return;
            }
            let mut offset = 0usize;
            for (_, field) in physical_fields(ty, module) {
                let (sz, align) = compute_layout(&field, module, ptr32, cap_wide_align);
                offset = offset.next_multiple_of(align);
                mark_live_bytes(&field, base + offset, live, module, ptr32, cap_wide_align);
                offset += sz;
            }
        }
        // `FixedArray` can be borrowed as `ref mut [T..]` and mutated via `Array.copy_within` /
        // `Array.blit` / `Array.swap_in` / `Array.write` / `Array.fill` (`memcpy`/`store` of whole
        // elements), so all of its bytes are live and never hold an outer union tag.
        _ => mark_all(live),
    }
}

/// Whether `ty` is a `Tuple` or non-packed plain user `Record` containing any internal or trailing
/// padding bytes (used by `store_preserving_padding` so writing through a `ref mut T` never
/// clobbers an outer union's tag stored in padding).
pub(crate) fn type_has_padding(ty: &Type, module: &CheckedModule) -> bool {
    let ptr32 = ptr32_target();
    let (size, _) = compute_layout(ty, module, ptr32, false);
    if size == 0 || size > 4096 {
        return false;
    }
    match ty {
        Type::Tuple(_) => {}
        Type::Record(id, _) => {
            let record = &module.records[*id];
            if record.packed.is_some()
                || record.user_drop
                || record.origin != ModuleOrigin::User
                || record.opaque()
            {
                return false;
            }
        }
        _ => return false,
    }
    let mut live = vec![false; size];
    mark_live_bytes(ty, 0, &mut live, module, ptr32, false);
    live.into_iter().any(|b| !b)
}

/// Evaluates whether placing the `i8`/`i16` tag of non-`user_drop`, non-recursive union `id`
/// inside shared payload padding reduces its aligned size (PM28 Phase 2).
fn tag_in_padding_layout(
    id: usize,
    arguments: &[Type],
    cases: &[Option<Type>],
    payloads: &[Type],
    same_llvm: bool,
    module: &CheckedModule,
) -> Option<UnionLayout> {
    if module.unions[id].user_drop || module.types().recursive(&Type::Union(id, arguments.into())) {
        return None;
    }
    let tw = tag_bytes(cases.len());
    if tw > 2 {
        return None;
    }
    let ptr32 = ptr32_target();

    // Fast path for single-LLVM-type payloads (`Common` candidates such as `OnePassTrans` or
    // `Maybe<(i64 * i32)>`): insert `iT` between adjacent physical fields (or at the tail) of a
    // non-packed plain `Tuple`/`Record` where padding holds `iT` without moving any field offset.
    if same_llvm {
        let payload = &payloads[0];
        let eligible = match payload {
            Type::Tuple(elements) => !elements.is_empty(),
            Type::Record(rec_id, _) => {
                let record = &module.records[*rec_id];
                record.packed.is_none()
                    && !record.user_drop
                    && record.origin == ModuleOrigin::User
                    && !record.opaque()
                    && !record.fields.is_empty()
            }
            _ => false,
        };
        if !eligible {
            return None;
        }
        let (p_size, p_align) = compute_layout(payload, module, ptr32, false);
        let baseline_size =
            (tw.next_multiple_of(p_align) + p_size).next_multiple_of(p_align.max(tw));
        // Keep the same `<= 4096` byte cap as `type_has_padding` and the multi-payload path so
        // `rewrite_large_aggregates` never turns a `ref mut Payload` store into `@llvm.memcpy`.
        if p_size == 0 || p_size > 4096 || p_size >= baseline_size {
            return None;
        }
        let fields = flat_payload_field_types(payload, module);
        // Compute each field's `(offset, end)` once per `cap_wide` in O(N), then scan candidate
        // insertion slots `k` in `1..=fields.len()` in O(N) total.
        let find_slot = |cap_wide: bool| -> Vec<Option<usize>> {
            let mut offsets = Vec::with_capacity(fields.len());
            let mut ends = Vec::with_capacity(fields.len());
            let mut cur = 0usize;
            let mut max_align = tw;
            for field in &fields {
                let (sz, align) = compute_layout(field, module, ptr32, cap_wide);
                cur = cur.next_multiple_of(align);
                offsets.push(cur);
                cur += sz;
                ends.push(cur);
                max_align = max_align.max(align);
            }
            let base_size = cur.next_multiple_of(max_align);
            (1..=fields.len())
                .map(|k| {
                    let aligned_tag = ends[k - 1].next_multiple_of(tw);
                    let limit = if k < fields.len() {
                        offsets[k]
                    } else {
                        base_size
                    };
                    (aligned_tag + tw <= limit).then_some(aligned_tag)
                })
                .collect()
        };
        let slots_full = find_slot(false);
        let slots_cap = find_slot(true);
        for (idx, (tag_off, tag_off_cap)) in slots_full.into_iter().zip(slots_cap).enumerate() {
            if let (Some(tag_off), Some(tag_off_cap)) = (tag_off, tag_off_cap)
                && tag_off == tag_off_cap
            {
                let unit = p_align.min(16);
                return Some(UnionLayout::TagInPadding {
                    unit,
                    units: p_size.div_ceil(unit),
                    tag_offset: tag_off,
                    flat_payload: Some((payload.clone(), idx + 1)),
                });
            }
        }
        return None;
    }

    // Multi-payload union (`General` candidate): check if every payload case leaves the same
    // aligned `[tag_offset .. tag_offset + tw)` padding window free within `max_size`.
    let (bytes, alignment) = payloads
        .iter()
        .map(|ty| compute_layout(ty, module, ptr32, false))
        .fold((0usize, 1usize), |(b, a), (sz, al)| (b.max(sz), a.max(al)));
    let unit = alignment.min(16);
    let units = bytes.div_ceil(unit);
    let packed_size = unit * units;
    let baseline_size = (tw.next_multiple_of(unit) + packed_size).next_multiple_of(unit.max(tw));
    if packed_size >= baseline_size || packed_size == 0 || packed_size > 4096 {
        return None;
    }
    let mut live = vec![false; packed_size];
    for payload in payloads {
        mark_live_bytes(payload, 0, &mut live, module, ptr32, false);
        mark_live_bytes(payload, 0, &mut live, module, ptr32, true);
    }
    let mut tag_offset = 0usize;
    while tag_offset + tw <= packed_size {
        if live[tag_offset..tag_offset + tw].iter().all(|&b| !b) {
            return Some(UnionLayout::TagInPadding {
                unit,
                units,
                tag_offset,
                flat_payload: None,
            });
        }
        tag_offset += tw;
    }
    None
}

/// Formats an LLVM struct type identical to `ty` except replacing the `i1` leaf along `field_path`
/// with `i8`, preserving every byte offset while allowing byte values `>= 2` without `i1` poison.
pub(super) fn widened_bool_llvm_type(
    ty: &Type,
    field_path: &[usize],
    module: &CheckedModule,
) -> String {
    if field_path.is_empty() {
        debug_assert_eq!(*ty, Type::Bool);
        return "i8".into();
    }
    let (first, rest) = (field_path[0], &field_path[1..]);
    match ty {
        Type::Tuple(elements) => {
            let parts: Vec<String> = elements
                .iter()
                .enumerate()
                .map(|(idx, elem)| {
                    if idx == first {
                        widened_bool_llvm_type(elem, rest, module)
                    } else {
                        llvm_type(elem, module)
                    }
                })
                .collect();
            format!("{{ {} }}", parts.join(", "))
        }
        Type::Record(..) => {
            let fields = physical_fields(ty, module);
            let mut parts: Vec<String> = fields
                .iter()
                .enumerate()
                .map(|(slot, (_, field))| {
                    if slot == first {
                        widened_bool_llvm_type(field, rest, module)
                    } else {
                        llvm_type(field, module)
                    }
                })
                .collect();
            if drop_flag(ty, module).is_some() {
                parts.push("i8".into());
            }
            format!("{{ {} }}", parts.join(", "))
        }
        _ => unreachable!("only Tuple and Record propagate an inner bool niche"),
    }
}

/// Formats the LLVM constant aggregate (without leading type) for nullary encoding `slot` of a
/// `UnionLayout::Niche` union whose payload type is `payload` and whose niche is `niche`.
pub(super) fn niche_nullary_constant(
    payload: &Type,
    niche: &NicheInfo,
    slot: usize,
    module: &CheckedModule,
) -> String {
    if niche.field_path.is_empty() {
        return niche.scalar_nullary_const(slot);
    }
    if matches!(
        niche.kind,
        NicheKind::NullPointer | NicheKind::NullDescriptor
    ) {
        return "zeroinitializer".into();
    }
    niche_constant_at_path(payload, &niche.field_path, niche, slot, module)
}

fn niche_constant_at_path(
    ty: &Type,
    path: &[usize],
    niche: &NicheInfo,
    slot: usize,
    module: &CheckedModule,
) -> String {
    if path.is_empty() {
        return niche.scalar_nullary_const(slot);
    }
    let (first, rest) = (path[0], &path[1..]);
    match ty {
        Type::String | Type::Utf8String | Type::Array(_) => {
            debug_assert_eq!(first, 1);
            debug_assert!(rest.is_empty());
            format!("{{ ptr null, i64 {} }}", niche.scalar_nullary_const(slot))
        }
        Type::Reference(inner, false) if **inner == Type::Utf8String => {
            debug_assert_eq!(first, 1);
            debug_assert!(rest.is_empty());
            format!("{{ ptr null, i64 {} }}", niche.scalar_nullary_const(slot))
        }
        Type::Tuple(elements) => {
            let parts: Vec<String> = elements
                .iter()
                .enumerate()
                .map(|(idx, elem)| {
                    if idx == first {
                        let elem_ty = if niche.kind.is_bool() {
                            widened_bool_llvm_type(elem, rest, module)
                        } else {
                            llvm_type(elem, module)
                        };
                        format!(
                            "{elem_ty} {}",
                            niche_constant_at_path(elem, rest, niche, slot, module)
                        )
                    } else {
                        format!("{} zeroinitializer", llvm_type(elem, module))
                    }
                })
                .collect();
            format!("{{ {} }}", parts.join(", "))
        }
        Type::Record(..) => {
            let fields = physical_fields(ty, module);
            let mut parts: Vec<String> = fields
                .iter()
                .enumerate()
                .map(|(idx, (_, field))| {
                    if idx == first {
                        let field_ty = if niche.kind.is_bool() {
                            widened_bool_llvm_type(field, rest, module)
                        } else {
                            llvm_type(field, module)
                        };
                        format!(
                            "{field_ty} {}",
                            niche_constant_at_path(field, rest, niche, slot, module)
                        )
                    } else {
                        format!("{} zeroinitializer", llvm_type(field, module))
                    }
                })
                .collect();
            if drop_flag(ty, module).is_some() {
                parts.push("i8 0".into());
            }
            format!("{{ {} }}", parts.join(", "))
        }
        Type::Union(id, arguments) => {
            let inner_layout = union_layout(*id, arguments, module);
            match inner_layout {
                UnionLayout::Enum => niche.scalar_nullary_const(slot),
                UnionLayout::Common(inner_payload) => {
                    debug_assert_eq!(first, 0);
                    debug_assert!(rest.is_empty());
                    format!(
                        "{{ {} {}, {} zeroinitializer }}",
                        tag_type(ty, module),
                        niche.scalar_nullary_const(slot),
                        llvm_type(&inner_payload, module)
                    )
                }
                UnionLayout::General { unit, units } => {
                    debug_assert_eq!(first, 0);
                    debug_assert!(rest.is_empty());
                    format!(
                        "{{ {} {}, {} zeroinitializer }}",
                        tag_type(ty, module),
                        niche.scalar_nullary_const(slot),
                        UnionLayout::area(unit, units)
                    )
                }
                UnionLayout::TagInPadding {
                    flat_payload: Some((inner_payload, tag_field)),
                    ..
                } => {
                    debug_assert_eq!(first, tag_field);
                    debug_assert!(rest.is_empty());
                    let fields = flat_payload_field_types(&inner_payload, module);
                    let mut parts = Vec::with_capacity(fields.len() + 1);
                    for (idx, f) in fields.iter().enumerate() {
                        if idx == tag_field {
                            parts.push(format!(
                                "{} {}",
                                tag_type(ty, module),
                                niche.scalar_nullary_const(slot)
                            ));
                        }
                        parts.push(format!("{} zeroinitializer", llvm_type(f, module)));
                    }
                    if tag_field == fields.len() {
                        parts.push(format!(
                            "{} {}",
                            tag_type(ty, module),
                            niche.scalar_nullary_const(slot)
                        ));
                    }
                    format!("{{ {} }}", parts.join(", "))
                }
                UnionLayout::Niche {
                    niche: inner_niche,
                    payload: inner_payload,
                    ..
                } => {
                    let next_niche = NicheInfo {
                        byte_offset: niche.byte_offset,
                        field_path: path.to_vec(),
                        kind: match niche.kind {
                            NicheKind::ByteRange {
                                unused_start,
                                unused_count,
                                ..
                            } => NicheKind::ByteRange {
                                unused_start,
                                unused_count,
                                is_bool: inner_niche.kind.is_bool(),
                            },
                            other => other,
                        },
                    };
                    niche_constant_at_path(&inner_payload, path, &next_niche, slot, module)
                }
                UnionLayout::TagInPadding {
                    flat_payload: None, ..
                } => unreachable!("word-backed TagInPadding exposes no inner niche"),
            }
        }
        _ => unreachable!("unexpected type along niche field_path: {ty:?}"),
    }
}

/// The body of the LLVM type definition of the non-recursive union `ty`.
pub(super) fn union_body(ty: &Type, module: &CheckedModule) -> String {
    let Type::Union(id, arguments) = ty else {
        unreachable!("only union types are defined here")
    };
    let tag = tag_type(ty, module);
    let flag = if drop_flag(ty, module).is_some() {
        ", i8"
    } else {
        ""
    };
    match union_layout(*id, arguments, module) {
        UnionLayout::Enum => tag.into(),
        UnionLayout::Common(payload) => {
            format!("{{ {tag}, {}{flag} }}", llvm_type(&payload, module))
        }
        UnionLayout::General { unit, units } => {
            format!("{{ {tag}, {}{flag} }}", UnionLayout::area(unit, units))
        }
        UnionLayout::Niche { niche, payload, .. } if niche.needs_widened_type() => {
            widened_bool_llvm_type(&payload, &niche.field_path, module)
        }
        UnionLayout::Niche { .. } => {
            unreachable!("non-widened niche union reuses its payload or i8 directly")
        }
        UnionLayout::TagInPadding {
            unit,
            units,
            flat_payload,
            ..
        } => match flat_payload {
            Some((payload, tag_field)) => {
                let fields = flat_payload_field_types(&payload, module);
                let mut parts = Vec::with_capacity(fields.len() + 1);
                for (index, field) in fields.iter().enumerate() {
                    if index == tag_field {
                        parts.push(tag.into());
                    }
                    parts.push(llvm_type(field, module));
                }
                if tag_field == fields.len() {
                    parts.push(tag.into());
                }
                format!("{{ {} }}", parts.join(", "))
            }
            None => format!("{{ {} }}", UnionLayout::area(unit, units)),
        },
    }
}

/// The type of the payload storage that ends the node of the recursive union `ty`.
pub(super) fn node_region(ty: &Type, module: &CheckedModule) -> String {
    let Type::Union(id, arguments) = ty else {
        unreachable!("only union types have nodes")
    };
    match union_layout(*id, arguments, module) {
        UnionLayout::Enum => "i8".into(),
        UnionLayout::Common(payload) => llvm_type(&payload, module),
        UnionLayout::General { unit, units } => UnionLayout::area(unit, units),
        UnionLayout::Niche { .. } | UnionLayout::TagInPadding { .. } => {
            unreachable!("a recursive union uses neither niche nor tag-in-padding")
        }
    }
}

/// The index of the live flag (`i8 1`) that follows the fields of a Drop record, or the tag and
/// payload of a non-recursive Drop union. Moved-out storage is zero, which clears the flag, so
/// the drop glue skips the user drop there (B07). Recursive Drop unions use a null node instead.
pub(crate) fn drop_flag(ty: &Type, module: &CheckedModule) -> Option<usize> {
    match ty {
        Type::Record(id, _) if module.records[*id].user_drop => {
            Some(module.records[*id].fields.len())
        }
        Type::Union(id, _) if module.unions[*id].user_drop && !module.types().recursive(ty) => {
            Some(2)
        }
        _ => None,
    }
}

/// The position in the LLVM type of each logical field of the record `id` at `arguments`:
/// `slots[index]` is where field `index` lives (PM01 D7, D8). `None` keeps the declared order.
/// Every reader and writer of a field goes through `field_slot`, so the layout of a record is
/// decided here and nowhere else, and everything the program can observe (the order of
/// evaluation, drops and clones, the derived comparison, hash and display, the debug info and the
/// C struct of a public record) stays in the declared order.
///
/// A record of the user's program stores its fields by decreasing alignment when that makes the
/// model of its size (`layout_bound`) strictly smaller; fields of one alignment keep their declared
/// order, and the live flag of a Drop record stays last. A record of the standard library keeps its
/// order: the runtime and hand-written IR index it (`Seq`, `Mutex`, `DataChannel`, `Matrix`, ...).
pub(crate) fn record_slots(
    id: usize,
    arguments: &[Type],
    module: &CheckedModule,
) -> Option<Rc<[usize]>> {
    let record = &module.records[id];
    if record.origin != ModuleOrigin::User || record.fields.len() < 2 {
        return None;
    }
    memoized(
        module,
        id,
        arguments,
        |memo| &mut memo.records,
        || {
            let fields: Vec<_> = module
                .types()
                .record_fields(id, arguments)
                .iter()
                .map(|ty| layout_bound(ty, module, false))
                .collect();
            place_fields(&fields, record.user_drop)
        },
    )
}

/// The slots that store `fields`, each the `(size, alignment)` model of a field in declared order,
/// by decreasing alignment, or `None` when that takes no fewer bytes than the declared order.
/// `flag` adds the live flag of a Drop record after the fields.
fn place_fields(fields: &[(usize, usize)], flag: bool) -> Option<Rc<[usize]>> {
    let size = |order: &mut dyn Iterator<Item = usize>| {
        aggregate(
            &mut order
                .map(|index| fields[index])
                .chain(flag.then_some((1, 1))),
        )
        .0
    };
    let mut order: Vec<usize> = (0..fields.len()).collect();
    // The sort is stable.
    order.sort_by_key(|&index| std::cmp::Reverse(fields[index].1));
    if size(&mut order.iter().copied()) >= size(&mut (0..fields.len())) {
        return None;
    }
    let mut slots = vec![0; fields.len()];
    for (slot, index) in order.into_iter().enumerate() {
        slots[index] = slot;
    }
    Some(slots.into())
}

/// The position in the LLVM type of the field `index` of the record `id` at `arguments`.
pub(crate) fn field_slot(
    id: usize,
    arguments: &[Type],
    module: &CheckedModule,
    index: usize,
) -> usize {
    record_slots(id, arguments, module).map_or(index, |slots| slots[index])
}

/// The fields of the record type `ty` as `(logical index, type)`, in the order of its LLVM type.
pub(super) fn physical_fields(ty: &Type, module: &CheckedModule) -> Vec<(usize, Type)> {
    let Type::Record(id, arguments) = ty else {
        unreachable!("only a record has fields in its type")
    };
    let mut fields: Vec<_> = module
        .types()
        .record_fields(*id, arguments)
        .into_iter()
        .enumerate()
        .collect();
    if let Some(slots) = record_slots(*id, arguments, module) {
        fields.sort_by_key(|&(index, _)| slots[index]);
    }
    fields
}

impl FunctionEmitter<'_, '_> {
    /// The position in the LLVM type of `ty` of its field `index`: a record may keep its fields
    /// out of order, while a tuple and every other aggregate keeps them as declared.
    pub(super) fn field_slot(&self, ty: &Type, index: usize) -> usize {
        match ty {
            Type::Record(id, arguments) => field_slot(*id, arguments, self.module, index),
            _ => index,
        }
    }

    pub(super) fn union_layout(&self, ty: &Type) -> UnionLayout {
        let Type::Union(id, arguments) = ty else {
            unreachable!("union layouts belong to union types")
        };
        union_layout(*id, arguments, self.module)
    }

    /// The payload storage of the union stored at `slot`, typed by each case's load or store.
    pub(super) fn payload_pointer(&mut self, ty: &Type, slot: &str) -> String {
        if self.module.types().recursive(ty) {
            let node = self.value(format!("load ptr, ptr {slot}"));
            return self.recursive_payload(ty, &node);
        }
        // A niche union or TagInPadding union places its payload at offset 0 of the union slot.
        if matches!(
            self.union_layout(ty),
            UnionLayout::Niche { .. } | UnionLayout::TagInPadding { .. }
        ) {
            return slot.to_owned();
        }
        self.value(format!(
            "getelementptr inbounds {}, ptr {slot}, i32 0, i32 1",
            self.ty(ty)
        ))
    }

    /// The payload storage of case `case_id` of the union stored at `slot`. For a `unit`-payload
    /// case encoded in a niche (such as `Result<bool, unit>.Error`), yields a fresh dummy `i8 0`
    /// slot so reading or mutating `ref mut unit` never touches the union's niche byte.
    pub(super) fn payload_pointer_for_case(
        &mut self,
        ty: &Type,
        slot: &str,
        case_id: usize,
    ) -> String {
        if !self.module.types().recursive(ty)
            && let UnionLayout::Niche { nullary, .. } = self.union_layout(ty)
            && nullary.iter().any(|&(c, is_unit)| c == case_id && is_unit)
        {
            return self.spill(&Type::Unit, "0");
        }
        self.payload_pointer(ty, slot)
    }

    /// Whether `ty` is `bool` or a `Tuple` / non-packed plain `Record` containing a `bool` leaf
    /// whose memory byte may be observed as `i8` by an enclosing `PM28` bool-niche union.
    fn type_contains_bool(ty: &Type, module: &CheckedModule) -> bool {
        fn visit(ty: &Type, module: &CheckedModule, depth: usize) -> bool {
            if depth > 32 {
                return false;
            }
            match ty {
                Type::Bool => true,
                Type::Tuple(elements) => elements.iter().any(|e| visit(e, module, depth + 1)),
                Type::Record(id, _) => {
                    let record = &module.records[*id];
                    if record.packed.is_some() || record.opaque() {
                        return false;
                    }
                    physical_fields(ty, module)
                        .iter()
                        .any(|(_, f)| visit(f, module, depth + 1))
                }
                _ => false,
            }
        }
        visit(ty, module, 0)
    }

    /// Builds the widened LLVM aggregate (with `i8` at `path` instead of `i1`) from a typed
    /// payload SSA `value`, explicitly zero-extending the `i1` bool leaf via `zext i1 ... to i8`
    /// so bits 1..7 of the niche byte are provably 0 under LLVM's memory model.
    fn widen_bool_value(
        &mut self,
        ty: &Type,
        value: &str,
        path: &[usize],
        widened_llvm: &str,
    ) -> String {
        if path.is_empty() {
            debug_assert_eq!(*ty, Type::Bool);
            return self.value(format!("zext i1 {value} to i8"));
        }
        let orig_llvm = self.ty(ty);
        let (first, rest) = (path[0], &path[1..]);
        match ty {
            Type::Tuple(elements) => {
                let mut acc = String::from("zeroinitializer");
                for (index, elem) in elements.iter().enumerate() {
                    let field_val =
                        self.value(format!("extractvalue {orig_llvm} {value}, {index}"));
                    let (out_ty, out_val) = if index == first {
                        let child_wide = widened_bool_llvm_type(elem, rest, self.module);
                        let widened = self.widen_bool_value(elem, &field_val, rest, &child_wide);
                        (child_wide, widened)
                    } else {
                        (self.ty(elem), field_val)
                    };
                    acc = self.value(format!(
                        "insertvalue {widened_llvm} {acc}, {out_ty} {out_val}, {index}"
                    ));
                }
                acc
            }
            Type::Record(..) => {
                let fields = physical_fields(ty, self.module);
                let mut acc = String::from("zeroinitializer");
                for (slot_idx, (_, field_ty)) in fields.iter().enumerate() {
                    let field_val =
                        self.value(format!("extractvalue {orig_llvm} {value}, {slot_idx}"));
                    let (out_ty, out_val) = if slot_idx == first {
                        let child_wide = widened_bool_llvm_type(field_ty, rest, self.module);
                        let widened =
                            self.widen_bool_value(field_ty, &field_val, rest, &child_wide);
                        (child_wide, widened)
                    } else {
                        (self.ty(field_ty), field_val)
                    };
                    acc = self.value(format!(
                        "insertvalue {widened_llvm} {acc}, {out_ty} {out_val}, {slot_idx}"
                    ));
                }
                if let Some(flag_slot) = drop_flag(ty, self.module) {
                    let flag_val =
                        self.value(format!("extractvalue {orig_llvm} {value}, {flag_slot}"));
                    acc = self.value(format!(
                        "insertvalue {widened_llvm} {acc}, i8 {flag_val}, {flag_slot}"
                    ));
                }
                acc
            }
            _ => unreachable!("only Tuple and Record propagate an inner bool niche"),
        }
    }

    /// Stores `value` of type `ty` into `slot` without touching any internal or trailing padding
    /// bytes of `Tuple` or non-packed plain user `Record` values, and stores `Type::Bool` leaves
    /// via explicit `zext i1 ... to i8` + `store i8` so writing through `ref mut Payload` never
    /// clobbers a `TagInPadding` tag or leaves unspecified upper bits in a bool-niche byte (PM28).
    pub(super) fn store_preserving_padding(&mut self, ty: &Type, value: &str, slot: &str) {
        if *ty == Type::Bool {
            if value == "zeroinitializer" {
                self.instruction(format!("store i8 0, ptr {slot}"));
            } else {
                let byte = self.value(format!("zext i1 {value} to i8"));
                self.instruction(format!("store i8 {byte}, ptr {slot}"));
            }
            return;
        }
        if !type_has_padding(ty, self.module) && !Self::type_contains_bool(ty, self.module) {
            self.instruction(format!("store {} {value}, ptr {slot}", self.ty(ty)));
            return;
        }
        let llvm = self.ty(ty);
        match ty {
            Type::Tuple(elements) => {
                for (index, element) in elements.iter().enumerate() {
                    let field_val = if value == "zeroinitializer" {
                        "zeroinitializer".into()
                    } else {
                        self.value(format!("extractvalue {llvm} {value}, {index}"))
                    };
                    let field_ptr = self.value(format!(
                        "getelementptr inbounds {llvm}, ptr {slot}, i32 0, i32 {index}"
                    ));
                    self.store_preserving_padding(element, &field_val, &field_ptr);
                }
            }
            Type::Record(..) => {
                let fields = physical_fields(ty, self.module);
                for (slot_idx, (_, field_ty)) in fields.into_iter().enumerate() {
                    let field_val = if value == "zeroinitializer" {
                        "zeroinitializer".into()
                    } else {
                        self.value(format!("extractvalue {llvm} {value}, {slot_idx}"))
                    };
                    let field_ptr = self.value(format!(
                        "getelementptr inbounds {llvm}, ptr {slot}, i32 0, i32 {slot_idx}"
                    ));
                    self.store_preserving_padding(&field_ty, &field_val, &field_ptr);
                }
                if let Some(flag_slot) = drop_flag(ty, self.module) {
                    let flag_val = if value == "zeroinitializer" {
                        "0".into()
                    } else {
                        self.value(format!("extractvalue {llvm} {value}, {flag_slot}"))
                    };
                    let flag_ptr = self.value(format!(
                        "getelementptr inbounds {llvm}, ptr {slot}, i32 0, i32 {flag_slot}"
                    ));
                    self.instruction(format!("store i8 {flag_val}, ptr {flag_ptr}"));
                }
            }
            _ => {
                self.instruction(format!("store {llvm} {value}, ptr {slot}"));
            }
        }
    }

    /// Re-writes the discriminant tag of a `TagInPadding` union at `slot` after storing a payload.
    pub(super) fn rewrite_tag_if_in_padding(&mut self, ty: &Type, case_id: usize, slot: &str) {
        if self.module.types().recursive(ty) {
            return;
        }
        if let UnionLayout::TagInPadding {
            tag_offset,
            flat_payload,
            ..
        } = self.union_layout(ty)
        {
            let tag = tag_type(ty, self.module);
            let tag_ptr = match flat_payload {
                Some((_, tag_field)) => self.value(format!(
                    "getelementptr inbounds {}, ptr {slot}, i32 0, i32 {tag_field}",
                    self.ty(ty)
                )),
                None if tag_offset == 0 => slot.to_owned(),
                None => self.value(format!(
                    "getelementptr inbounds i8, ptr {slot}, i64 {tag_offset}"
                )),
            };
            self.instruction(format!("store {tag} {case_id}, ptr {tag_ptr}"));
        }
    }

    /// Writes the tag of case `case_id` to the union at `slot`, an aggregate, after the payload.
    pub(super) fn store_tag(&mut self, ty: &Type, case_id: usize, slot: &str) {
        if matches!(self.union_layout(ty), UnionLayout::TagInPadding { .. }) {
            self.rewrite_tag_if_in_padding(ty, case_id, slot);
        } else {
            let tag = self.value(format!(
                "getelementptr inbounds {}, ptr {slot}, i32 0, i32 0",
                self.ty(ty)
            ));
            let tag_ty = tag_type(ty, self.module);
            self.instruction(format!("store {tag_ty} {case_id}, ptr {tag}"));
        }
    }

    pub(super) fn construct(
        &mut self,
        ty: &Type,
        case_id: usize,
        payload: Option<&TypedExpr>,
    ) -> String {
        let payload = payload.map(|payload| (self.expression(payload), self.ty(&payload.ty)));
        self.construct_value(ty, case_id, payload)
    }

    /// The union value of case `case_id` with the payload `(value, llvm type)`: the one place that
    /// writes a tag.
    pub(super) fn construct_value(
        &mut self,
        ty: &Type,
        case_id: usize,
        payload: Option<(String, String)>,
    ) -> String {
        if self.module.types().recursive(ty) {
            return self.recursive_construct(ty, case_id, payload);
        }
        let layout = self.union_layout(ty);
        if let UnionLayout::Niche {
            niche,
            payload: payload_ty,
            some,
            nullary,
        } = &layout
        {
            if case_id == *some {
                let Some((value, _payload_llvm)) = payload else {
                    unreachable!("niche payload case carries a payload");
                };
                if niche.is_bare_bool() {
                    return self.value(format!("zext i1 {value} to i8"));
                }
                if niche.needs_widened_type() {
                    let llvm = self.ty(ty);
                    return self.widen_bool_value(payload_ty, &value, &niche.field_path, &llvm);
                }
                return value;
            }
            let slot_idx = nullary
                .iter()
                .position(|&(c, _)| c == case_id)
                .expect("case belongs to niche union");
            if niche.field_path.is_empty() {
                return niche.scalar_nullary_const(slot_idx);
            }
            if matches!(
                niche.kind,
                NicheKind::NullPointer | NicheKind::NullDescriptor
            ) {
                return "zeroinitializer".into();
            }
            if matches!(niche.kind, NicheKind::NegativeLength { .. }) && niche.field_path == [1] {
                return format!(
                    "{{ ptr null, i64 {} }}",
                    niche.scalar_nullary_const(slot_idx)
                );
            }
            let llvm = self.ty(ty);
            let scalar_ty = niche.scalar_llvm_type();
            let scalar_const = niche.scalar_nullary_const(slot_idx);
            let indices = niche
                .field_path
                .iter()
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            return self.value(format!(
                "insertvalue {llvm} zeroinitializer, {scalar_ty} {scalar_const}, {indices}"
            ));
        }
        if let UnionLayout::TagInPadding {
            unit,
            tag_offset,
            flat_payload,
            ..
        } = &layout
        {
            let llvm = self.ty(ty);
            let tag = tag_type(ty, self.module);
            if let Some((payload_ty, tag_field)) = flat_payload {
                let mut acc = if case_id == 0 {
                    "zeroinitializer".to_owned()
                } else {
                    self.value(format!(
                        "insertvalue {llvm} zeroinitializer, {tag} {case_id}, {tag_field}"
                    ))
                };
                if let Some((value, payload_llvm)) = payload {
                    let fields = flat_payload_field_types(payload_ty, self.module);
                    for (index, field_ty) in fields.iter().enumerate() {
                        let extracted =
                            self.value(format!("extractvalue {payload_llvm} {value}, {index}"));
                        let target_slot = if index < *tag_field { index } else { index + 1 };
                        acc = self.value(format!(
                            "insertvalue {llvm} {acc}, {} {extracted}, {target_slot}",
                            self.ty(field_ty)
                        ));
                    }
                }
                return acc;
            }
            if payload.is_none() {
                if case_id == 0 {
                    return "zeroinitializer".into();
                }
                if *unit <= 8 {
                    let word_idx = tag_offset / unit;
                    let byte_in_word = tag_offset % unit;
                    let word_val = (case_id as u64) << (8 * byte_in_word);
                    let word_ty = format!("i{}", 8 * unit);
                    return self.value(format!(
                        "insertvalue {llvm} zeroinitializer, {word_ty} {word_val}, 0, {word_idx}"
                    ));
                }
                let slot = self.slot(ty);
                self.instruction(format!("store {llvm} zeroinitializer, ptr {slot}"));
                self.rewrite_tag_if_in_padding(ty, case_id, &slot);
                return self.value(format!("load {llvm}, ptr {slot}"));
            }
            let (value, payload_type) = payload.unwrap();
            let slot = self.slot(ty);
            self.instruction(format!("store {llvm} zeroinitializer, ptr {slot}"));
            // Store payload FIRST, then write the tag strictly AFTER so payload padding never clobbers the tag.
            self.instruction(format!("store {payload_type} {value}, ptr {slot}"));
            self.rewrite_tag_if_in_padding(ty, case_id, &slot);
            return self.value(format!("load {llvm}, ptr {slot}"));
        }
        if !layout.is_aggregate() {
            // What is left is an enumeration, whose value is its tag.
            return case_id.to_string();
        }
        let llvm = self.ty(ty);
        let tag = tag_type(ty, self.module);
        let tagged = self.value(format!(
            "insertvalue {llvm} zeroinitializer, {tag} {case_id}, 0"
        ));
        let tagged = self.mark_live(ty, tagged);
        let Some((value, payload_type)) = payload else {
            return tagged;
        };
        if let UnionLayout::Common(_) = layout {
            return self.value(format!(
                "insertvalue {llvm} {tagged}, {payload_type} {value}, 1"
            ));
        }
        let slot = self.spill(ty, &tagged);
        let pointer = self.payload_pointer(ty, &slot);
        self.instruction(format!("store {payload_type} {value}, ptr {pointer}"));
        self.value(format!("load {llvm}, ptr {slot}"))
    }

    /// The value of the nullary case `name` of the union `ty`, built by its layout: a layout may
    /// encode the case in bytes other than zero, so the all-zero value is not `None`.
    pub(super) fn nullary_value(&mut self, ty: &Type, name: &str) -> String {
        let Type::Union(id, _) = ty else {
            unreachable!("cases belong to union types")
        };
        let case = self.module.unions[*id]
            .cases
            .iter()
            .position(|(case, payload)| case == name && payload.is_none())
            .unwrap_or_else(|| panic!("{name} is a nullary case of the standard union"));
        self.construct_value(ty, case, None)
    }

    /// The tag of the SSA union value `union` of type `ty`, as `i32`.
    pub(super) fn tag_value(&mut self, ty: &Type, union: &str) -> String {
        if self.module.types().recursive(ty) {
            return self.recursive_tag(ty, union);
        }
        let layout = self.union_layout(ty);
        if let UnionLayout::Niche {
            niche,
            some,
            nullary,
            ..
        } = layout
        {
            let field = if niche.field_path.is_empty() {
                union.to_owned()
            } else {
                let indices = niche
                    .field_path
                    .iter()
                    .map(|i| i.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                self.value(format!("extractvalue {} {union}, {indices}", self.ty(ty)))
            };
            return self.niche_tag(&niche, &field, some, &nullary);
        }
        if let UnionLayout::TagInPadding {
            unit,
            tag_offset,
            flat_payload,
            ..
        } = layout
        {
            let tag = if let Some((_, tag_field)) = flat_payload {
                self.value(format!("extractvalue {} {union}, {tag_field}", self.ty(ty)))
            } else if unit <= 8 {
                let word_idx = tag_offset / unit;
                let byte_in_word = tag_offset % unit;
                let word_ty = format!("i{}", 8 * unit);
                let mut word = self.value(format!(
                    "extractvalue {} {union}, 0, {word_idx}",
                    self.ty(ty)
                ));
                if byte_in_word != 0 {
                    word = self.value(format!("lshr {word_ty} {word}, {}", 8 * byte_in_word));
                }
                let tw_ty = tag_type(ty, self.module);
                if word_ty == tw_ty {
                    word
                } else {
                    self.value(format!("trunc {word_ty} {word} to {tw_ty}"))
                }
            } else {
                let slot = self.spill(ty, union);
                return self.load_tag(ty, &slot);
            };
            return self.widen_tag(ty, tag);
        }
        let tag = if matches!(layout, UnionLayout::Enum) {
            union.to_owned()
        } else {
            self.value(format!("extractvalue {} {union}, 0", self.ty(ty)))
        };
        self.widen_tag(ty, tag)
    }

    /// The tag of the union of type `ty` stored at `slot`, as `i32`. A recursive union's slot holds
    /// the pointer to its node.
    pub(super) fn load_tag(&mut self, ty: &Type, slot: &str) -> String {
        if self.module.types().recursive(ty) {
            let node = self.value(format!("load ptr, ptr {slot}"));
            return self.recursive_tag(ty, &node);
        }
        match self.union_layout(ty) {
            UnionLayout::Niche {
                niche,
                some,
                nullary,
                ..
            } => {
                let scalar_ty = niche.scalar_llvm_type();
                let pointer = if niche.field_path.is_empty()
                    || niche.field_path.iter().all(|&idx| idx == 0)
                {
                    slot.to_owned()
                } else {
                    let indices = niche
                        .field_path
                        .iter()
                        .map(|i| format!("i32 {i}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.value(format!(
                        "getelementptr inbounds {}, ptr {slot}, i32 0, {indices}",
                        self.ty(ty)
                    ))
                };
                let field = self.value(format!("load {scalar_ty}, ptr {pointer}"));
                self.niche_tag(&niche, &field, some, &nullary)
            }
            UnionLayout::TagInPadding {
                tag_offset,
                flat_payload,
                ..
            } => {
                let tw_ty = tag_type(ty, self.module);
                let tag_ptr = match flat_payload {
                    Some((_, tag_field)) => self.value(format!(
                        "getelementptr inbounds {}, ptr {slot}, i32 0, i32 {tag_field}",
                        self.ty(ty)
                    )),
                    None if tag_offset == 0 => slot.to_owned(),
                    None => self.value(format!(
                        "getelementptr inbounds i8, ptr {slot}, i64 {tag_offset}"
                    )),
                };
                let tag = self.value(format!("load {tw_ty}, ptr {tag_ptr}"));
                self.widen_tag(ty, tag)
            }
            _ => {
                // The tag is the first field, so it is also the value of an enum-like union.
                let tag = self.value(format!("load {}, ptr {slot}", tag_type(ty, self.module)));
                self.widen_tag(ty, tag)
            }
        }
    }

    /// The tag of a niche union, as `i32`, from the niche scalar `field`.
    fn niche_tag(
        &mut self,
        niche: &NicheInfo,
        field: &str,
        some: usize,
        nullary: &[(usize, bool)],
    ) -> String {
        match niche.kind {
            NicheKind::NullPointer | NicheKind::NullDescriptor => {
                let absent = self.value(format!("icmp eq ptr {field}, null"));
                self.value(format!(
                    "select i1 {absent}, i32 {}, i32 {some}",
                    nullary[0].0
                ))
            }
            NicheKind::NegativeLength { base } => {
                if nullary.len() == 1 {
                    let absent = if base == -1 {
                        self.value(format!("icmp slt i64 {field}, 0"))
                    } else {
                        self.value(format!("icmp sle i64 {field}, {base}"))
                    };
                    return self.value(format!(
                        "select i1 {absent}, i32 {}, i32 {some}",
                        nullary[0].0
                    ));
                }
                let mut acc = some.to_string();
                for (slot_idx, &(case_id, _)) in nullary.iter().enumerate() {
                    let target = base - slot_idx as i64;
                    let eq = self.value(format!("icmp eq i64 {field}, {target}"));
                    acc = self.value(format!("select i1 {eq}, i32 {case_id}, i32 {acc}"));
                }
                acc
            }
            NicheKind::IntRange(int_niche) => {
                let scalar_ty = niche.scalar_llvm_type();
                if nullary.len() == 1 {
                    let sentinel = int_niche.sentinel_value(0);
                    let absent = self.value(format!("icmp eq {scalar_ty} {field}, {sentinel}"));
                    return self.value(format!(
                        "select i1 {absent}, i32 {}, i32 {some}",
                        nullary[0].0
                    ));
                }
                let mut acc = some.to_string();
                for (slot_idx, &(case_id, _)) in nullary.iter().enumerate() {
                    let sentinel = int_niche.sentinel_value(slot_idx);
                    let eq = self.value(format!("icmp eq {scalar_ty} {field}, {sentinel}"));
                    acc = self.value(format!("select i1 {eq}, i32 {case_id}, i32 {acc}"));
                }
                acc
            }
            NicheKind::ByteRange { unused_start, .. } => {
                let is_payload = self.value(format!("icmp ult i8 {field}, {unused_start}"));
                if nullary.len() == 1 {
                    return self.value(format!(
                        "select i1 {is_payload}, i32 {some}, i32 {}",
                        nullary[0].0
                    ));
                }
                // Because a niche union has exactly one payload case `some` and `nullary` is in
                // ascending case-index order, `rel = field - unused_start` maps directly to
                // `rel + (rel >= some)` in O(1) branchless instructions for any case count.
                let rel = self.value(format!("sub i8 {field}, {unused_start}"));
                let rel32 = self.value(format!("zext i8 {rel} to i32"));
                let null_tag = if some == 0 {
                    self.value(format!("add i32 {rel32}, 1"))
                } else if some >= nullary.len() {
                    rel32
                } else {
                    let past = self.value(format!("icmp uge i32 {rel32}, {some}"));
                    let bump = self.value(format!("zext i1 {past} to i32"));
                    self.value(format!("add i32 {rel32}, {bump}"))
                };
                self.value(format!(
                    "select i1 {is_payload}, i32 {some}, i32 {null_tag}"
                ))
            }
        }
    }

    /// `tag`, stored in the width of `ty`'s tag, as `i32`.
    fn widen_tag(&mut self, ty: &Type, tag: String) -> String {
        match tag_type(ty, self.module) {
            "i32" => tag,
            narrow => self.value(format!("zext {narrow} {tag} to i32")),
        }
    }

    pub(super) fn union_tag(&mut self, value: &TypedExpr) -> String {
        let tag = if self.module.types().recursive(&value.ty) {
            let (union, frames) = self.read_operand(value);
            let tag = self.recursive_tag(&value.ty, &union);
            self.release_operand(value, &union, &frames);
            tag
        } else if self.is_place(value) {
            let slot = self.place(value);
            self.load_tag(&value.ty, &slot)
        } else {
            let (union, frames) = self.read_operand(value);
            let tag = self.tag_value(&value.ty, &union);
            self.release_operand(value, &union, &frames);
            tag
        };
        self.note_tag(&value.ty, &tag);
        tag
    }

    pub(super) fn payload_value(&mut self, ty: &Type, union: &str, payload: &Type) -> String {
        if self.module.types().recursive(ty) {
            let pointer = self.recursive_payload(ty, union);
            return self.value(format!("load {}, ptr {pointer}", self.ty(payload)));
        }
        match self.union_layout(ty) {
            UnionLayout::Enum => unreachable!("nullary cases have no payload"),
            UnionLayout::Common(_) => {
                self.value(format!("extractvalue {} {union}, 1", self.ty(ty)))
            }
            UnionLayout::General { .. } => {
                let slot = self.spill(ty, union);
                let pointer = self.payload_pointer(ty, &slot);
                self.value(format!("load {}, ptr {pointer}", self.ty(payload)))
            }
            UnionLayout::TagInPadding {
                flat_payload: Some((payload_ty, tag_field)),
                ..
            } => {
                let union_llvm = self.ty(ty);
                let payload_llvm = self.ty(&payload_ty);
                let fields = flat_payload_field_types(&payload_ty, self.module);
                let mut acc = "zeroinitializer".to_owned();
                for (index, field_ty) in fields.iter().enumerate() {
                    let src_slot = if index < tag_field { index } else { index + 1 };
                    let extracted =
                        self.value(format!("extractvalue {union_llvm} {union}, {src_slot}"));
                    acc = self.value(format!(
                        "insertvalue {payload_llvm} {acc}, {} {extracted}, {index}",
                        self.ty(field_ty)
                    ));
                }
                acc
            }
            UnionLayout::TagInPadding {
                flat_payload: None, ..
            } => {
                let slot = self.spill(ty, union);
                self.value(format!("load {}, ptr {slot}", self.ty(payload)))
            }
            UnionLayout::Niche { niche, .. } => {
                if *payload == Type::Unit {
                    return "0".into();
                }
                if niche.is_bare_bool() {
                    return self.value(format!("trunc i8 {union} to i1"));
                }
                if niche.needs_widened_type() {
                    let slot = self.spill(ty, union);
                    return self.value(format!("load {}, ptr {slot}", self.ty(payload)));
                }
                union.to_owned()
            }
        }
    }

    /// Cases whose payload owns resources, by tag.
    pub(super) fn owning_cases(&self, ty: &Type) -> Vec<(usize, Type)> {
        let Type::Union(id, arguments) = ty else {
            unreachable!("union cases belong to union types")
        };
        let types = self.module.types();
        types
            .union_payloads(*id, arguments)
            .into_iter()
            .enumerate()
            .filter_map(|(case, payload)| Some((case, payload.filter(|ty| ty.needs_drop(&types))?)))
            .collect()
    }

    /// Branches on the tag of `value` to one new block per case; other tags reach the returned
    /// join block.
    pub(super) fn case_switch(
        &mut self,
        ty: &Type,
        value: &str,
        cases: &[(usize, Type)],
    ) -> (Vec<String>, String) {
        let tag = self.tag_value(ty, value);
        let labels: Vec<_> = cases.iter().map(|_| self.label()).collect();
        let done = self.label();
        self.instruction(format!("switch i32 {tag}, label %{done} ["));
        for ((case, _), label) in cases.iter().zip(&labels) {
            self.instruction(format!("  i32 {case}, label %{label}"));
        }
        self.instruction("]");
        (labels, done)
    }

    /// The bytes that `tz.alloc` gets for one heap cell of `ty`: its LLVM size, which is exact on
    /// every target, but at least 1.
    pub(super) fn cell_size(&mut self, ty: &Type) -> String {
        let size = format!(
            "ptrtoint (ptr getelementptr ({}, ptr null, i32 1) to i64)",
            self.ty(ty)
        );
        let empty = self.value(format!("icmp eq i64 {size}, 0"));
        self.value(format!("select i1 {empty}, i64 1, i64 {size}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn tag_bytes_follow_case_count() {
        for (cases, bytes) in [
            (0, 1),
            (1, 1),
            (2, 1),
            (255, 1),
            (256, 1),
            (257, 2),
            (65_535, 2),
            (65_536, 2),
            (65_537, 4),
            (1 << 24, 4),
        ] {
            assert_eq!(tag_bytes(cases), bytes, "{cases} cases");
        }
    }

    /// A data layout reduced to what changes the size of the types that Tsuzuri emits: the size of
    /// a pointer and the alignment of `i128`. It is written down here, apart from the model
    /// under test.
    #[derive(Clone, Copy)]
    struct Machine {
        pointer: usize,
        wide: usize,
    }

    const MACHINES: [(&str, Machine); 5] = [
        (
            "aarch64",
            Machine {
                pointer: 8,
                wide: 16,
            },
        ),
        (
            "x86-64, LLVM 18 and later",
            Machine {
                pointer: 8,
                wide: 16,
            },
        ),
        (
            "x86-64, LLVM 17 and earlier",
            Machine {
                pointer: 8,
                wide: 8,
            },
        ),
        (
            "wasm32",
            Machine {
                pointer: 4,
                wide: 16,
            },
        ),
        (
            "wasm32, LLVM 17 and earlier",
            Machine {
                pointer: 4,
                wide: 8,
            },
        ),
    ];

    /// The fields of an aggregate body, split at the commas outside nested brackets and quotes.
    fn split_fields(body: &str) -> Vec<&str> {
        let (mut depth, mut quoted, mut start) = (0usize, false, 0);
        let mut fields = Vec::new();
        for (index, c) in body.char_indices() {
            match c {
                '"' => quoted = !quoted,
                '{' | '[' | '<' if !quoted => depth += 1,
                '}' | ']' | '>' if !quoted => depth -= 1,
                ',' if !quoted && depth == 0 => {
                    fields.push(body[start..index].trim());
                    start = index + 1;
                }
                _ => {}
            }
        }
        let last = body[start..].trim();
        if !last.is_empty() {
            fields.push(last);
        }
        fields
    }

    /// The size and alignment of the LLVM type `text` on `machine`, by the rules of a data layout.
    fn measure(text: &str, named: &BTreeMap<String, String>, machine: Machine) -> (usize, usize) {
        let text = text.trim();
        let between = |open, close| {
            text.strip_prefix(open)
                .and_then(|rest| rest.strip_suffix(close))
        };
        if let Some(body) = between('{', '}') {
            let (size, align) = split_fields(body)
                .into_iter()
                .map(|field| measure(field, named, machine))
                .fold((0usize, 1usize), |(size, align), (field, field_align)| {
                    (
                        size.next_multiple_of(field_align) + field,
                        align.max(field_align),
                    )
                });
            return (size.next_multiple_of(align), align);
        }
        if let Some(body) = between('[', ']') {
            let (count, element) = body.split_once(" x ").unwrap();
            let (size, align) = measure(element, named, machine);
            return (count.parse::<usize>().unwrap() * size, align);
        }
        if let Some(body) = between('<', '>') {
            let (count, element) = body.split_once(" x ").unwrap();
            let bytes = (count.parse::<usize>().unwrap() * measure(element, named, machine).0)
                .next_power_of_two();
            return (bytes, bytes);
        }
        if let Some(name) = text.strip_prefix('%') {
            let body = named
                .get(name.trim_matches('"'))
                .unwrap_or_else(|| panic!("no definition of {text}"));
            return measure(body, named, machine);
        }
        match text {
            "i1" | "i8" => (1, 1),
            "i16" | "half" => (2, 2),
            "i32" | "float" => (4, 4),
            "i64" | "double" => (8, 8),
            "i128" => (16, machine.wide),
            "fp128" => (16, 16),
            "ptr" => (machine.pointer, machine.pointer),
            other => panic!("the test does not model the LLVM type {other}"),
        }
    }

    /// The named types that `ir` defines, by name without the sigil and quotes.
    fn definitions(ir: &str) -> BTreeMap<String, String> {
        ir.lines()
            .filter_map(|line| {
                let (name, body) = line.strip_prefix('%')?.split_once(" = type ")?;
                (body != "opaque").then(|| (name.trim_matches('"').to_owned(), body.to_owned()))
            })
            .collect()
    }

    fn many(cases: usize) -> String {
        let cases: Vec<_> = (0..cases)
            .map(|index| match index {
                0 => "M0 of i64".to_owned(),
                1 => "M1 of string".to_owned(),
                _ => format!("M{index}"),
            })
            .collect();
        format!("union Many = {}\n", cases.join(" | "))
    }

    fn source() -> String {
        format!(
            "extern def drop_log :: i64 -> unit
record Flags {{ a: bool, b: bool }}
record Mixed {{ a: bool, b: i64, c: bool, d: i64 }}
record Spread {{ a: i8, b: i64, c: i8, d: i32, e: bool }}
record Pair8 {{ small: i8, wide: i64 }}
record Framed {{ a: bool, inner: Mixed, b: bool }}
record Cargo<'a> {{ first: bool, value: 'a, last: bool }}
record Overlay {{ a: bool, b: i128, c: i8 }}
record Vectors {{ a: i8, v: f32x8, b: i8 }}
record Guarded {{ a: bool, b: i64, c: i8 }}
instance Drop<Guarded> {{ fn drop value = drop_log value.b }}
record Wide128 {{ a: i128, b: bool }}
record Lanes4 {{ v: f32x4, tag: i8 }}
record Lanes8 {{ v: f32x8, tag: i8 }}
record Resource {{ id: i64, name: string }}
instance Drop<Resource> {{ fn drop value = drop_log value.id }}
union Color = Red | Green | Blue
union Small = Flag of bool | Code of i8 | Nothing
union Shape = Circle of f64 | Rect of f64 * f64 | Empty
union Rich = Name of string | Count of i64 | Pair of i64 * bool | Nada
union Huge = Big of i128 | Little of i8 | Missing
union Lane4 = Four of f32x4 | Scalar of i32 | Absent4
union Lane8 = Eight of f32x8 | Byte of i8 | Absent8
union Nested = Inner of Shape | Outer of Small | Void
union Holder = Held of Mixed | Wide of Wide128 | Lanes of Lanes4 | Idle
union Slot = Free | Full of i64
instance Drop<Slot> {{ fn drop _value = drop_log 1 }}
union Latch = Open | Closed
instance Drop<Latch> {{ fn drop _value = drop_log 2 }}
union Cell = Number of i64 | Text of string | Vacant
instance Drop<Cell> {{ fn drop _value = drop_log 3 }}
union Alias = NoAlias | Spelled of string
union Label = Named of string | Anonymous
union Twin = Left of string | Right of string
union Trio = Uno | Dos of string | Tres
union Guard = Dormant | Gripped of string
instance Drop<Guard> {{ fn drop _value = drop_log 4 }}
record Handlers {{ first: i64 -> i64, second: i64 -> i64 }}
union Choice = NoChoice | Handler of (i64 -> i64)
union Callback = Call of (i64 -> i64) | Words of string
{many}export def use :: i64 -> i64
fn use n =
    let flags = Flags {{ a: true, b: false }}
    let mixed = Mixed {{ a: true, b: 1, c: false, d: 2 }}
    let spread = Spread {{ a: 1, b: 2, c: 3, d: 4, e: true }}
    let pair8 = Pair8 {{ small: 1, wide: 2 }}
    let framed = Framed {{ a: true, inner: mixed, b: false }}
    let cargo_wide = Cargo {{ first: true, value: n, last: false }}
    let cargo_text = Cargo {{ first: true, value: \"a\", last: false }}
    let cargo_flag = Cargo {{ first: true, value: true, last: false }}
    let overlay = Overlay {{ a: true, b: 1i128, c: 2 }}
    let vectors = Vectors {{ a: 1, v: Simd.splat 1.0, b: 2 }}
    let guarded = Guarded {{ a: true, b: 1, c: 2 }}
    let wide = Wide128 {{ a: 1i128, b: true }}
    let lanes4 = Lanes4 {{ v: Simd.splat 1.0, tag: 1 }}
    let lanes8 = Lanes8 {{ v: Simd.splat 1.0, tag: 1 }}
    let resource = Resource {{ id: 1, name: \"a\" }}
    let color = Green
    let small = Nothing
    let shape = Empty
    let rich = Nada
    let huge = Missing
    let lane4 = Absent4
    let lane8 = Absent8
    let nested = Void
    let holder = Idle
    let slot = Free
    let latch = Open
    let cell = Vacant
    let alias = NoAlias
    let label = Anonymous
    let twin = Left \"a\"
    let trio = Uno
    let guard = Dormant
    let many = M2
    let a: Maybe<string> = None
    let b: Maybe<bool> = Some true
    let c: Result<i64, string> = Ok n
    let d: Result<Shape, Rich> = Error Nada
    let e: Maybe<ref Mixed> = None
    let f: Maybe<utf8string> = None
    let g: Maybe<[i64]> = None
    let handlers = Handlers {{ first: \\x -> x + n, second: \\x -> x * n }}
    let choice = NoChoice
    let callback = Words \"a\"
    let h: Maybe<i64 -> i64> = None
    let i: Result<i64 -> i64, string> = Error \"x\"
    n
",
            many = many(300)
        )
    }

    /// The types of `source` that the tests below measure, with the labels of their rows.
    fn types(module: &CheckedModule) -> Vec<(&'static str, Type)> {
        let union = |name: &str, arguments: &[Type]| {
            let id = module
                .unions
                .iter()
                .position(|union| union.name == name)
                .unwrap_or_else(|| panic!("no union {name}"));
            Type::Union(id, arguments.into())
        };
        let record_of = |name: &str, arguments: &[Type]| {
            let id = module
                .records
                .iter()
                .position(|record| record.name == name)
                .unwrap_or_else(|| panic!("no record {name}"));
            Type::Record(id, arguments.into())
        };
        let record = |name: &str| record_of(name, &[]);
        let shape = union("Main.Shape", &[]);
        let rich = union("Main.Rich", &[]);
        let closure = Type::function(vec![Type::I64], Type::I64);
        vec![
            ("Color", union("Main.Color", &[])),
            ("Small", union("Main.Small", &[])),
            ("Shape", shape.clone()),
            ("Rich", rich.clone()),
            ("Huge", union("Main.Huge", &[])),
            ("Lane4", union("Main.Lane4", &[])),
            ("Lane8", union("Main.Lane8", &[])),
            ("Nested", union("Main.Nested", &[])),
            ("Holder", union("Main.Holder", &[])),
            ("Slot", union("Main.Slot", &[])),
            ("Latch", union("Main.Latch", &[])),
            ("Cell", union("Main.Cell", &[])),
            ("Many", union("Main.Many", &[])),
            ("Maybe<string>", union("Maybe.Maybe", &[Type::String])),
            (
                "Maybe<utf8string>",
                union("Maybe.Maybe", &[Type::Utf8String]),
            ),
            (
                "Maybe<[i64]>",
                union(
                    "Maybe.Maybe",
                    &[Type::Array(Box::new(Type::Integer(64, true)))],
                ),
            ),
            ("Alias", union("Main.Alias", &[])),
            ("Label", union("Main.Label", &[])),
            ("Twin", union("Main.Twin", &[])),
            ("Trio", union("Main.Trio", &[])),
            ("Guard", union("Main.Guard", &[])),
            ("Maybe<bool>", union("Maybe.Maybe", &[Type::Bool])),
            (
                "Result<i64, string>",
                union("Result.Result", &[Type::Integer(64, true), Type::String]),
            ),
            (
                "Result<Shape, Rich>",
                union("Result.Result", &[shape, rich]),
            ),
            (
                "Maybe<ref Mixed>",
                union(
                    "Maybe.Maybe",
                    &[Type::Reference(Box::new(record("Main.Mixed")), false)],
                ),
            ),
            ("Flags", record("Main.Flags")),
            ("Mixed", record("Main.Mixed")),
            ("Spread", record("Main.Spread")),
            ("Pair8", record("Main.Pair8")),
            ("Framed", record("Main.Framed")),
            (
                "Cargo<i64>",
                record_of("Main.Cargo", &[Type::Integer(64, true)]),
            ),
            ("Cargo<string>", record_of("Main.Cargo", &[Type::String])),
            ("Cargo<bool>", record_of("Main.Cargo", &[Type::Bool])),
            ("Overlay", record("Main.Overlay")),
            ("Vectors", record("Main.Vectors")),
            ("Guarded", record("Main.Guarded")),
            ("Wide128", record("Main.Wide128")),
            ("Lanes4", record("Main.Lanes4")),
            ("Lanes8", record("Main.Lanes8")),
            ("Resource", record("Main.Resource")),
            ("Closure", closure.clone()),
            ("Once<i64>", Type::Once(Box::new(Type::I64))),
            ("Handlers", record("Main.Handlers")),
            ("Choice", union("Main.Choice", &[])),
            ("Callback", union("Main.Callback", &[])),
            (
                "Maybe<fn>",
                union("Maybe.Maybe", std::slice::from_ref(&closure)),
            ),
            (
                "Result<fn, string>",
                union("Result.Result", &[closure, Type::String]),
            ),
        ]
    }

    /// The model's upper and lower bounds hold the size and alignment that LLVM gives each type
    /// under every data layout that Tsuzuri targets (PM01 D4).
    #[test]
    fn layout_bounds_cover_actual_sizes() {
        let module = crate::analyze(&source())
            .unwrap_or_else(|error| panic!("{}: {}\n{}", error.code, error.message, source()));
        for wasm in [false, true] {
            let ir = crate::llvm::emit_target(&module, crate::llvm::Entry::Library, wasm).unwrap();
            let named = definitions(&ir);
            // The layouts and bounds of the type depend on the target, as they do while emitting.
            let _target = target_scope(wasm);
            for (label, ty) in types(&module) {
                let (upper, lower) = (
                    layout_bound(&ty, &module, false),
                    layout_bound(&ty, &module, true),
                );
                let name = llvm_type(&ty, &module);
                for (machine_name, machine) in MACHINES
                    .iter()
                    .filter(|(_, machine)| (machine.pointer == 4) == wasm)
                {
                    let (size, align) = measure(&name, &named, *machine);
                    let context = format!(
                        "{label} on {machine_name}: {name} is {size}/{align}, bounds {lower:?}..{upper:?}"
                    );
                    assert!(lower.0 <= size && size <= upper.0, "{context}");
                    assert!(lower.1 <= align && align <= upper.1, "{context}");
                    assert_eq!(size % align, 0, "{context}");
                }
            }
        }
    }

    /// The sizes that `docs/architecture.md` states for unions, on a target whose `i128` is
    /// 16-byte aligned: the tag takes its own width and the payload area starts at the alignment
    /// of the largest payload.
    #[test]
    fn union_sizes_follow_the_documented_rule() {
        let module = crate::analyze(&source()).unwrap();
        let ir = crate::llvm::emit_target(&module, crate::llvm::Entry::Library, false).unwrap();
        let named = definitions(&ir);
        let machine = MACHINES[0].1;
        for (label, size, align) in [
            ("Color", 1, 1),
            ("Small", 2, 1),
            ("Shape", 24, 8),
            ("Rich", 24, 8),
            ("Huge", 32, 16),
            ("Lane4", 32, 16),
            ("Lane8", 48, 16),
            ("Nested", 32, 8),
            // PM28 Phase 2: Mixed/Wide128/Lanes4 all share padding at byte 18, shrinking Holder 48 -> 32 B.
            ("Holder", 32, 16),
            ("Slot", 24, 8),
            ("Latch", 2, 1),
            ("Cell", 32, 8),
            ("Many", 24, 8),
            // A nullary case and a string or array payload need no tag: the union is its payload.
            ("Maybe<string>", 16, 8),
            ("Maybe<utf8string>", 16, 8),
            ("Maybe<[i64]>", 16, 8),
            ("Alias", 16, 8),
            ("Label", 16, 8),
            // Two payload cases and a Drop union keep their tag; multi-nullary string Trio and
            // Maybe<bool> pack into niches (PM28 Phase 1).
            ("Twin", 24, 8),
            ("Trio", 16, 8),
            ("Guard", 32, 8),
            ("Maybe<bool>", 1, 1),
            ("Result<i64, string>", 24, 8),
            ("Result<Shape, Rich>", 32, 8),
            // A reference is a pointer, so an option of one is the pointer on a native target.
            ("Maybe<ref Mixed>", 8, 8),
            // A function value is `CLOSURE_POINTERS` pointers. An option of one has no tag: a null
            // descriptor is its nullary case. A union with two payloads keeps its tag. (The bounds
            // below allow for the narrower pointers of wasm32.)
            ("Choice", 16, 8),
            ("Callback", 24, 8),
            ("Maybe<fn>", 16, 8),
            ("Result<fn, string>", 24, 8),
        ] {
            let ty = types(&module)
                .into_iter()
                .find_map(|(name, ty)| (name == label).then_some(ty))
                .unwrap();
            let name = llvm_type(&ty, &module);
            assert_eq!(
                measure(&name, &named, machine),
                (size, align),
                "{label}: {name}"
            );
            // Up to 8-byte units the layout is the same everywhere, so the bounds are exact. A
            // pointer is 4 bytes in the lower bound, which covers wasm32.
            let narrow = !matches!(
                label,
                "Huge"
                    | "Lane4"
                    | "Lane8"
                    | "Holder"
                    | "Choice"
                    | "Callback"
                    | "Maybe<fn>"
                    | "Result<fn, string>"
            );
            if narrow && !label.starts_with("Maybe<ref") {
                let expected = Some((size, align));
                assert_eq!(Some(layout_bound(&ty, &module, false)), expected, "{label}");
                assert_eq!(Some(layout_bound(&ty, &module, true)), expected, "{label}");
            }
        }
        // On WebAssembly an option of a reference keeps its tag: address 0 can hold an object.
        let wasm_ir = crate::llvm::emit_target(&module, crate::llvm::Entry::Library, true).unwrap();
        let wasm_named = definitions(&wasm_ir);
        let _target = target_scope(true);
        let ty = types(&module)
            .into_iter()
            .find_map(|(name, ty)| (name == "Maybe<ref Mixed>").then_some(ty))
            .unwrap();
        let name = llvm_type(&ty, &module);
        assert_eq!(
            wasm_named[name.trim_start_matches('%').trim_matches('"')],
            "{ i8, ptr }"
        );
        assert_eq!(measure(&name, &wasm_named, MACHINES[3].1), (8, 4));
    }

    /// The number of pointers in a function value and in a run-once body (PM02): the static descriptor
    /// (code, clone, and drop) and the environment. Every model of its size follows this number.
    const CLOSURE_POINTERS: usize = 2;

    /// A function value takes the same number of pointers on every machine, so its size is that
    /// number of pointers wide, and the model's bounds hold it: the upper bound for 64-bit
    /// pointers and the lower bound for the 4-byte pointers of wasm32. A union or a record keeps
    /// it inline.
    #[test]
    fn function_values_are_as_wide_as_their_pointers() {
        let module = crate::analyze(&source()).unwrap();
        let find = |label: &str| {
            types(&module)
                .into_iter()
                .find_map(|(name, ty)| (name == label).then_some(ty))
                .unwrap()
        };
        for wasm in [false, true] {
            let ir = crate::llvm::emit_target(&module, crate::llvm::Entry::Library, wasm).unwrap();
            let named = definitions(&ir);
            let _target = target_scope(wasm);
            for label in ["Closure", "Once<i64>"] {
                let ty = find(label);
                assert_eq!(llvm_type(&ty, &module), "%tz.closure", "{label}");
                assert_eq!(
                    layout_bound(&ty, &module, false),
                    (CLOSURE_POINTERS * 8, 8),
                    "{label}"
                );
                assert_eq!(
                    layout_bound(&ty, &module, true),
                    (CLOSURE_POINTERS * 4, 4),
                    "{label}"
                );
                for (machine_name, machine) in MACHINES
                    .iter()
                    .filter(|(_, machine)| (machine.pointer == 4) == wasm)
                {
                    assert_eq!(
                        measure("%tz.closure", &named, *machine),
                        (CLOSURE_POINTERS * machine.pointer, machine.pointer),
                        "{label} on {machine_name}"
                    );
                }
            }
            // Two function values in a record, and an option of one: no tag, the null descriptor
            // is `None`.
            let handlers = llvm_type(&find("Handlers"), &module);
            let maybe = llvm_type(&find("Maybe<fn>"), &module);
            for (machine_name, machine) in MACHINES
                .iter()
                .filter(|(_, machine)| (machine.pointer == 4) == wasm)
            {
                let word = machine.pointer;
                assert_eq!(
                    measure(&handlers, &named, *machine),
                    (2 * CLOSURE_POINTERS * word, word),
                    "Handlers on {machine_name}"
                );
                assert_eq!(
                    measure(&maybe, &named, *machine),
                    (CLOSURE_POINTERS * word, word),
                    "Maybe<fn> on {machine_name}"
                );
            }
        }
    }

    /// The sizes that `docs/architecture.md` states for records, on a target whose `i128` is
    /// 16-byte aligned: a record of the user's program stores its fields by decreasing alignment
    /// when that makes it smaller (PM01 D7, D8).
    #[test]
    fn record_sizes_follow_the_documented_rule() {
        let module = crate::analyze(&source()).unwrap();
        let ir = crate::llvm::emit_target(&module, crate::llvm::Entry::Library, false).unwrap();
        let named = definitions(&ir);
        let machine = MACHINES[0].1;
        for (label, body, size, align) in [
            // Declared order needs 32 bytes: a bool, 7 bytes of padding, an i64, a bool, 7 more.
            ("Mixed", "{ i64, i64, i1, i1 }", 24, 8),
            ("Spread", "{ i64, i32, i8, i8, i1 }", 16, 8),
            // The same size either way keeps the declared order.
            ("Pair8", "{ i8, i64 }", 16, 8),
            ("Flags", "{ i1, i1 }", 2, 1),
            ("Framed", "{ %tz.record.Main.Mixed, i1, i1 }", 32, 8),
            ("Cargo<i64>", "{ i64, i1, i1 }", 16, 8),
            ("Cargo<string>", "{ %tz.string, i1, i1 }", 24, 8),
            ("Cargo<bool>", "{ i1, i1, i1 }", 3, 1),
            ("Overlay", "{ i128, i1, i8 }", 32, 16),
            ("Vectors", "{ <8 x float>, i8, i8 }", 64, 32),
            // The live flag of a Drop record stays last.
            ("Guarded", "{ i64, i1, i8, i8 }", 16, 8),
        ] {
            let ty = types(&module)
                .into_iter()
                .find_map(|(name, ty)| (name == label).then_some(ty))
                .unwrap();
            let name = llvm_type(&ty, &module);
            assert_eq!(
                named[name.trim_start_matches('%').trim_matches('"')],
                body,
                "{label}: {name}"
            );
            assert_eq!(
                measure(&name, &named, machine),
                (size, align),
                "{label}: {name}"
            );
            // The model sees the same order, so its upper bound is no smaller than the size.
            assert!(layout_bound(&ty, &module, false).0 >= size, "{label}");
        }
    }

    /// A nested `target_scope` has its own target and its own memo: a layout that depends on the
    /// target is never taken from the scope around it, and the outer answers come back at its end.
    #[test]
    fn layouts_follow_the_innermost_target_scope() {
        let module = crate::analyze(&source()).unwrap();
        let (id, arguments) = types(&module)
            .into_iter()
            .find_map(|(label, ty)| match ty {
                Type::Union(id, arguments) if label == "Maybe<ref Mixed>" => Some((id, arguments)),
                _ => None,
            })
            .unwrap();
        let niche = || {
            matches!(
                union_layout(id, &arguments, &module),
                UnionLayout::Niche { .. }
            )
        };
        // Outside any scope the target is native, and nothing is remembered.
        assert!(niche());
        {
            let _wasm = target_scope(true);
            assert!(!niche());
            assert!(!niche());
            {
                let _native = target_scope(false);
                assert!(niche());
            }
            assert!(!niche());
        }
        assert!(niche());
    }

    /// The placement is a stable sort by decreasing alignment that is kept only when it takes
    /// fewer bytes, with the model's `(size, alignment)` of each field as input.
    #[test]
    fn fields_are_placed_by_decreasing_alignment_only_when_that_saves_bytes() {
        let place =
            |fields: &[(usize, usize)], flag| place_fields(fields, flag).map(|s| s.to_vec());
        // bool, i64, bool, i64: the i64s first, each group in declared order.
        let mixed = [(1, 1), (8, 8), (1, 1), (8, 8)];
        assert_eq!(place(&mixed, false), Some(vec![2, 0, 3, 1]));
        // No byte saved: equal alignments, a small field before a large one that fills the gap
        // anyway, a zero-sized field, and a single field.
        assert_eq!(place(&[(8, 8), (8, 8)], false), None);
        assert_eq!(place(&[(1, 1), (8, 8)], false), None);
        assert_eq!(place(&[(0, 1), (8, 8)], false), None);
        assert_eq!(place(&[(8, 8)], false), None);
        // The flag of a Drop record takes the last byte; it can tip the choice.
        let guarded = [(1, 1), (8, 8), (1, 1)];
        assert_eq!(place(&guarded, false), Some(vec![1, 0, 2]));
        assert_eq!(place(&guarded, true), Some(vec![1, 0, 2]));
        // Alignments of 16 and 8 come in front of the bytes.
        assert_eq!(
            place(&[(1, 1), (16, 16), (8, 8)], false),
            Some(vec![2, 0, 1])
        );
        // Every result is a permutation.
        for fields in [
            &mixed[..],
            &guarded[..],
            &[(2, 2), (4, 4), (1, 1), (8, 8)][..],
        ] {
            if let Some(slots) = place(fields, false) {
                let mut sorted = slots.clone();
                sorted.sort_unstable();
                assert_eq!(sorted, (0..fields.len()).collect::<Vec<_>>());
            }
        }
    }
}
