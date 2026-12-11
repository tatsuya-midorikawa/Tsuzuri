use super::{Constructor, Type, TypeContext};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ArenaTypeId(u32);

/// Compact 4-byte interned type handle for cross-module type pools (PB39 Phase 2).
///
/// IDs `0..FIRST_INTERNED` are reserved compile-time constants for primitive types so checking,
/// validation, and drop-table lookups bypass all hashing and locking on primitives. `TypeId`
/// deliberately omits `Ord` so no map or sort can depend on thread-scheduled interning order (S1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TypeId(pub(crate) u32);

impl TypeId {
    pub(crate) const ERROR: Self = Self(0);
    pub(crate) const UNIT: Self = Self(1);
    pub(crate) const BOOL: Self = Self(2);
    pub(crate) const CHAR: Self = Self(3);
    pub(crate) const UTF8_CHAR: Self = Self(4);
    pub(crate) const STRING: Self = Self(5);
    pub(crate) const UTF8_STRING: Self = Self(6);
    pub(crate) const I8: Self = Self(7);
    pub(crate) const U8: Self = Self(8);
    pub(crate) const I16: Self = Self(9);
    pub(crate) const U16: Self = Self(10);
    pub(crate) const I32: Self = Self(11);
    pub(crate) const U32: Self = Self(12);
    pub(crate) const I64: Self = Self(13);
    pub(crate) const U64: Self = Self(14);
    pub(crate) const I128: Self = Self(15);
    pub(crate) const U128: Self = Self(16);
    pub(crate) const F16: Self = Self(17);
    pub(crate) const F32: Self = Self(18);
    pub(crate) const F64: Self = Self(19);
    pub(crate) const D64: Self = Self(20);
    pub(crate) const D128: Self = Self(21);
    pub(crate) const R64: Self = Self(22);
    pub(crate) const R128: Self = Self(23);
    pub(crate) const FIRST_INTERNED: u32 = 24;

    /// Returns the reserved constant `TypeId` for a primitive `Type` with zero hashing or locking.
    #[inline]
    pub(crate) fn try_primitive(ty: &Type) -> Option<Self> {
        Some(match ty {
            Type::Error => Self::ERROR,
            Type::Unit => Self::UNIT,
            Type::Bool => Self::BOOL,
            Type::Char => Self::CHAR,
            Type::Utf8Char => Self::UTF8_CHAR,
            Type::String => Self::STRING,
            Type::Utf8String => Self::UTF8_STRING,
            Type::Integer(8, true) => Self::I8,
            Type::Integer(8, false) => Self::U8,
            Type::Integer(16, true) => Self::I16,
            Type::Integer(16, false) => Self::U16,
            Type::Integer(32, true) => Self::I32,
            Type::Integer(32, false) => Self::U32,
            Type::Integer(64, true) => Self::I64,
            Type::Integer(64, false) => Self::U64,
            Type::Integer(128, true) => Self::I128,
            Type::Integer(128, false) => Self::U128,
            Type::Binary(16) => Self::F16,
            Type::Binary(32) => Self::F32,
            Type::Binary(64) => Self::F64,
            Type::Decimal(64) => Self::D64,
            Type::Decimal(128) => Self::D128,
            Type::Rational(64) => Self::R64,
            Type::Rational(128) => Self::R128,
            _ => return None,
        })
    }

    #[cfg(test)]
    #[inline]
    pub(crate) const fn is_primitive(self) -> bool {
        self.0 < Self::FIRST_INTERNED
    }

    /// Returns the static `Type` for a reserved primitive `TypeId`, or `None` for interned types.
    #[cfg(test)]
    #[inline]
    pub(crate) fn primitive_type(self) -> Option<&'static Type> {
        static PRIMITIVES: [Type; 24] = [
            Type::Error,
            Type::Unit,
            Type::Bool,
            Type::Char,
            Type::Utf8Char,
            Type::String,
            Type::Utf8String,
            Type::Integer(8, true),
            Type::Integer(8, false),
            Type::Integer(16, true),
            Type::Integer(16, false),
            Type::Integer(32, true),
            Type::Integer(32, false),
            Type::Integer(64, true),
            Type::Integer(64, false),
            Type::Integer(128, true),
            Type::Integer(128, false),
            Type::Binary(16),
            Type::Binary(32),
            Type::Binary(64),
            Type::Decimal(64),
            Type::Decimal(128),
            Type::Rational(64),
            Type::Rational(128),
        ];
        PRIMITIVES.get(self.0 as usize)
    }
}

/// Deterministic 64-bit FNV-1a hasher for structural `Type` fingerprinting across shards.
struct FnvHasher(u64);

impl Default for FnvHasher {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for FnvHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

#[inline]
pub(crate) fn type_fingerprint(ty: &Type) -> u64 {
    let mut hasher = FnvHasher::default();
    Fingerprint(ty).hash(&mut hasher);
    hasher.finish()
}

const INTERN_SHARD_BITS: u32 = 6;
const INTERN_SHARDS: usize = 1 << INTERN_SHARD_BITS;
const INTERN_SHARD_MASK: usize = INTERN_SHARDS - 1;

#[derive(Default)]
struct InternShard {
    types: Vec<Arc<Type>>,
    index: HashMap<u64, Vec<u32>>,
}

static NEXT_INTERNER_ID: AtomicU64 = AtomicU64::new(1);

/// Sharded concurrent cross-module type interner (PB39 Phase 2).
///
/// Primitives resolve immediately to compile-time constant `TypeId`s without touching any shard.
/// Compound types hash deterministically into 64 independent shards; parallel workers layer a
/// lock-free [`WorkerTypeCache`] on top so hot checking and monomorphization paths experience
/// near-zero lock contention (S2).
pub(crate) struct TypeInterner {
    id: u64,
    shards: Box<[RwLock<InternShard>]>,
}

impl Default for TypeInterner {
    fn default() -> Self {
        Self::new()
    }
}

impl TypeInterner {
    pub(crate) fn new() -> Self {
        let shards: Vec<_> = (0..INTERN_SHARDS)
            .map(|_| RwLock::new(InternShard::default()))
            .collect();
        Self {
            id: NEXT_INTERNER_ID.fetch_add(1, Ordering::Relaxed),
            shards: shards.into_boxed_slice(),
        }
    }

    #[inline]
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    #[inline]
    fn encode(shard: usize, local: u32) -> TypeId {
        let encoded = TypeId::FIRST_INTERNED
            .checked_add(
                local
                    .checked_shl(INTERN_SHARD_BITS)
                    .expect("compiler limits bound interned type count")
                    | (shard as u32),
            )
            .expect("compiler limits bound interned type count");
        TypeId(encoded)
    }

    #[cfg(test)]
    #[inline]
    fn decode(id: TypeId) -> (usize, usize) {
        debug_assert!(!id.is_primitive());
        let raw = id.0 - TypeId::FIRST_INTERNED;
        (
            (raw as usize) & INTERN_SHARD_MASK,
            (raw >> INTERN_SHARD_BITS) as usize,
        )
    }

    /// Interns `ty`, returning its canonical `TypeId` and shared `Arc<Type>` for compound types.
    pub(crate) fn intern_with_hash(&self, ty: &Type, hash: u64) -> (TypeId, Option<Arc<Type>>) {
        if let Some(prim) = TypeId::try_primitive(ty) {
            return (prim, None);
        }
        let shard_idx = (hash as usize) & INTERN_SHARD_MASK;
        {
            let guard = self.shards[shard_idx]
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(bucket) = guard.index.get(&hash) {
                for &local in bucket {
                    let stored = &guard.types[local as usize];
                    if stored.as_ref() == ty {
                        return (Self::encode(shard_idx, local), Some(Arc::clone(stored)));
                    }
                }
            }
        }
        let mut guard = self.shards[shard_idx]
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(bucket) = guard.index.get(&hash) {
            for &local in bucket {
                let stored = &guard.types[local as usize];
                if stored.as_ref() == ty {
                    return (Self::encode(shard_idx, local), Some(Arc::clone(stored)));
                }
            }
        }
        let local = u32::try_from(guard.types.len()).expect("compiler limits bound interned types");
        let arc = Arc::new(ty.clone());
        guard.types.push(Arc::clone(&arc));
        guard.index.entry(hash).or_default().push(local);
        (Self::encode(shard_idx, local), Some(arc))
    }

    /// Interns `ty` into its canonical `TypeId`.
    #[cfg(test)]
    #[inline]
    pub(crate) fn intern(&self, ty: &Type) -> TypeId {
        if let Some(prim) = TypeId::try_primitive(ty) {
            return prim;
        }
        self.intern_with_hash(ty, type_fingerprint(ty)).0
    }

    /// Deduplicates `ty` against previously interned compound types, returning a clone that
    /// shares `Arc`-backed payloads (such as `Type::Function`) with the canonical entry.
    #[inline]
    pub(crate) fn canonical(&self, ty: &Type) -> Type {
        if TypeId::try_primitive(ty).is_some() {
            return ty.clone();
        }
        let (_, arc) = self.intern_with_hash(ty, type_fingerprint(ty));
        match arc {
            Some(stored) => stored.as_ref().clone(),
            None => ty.clone(),
        }
    }

    /// Resolves `id` to an owned `Type` (zero lock for primitives).
    #[cfg(test)]
    pub(crate) fn resolve(&self, id: TypeId) -> Type {
        if let Some(prim) = id.primitive_type() {
            return prim.clone();
        }
        let (shard_idx, local) = Self::decode(id);
        let guard = self.shards[shard_idx]
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        guard.types[local].as_ref().clone()
    }
}

/// Per-worker lock-free cache layered over a shared [`TypeInterner`] during parallel `check` and
/// `specialize` (PB39 Phase 2, S2).
#[derive(Default)]
pub(crate) struct WorkerTypeCache {
    interner_id: u64,
    local: HashMap<u64, Vec<(TypeId, Arc<Type>)>>,
    pub(crate) validated: HashSet<TypeId>,
}

impl WorkerTypeCache {
    pub(crate) fn sync_interner(&mut self, interner: &TypeInterner) -> bool {
        let id = interner.id();
        if self.interner_id != id {
            self.local.clear();
            self.validated.clear();
            self.interner_id = id;
            true
        } else {
            false
        }
    }

    #[inline]
    pub(crate) fn intern(&mut self, interner: &TypeInterner, ty: &Type) -> TypeId {
        if let Some(prim) = TypeId::try_primitive(ty) {
            return prim;
        }
        let hash = type_fingerprint(ty);
        if let Some(bucket) = self.local.get(&hash) {
            for (id, stored) in bucket {
                if stored.as_ref() == ty {
                    return *id;
                }
            }
        }
        let (id, arc) = interner.intern_with_hash(ty, hash);
        if let Some(arc) = arc {
            self.local.entry(hash).or_default().push((id, arc));
        }
        id
    }

    pub(crate) fn clear_all(&mut self) {
        self.interner_id = 0;
        self.local.clear();
        self.local.shrink_to_fit();
        self.validated.clear();
        self.validated.shrink_to_fit();
    }
}

enum Storage<'a> {
    Borrowed(&'a Type),
    Owned(Box<Type>),
    Child(ArenaTypeId, usize),
}

struct Node<'a> {
    storage: Storage<'a>,
    visited: bool,
}

#[derive(Default)]
pub(super) struct TypeArena<'a> {
    nodes: Vec<Node<'a>>,
    buckets: HashMap<u64, Vec<ArenaTypeId>>,
}

impl<'a> TypeArena<'a> {
    pub(super) fn borrowed(&mut self, ty: &'a Type) -> ArenaTypeId {
        self.intern(Storage::Borrowed(ty))
    }

    fn intern(&mut self, storage: Storage<'a>) -> ArenaTypeId {
        let (hash, existing) = self.find(self.resolve(&storage));
        existing.unwrap_or_else(|| self.insert(storage, hash))
    }

    fn owned(&mut self, ty: Type) -> ArenaTypeId {
        let (hash, existing) = self.find(&ty);
        existing.unwrap_or_else(|| self.insert(Storage::Owned(Box::new(ty)), hash))
    }

    fn find(&self, ty: &Type) -> (u64, Option<ArenaTypeId>) {
        let hash = self.buckets.hasher().hash_one(Fingerprint(ty));
        let existing = self
            .buckets
            .get(&hash)
            .and_then(|ids| ids.iter().find(|&&id| self.ty(id) == ty).copied());
        (hash, existing)
    }

    fn insert(&mut self, storage: Storage<'a>, hash: u64) -> ArenaTypeId {
        let id =
            ArenaTypeId(u32::try_from(self.nodes.len()).expect("compiler limits bound type nodes"));
        self.nodes.push(Node {
            storage,
            visited: false,
        });
        self.buckets.entry(hash).or_default().push(id);
        id
    }

    fn resolve<'b>(&'b self, storage: &'b Storage<'a>) -> &'b Type {
        match storage {
            Storage::Borrowed(ty) => ty,
            Storage::Owned(ty) => ty,
            Storage::Child(parent, index) => child(self.ty(*parent), *index),
        }
    }

    pub(super) fn ty(&self, id: ArenaTypeId) -> &Type {
        self.resolve(&self.nodes[id.0 as usize].storage)
    }

    pub(super) fn visit(&mut self, id: ArenaTypeId) -> bool {
        !std::mem::replace(&mut self.nodes[id.0 as usize].visited, true)
    }

    /// Keeps generated subtrees in one owner; child projections never clone a Type.
    pub(super) fn children(
        &mut self,
        id: ArenaTypeId,
        types: TypeContext<'a>,
        references: bool,
        pending: &mut Vec<ArenaTypeId>,
    ) {
        match self.ty(id) {
            Type::Record(record, arguments) if arguments.is_empty() => {
                let fields = &types.records[*record].fields;
                for (_, ty) in fields {
                    pending.push(self.borrowed(ty));
                }
                return;
            }
            Type::Union(union, arguments) if arguments.is_empty() => {
                let cases = &types.unions[*union].cases;
                for (_, ty) in cases {
                    if let Some(ty) = ty {
                        pending.push(self.borrowed(ty));
                    }
                }
                return;
            }
            Type::Record(record, arguments) => {
                let record = *record;
                // The value of an `Anchor<T>` is in the runtime's table, and an `ObjC.Weak<C>`
                // has the thread properties of `C` (M23): both type arguments count as parts.
                let is_anchor = types.records[record].origin == crate::ModuleOrigin::Std
                    && matches!(
                        types.records[record].name.as_str(),
                        "Anchor.Anchor" | "ObjC.Weak"
                    );
                let extra = if is_anchor {
                    arguments.to_vec()
                } else {
                    Vec::new()
                };
                let fields = types.record_fields(record, arguments);
                for ty in fields.into_iter().chain(extra) {
                    pending.push(self.owned(ty));
                }
                return;
            }
            Type::Union(union, arguments) => {
                let payloads = types.union_payloads(*union, arguments);
                for ty in payloads.into_iter().flatten() {
                    pending.push(self.owned(ty));
                }

                return;
            }
            _ => {}
        }
        let count = match self.ty(id) {
            Type::Reference(_, _) if references => 1,
            Type::Array(_)
            | Type::List(_)
            | Type::Vec(_)
            | Type::FixedArray(..)
            | Type::Shared(..) => 1,
            Type::Tuple(elements) => elements.len(),
            _ => 0,
        };
        for index in 0..count {
            let storage = match self.nodes[id.0 as usize].storage {
                Storage::Borrowed(ty) => Storage::Borrowed(child(ty, index)),
                _ => Storage::Child(id, index),
            };
            pending.push(self.intern(storage));
        }
    }
}

fn child(ty: &Type, index: usize) -> &Type {
    match ty {
        Type::Reference(inner, _)
        | Type::Array(inner)
        | Type::List(inner)
        | Type::Vec(inner)
        | Type::FixedArray(inner, _)
        | Type::Shared(inner, _) => inner,
        Type::Tuple(elements) => &elements[index],
        _ => unreachable!("only stored type children have projections"),
    }
}

struct Fingerprint<'a>(&'a Type);

impl Hash for Fingerprint<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let ty = self.0;
        std::mem::discriminant(ty).hash(state);
        let sequence = |types: &[Type], state: &mut H| {
            types.len().hash(state);
            for ty in types {
                Fingerprint(ty).hash(state);
            }
        };
        match ty {
            Type::Variable(name) => name.hash(state),
            Type::Infer(id) => id.hash(state),
            Type::Integer(bits, signed) => (bits, signed).hash(state),
            Type::Binary(bits) | Type::Decimal(bits) | Type::Rational(bits) => bits.hash(state),
            Type::FixedPoint(bits, scale) => {
                bits.hash(state);
                Fingerprint(scale).hash(state);
            }
            Type::Length(length) => length.hash(state),
            Type::Simd(simd) => {
                (simd.bits, simd.width).hash(state);
                std::mem::discriminant(&simd.kind).hash(state);
            }
            Type::Record(id, arguments) | Type::Union(id, arguments) => {
                id.hash(state);
                sequence(arguments, state);
            }
            Type::Array(inner)
            | Type::ArrayView(inner)
            | Type::List(inner)
            | Type::Vec(inner)
            | Type::Once(inner) => Fingerprint(inner).hash(state),
            Type::Reference(inner, mutable) => {
                mutable.hash(state);
                Fingerprint(inner).hash(state);
            }
            Type::Shared(inner, kind) => {
                std::mem::discriminant(kind).hash(state);
                Fingerprint(inner).hash(state);
            }
            Type::FixedArray(element, length) => {
                Fingerprint(element).hash(state);
                Fingerprint(length).hash(state);
            }
            Type::Tuple(elements) => sequence(elements, state),
            Type::Function(parameters, result) => {
                parameters.pure.hash(state);
                parameters.conventions.len().hash(state);
                for convention in &parameters.conventions {
                    std::mem::discriminant(convention).hash(state);
                }
                sequence(parameters, state);
                Fingerprint(result).hash(state);
            }
            Type::Handle(name, kind) => {
                name.hash(state);
                kind.hash(state);
            }
            Type::FnPtr(inner) => Fingerprint(inner).hash(state),
            Type::Application(head, arguments) => {
                Fingerprint(head).hash(state);
                sequence(arguments, state);
            }
            Type::Partial(partial) => {
                std::mem::discriminant(&partial.constructor).hash(state);
                if let Constructor::Record(id, arity) | Constructor::Union(id, arity) =
                    partial.constructor
                {
                    (id, arity).hash(state);
                }
                sequence(&partial.trailing, state);
            }
            Type::Dyn(dyn_type) => {
                dyn_type.classes.hash(state);
                (dyn_type.copy, dyn_type.send, dyn_type.borrowed).hash(state);
            }
            Type::Error
            | Type::Bool
            | Type::Unit
            | Type::Char
            | Type::Utf8Char
            | Type::String
            | Type::Utf8String => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interns_borrowed_owned_and_projected_types_without_cloning_children() {
        let types = TypeContext {
            records: &[],
            unions: &[],
        };
        let integer = Type::Integer(64, true);
        let array = Type::Array(Box::new(integer.clone()));
        let mut arena = TypeArena::default();
        let borrowed = arena.borrowed(&array);
        assert_eq!(arena.owned(array.clone()), borrowed);
        let owned = arena.owned(Type::List(Box::new(array.clone())));
        let mut pending = Vec::new();
        arena.children(owned, types, false, &mut pending);
        assert_eq!(pending.pop(), Some(borrowed));
        arena.children(borrowed, types, false, &mut pending);
        let element = pending.pop().unwrap();
        assert!(std::ptr::eq(arena.ty(element), child(&array, 0)));
        assert!(arena.visit(element));
        assert!(!arena.visit(element));
        assert_eq!(
            arena
                .nodes
                .iter()
                .filter(|node| matches!(node.storage, Storage::Owned(_)))
                .count(),
            1
        );
        let hash = arena.buckets.hasher().hash_one(Fingerprint(&array));
        arena.buckets.get_mut(&hash).unwrap().insert(0, owned);
        assert_eq!(
            arena.borrowed(&array),
            borrowed,
            "hash collisions use equality"
        );
    }

    #[test]
    fn generated_deep_types_have_one_owner_and_only_id_projections() {
        let mut ty = Type::Integer(64, true);
        for _ in 0..64 {
            ty = Type::Array(Box::new(ty));
        }
        let mut arena = TypeArena::default();
        let root = arena.owned(ty);
        let types = TypeContext {
            records: &[],
            unions: &[],
        };
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            if arena.visit(id) {
                arena.children(id, types, false, &mut pending);
            }
        }
        assert_eq!(arena.nodes.len(), 65);
        assert_eq!(
            arena
                .nodes
                .iter()
                .filter(|node| matches!(node.storage, Storage::Owned(_)))
                .count(),
            1
        );
        assert_eq!(
            arena
                .nodes
                .iter()
                .filter(|node| matches!(node.storage, Storage::Child(..)))
                .count(),
            64
        );
    }

    #[test]
    fn borrowed_deep_graph_removes_reference_walk_type_allocations() {
        let mut ty = Type::Integer(64, true);
        for _ in 0..64 {
            ty = Type::Array(Box::new(ty));
        }
        let mut original = vec![ty.clone()];
        let mut seen = std::collections::BTreeSet::new();
        let mut cloned_boxes = 64;
        while let Some(ty) = original.pop() {
            let mut depth = 0;
            let mut inner = &ty;
            while let Type::Array(element) = inner {
                depth += 1;
                inner = element;
            }
            cloned_boxes += depth;
            if seen.insert(ty.clone())
                && let Type::Array(inner) = ty
            {
                original.push(*inner);
            }
        }
        let mut arena = TypeArena::default();
        let root = arena.borrowed(&ty);
        let types = TypeContext {
            records: &[],
            unions: &[],
        };
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            if arena.visit(id) {
                arena.children(id, types, false, &mut pending);
            }
        }
        assert_eq!(cloned_boxes, 2144);
        assert!(
            arena
                .nodes
                .iter()
                .all(|node| matches!(node.storage, Storage::Borrowed(_)))
        );
        println!(
            "Type depth 64: reference clone Box allocations {cloned_boxes}; arena Type allocations 0; {} interned ids",
            arena.nodes.len()
        );
    }

    #[test]
    fn type_interner_reserves_primitives_and_deduplicates_across_threads() {
        let interner = Arc::new(TypeInterner::new());
        for raw in 0..TypeId::FIRST_INTERNED {
            let id = TypeId(raw);
            assert!(id.is_primitive());
            let ty = id.primitive_type().expect("reserved primitive");
            assert_eq!(TypeId::try_primitive(ty), Some(id));
            assert_eq!(interner.intern(ty), id);
            assert_eq!(interner.resolve(id), *ty);
        }
        let fn_ty = Type::function(vec![Type::Integer(64, false)], Type::Integer(64, false));
        let fn_ty_copy = Type::function(vec![Type::Integer(64, false)], Type::Integer(64, false));
        let canon_a = interner.canonical(&fn_ty);
        let canon_b = interner.canonical(&fn_ty_copy);
        assert_eq!(canon_a, canon_b);
        if let (Type::Function(pa, ra), Type::Function(pb, rb)) = (&canon_a, &canon_b) {
            assert!(Arc::ptr_eq(pa, pb), "canonical functions share Arc params");
            assert!(Arc::ptr_eq(ra, rb), "canonical functions share Arc result");
        } else {
            panic!("expected Type::Function");
        }
        let samples: Arc<Vec<Type>> = Arc::new(
            (0..128)
                .map(|i| {
                    Type::function(
                        vec![
                            Type::Record(i % 16, Box::default()),
                            Type::Integer(64, true),
                        ],
                        Type::Array(Box::new(Type::Record(i % 16, Box::default()))),
                    )
                })
                .collect(),
        );
        let handles: Vec<_> = (0..8)
            .map(|t| {
                let interner = Arc::clone(&interner);
                let samples = Arc::clone(&samples);
                std::thread::spawn(move || {
                    let mut cache = WorkerTypeCache::default();
                    cache.sync_interner(&interner);
                    let mut ids = Vec::with_capacity(samples.len());
                    for k in 0..samples.len() {
                        let idx = (k + t * 13) % samples.len();
                        let id = cache.intern(&interner, &samples[idx]);
                        assert!(!id.is_primitive());
                        assert_eq!(interner.resolve(id), samples[idx]);
                        ids.push((idx, id));
                    }
                    ids.sort_by_key(|(idx, _)| *idx);
                    ids
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        for other in &results[1..] {
            assert_eq!(other, &results[0], "all threads observe identical TypeIds");
        }
    }
}
