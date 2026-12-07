//! Conservative facts for internal functions, not the public ABI or closure adapters (PR01).
use super::*;

const BUDGET: usize = 200_000;

/// Minimum portable lower-bound size (in bytes) above which an immutable `Copy` aggregate
/// value parameter is promoted to a read-only pointer in internal function signatures (PR20).
pub(in crate::llvm) const PROMOTED_BYVAL_THRESHOLD: usize = 32;

/// Whether a value parameter of type `ty` is promoted to
/// `ptr readonly nocapture noundef nonnull align A dereferenceable(S)` in internal
/// `@tz.fn.*` / `@tz.specialized.*` signatures (PR20). Depends only on `(ty, module)` so
/// PB07 split codegen units agree on declarations without inspecting callee bodies.
pub(in crate::llvm) fn promoted_byval_param(
    ty: &Type,
    module: &CheckedModule,
) -> Option<(usize, usize)> {
    if !matches!(
        ty,
        Type::Record(..) | Type::Tuple(..) | Type::FixedArray(..)
    ) {
        return None;
    }
    let types = module.types();
    if !ty.is_copy(&types)
        || ty.needs_drop(&types)
        || !ty.is_frozen(&types)
        || ty.carries_loans(&types)
    {
        return None;
    }
    let (size, align) = layout_bound(ty, module, true);
    (size > PROMOTED_BYVAL_THRESHOLD).then_some((size, align))
}

/// The LLVM IR parameter type of an internal `@tz.fn.*` / `@tz.specialized.*` parameter:
/// `ptr` when PR20 promotes a large frozen `Copy` aggregate, otherwise `llvm_type(ty, module)`.
pub(in crate::llvm) fn param_llvm_type(ty: &Type, module: &CheckedModule) -> String {
    if promoted_byval_param(ty, module).is_some() {
        "ptr".into()
    } else {
        llvm_type(ty, module)
    }
}

#[derive(Default)]
pub(super) struct Metadata {
    tbaa: BTreeMap<String, usize>,
    nonnull: Option<usize>,
}

pub(super) struct Facts {
    pub parameters: Vec<String>,
    pub result: &'static str,
    pub memory: String,
}

fn scalar(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Integer(..)
            | Type::Binary(_)
            | Type::Decimal(_)
            | Type::FixedPoint(..)
            | Type::Rational(_)
            | Type::Bool
            | Type::Unit
            | Type::Char
            | Type::Utf8Char
    )
}

fn hidden(ty: &Type, module: &CheckedModule) -> bool {
    matches!(
        ty,
        Type::Shared(..)
            | Type::Handle(..)
            | Type::FnPtr(_)
            | Type::Function(..)
            | Type::Once(_)
            | Type::Dyn(_)
    ) || matches!(ty, Type::Record(id, _) if module.records[*id].opaque())
}

fn parameter_facts(function: &CheckedFunction, module: &CheckedModule) -> Vec<String> {
    let types = module.types();
    let mut captures = None;
    function
        .parameters
        .iter()
        .map(|parameter| {
            let ty = &parameter.ty;
            if scalar(ty) {
                return " noundef".into();
            }
            if let Some((size, align)) = promoted_byval_param(ty, module) {
                return format!(
                    " readonly nocapture noundef nonnull align {align} dereferenceable({size})"
                );
            }
            let Type::Reference(target, mutable) = ty else {
                return String::new();
            };
            if ty.slice_element().is_some() {
                return String::new();
            }
            let (size, align) = layout_bound(target, module, true);
            if size == 0 {
                return String::new();
            }
            // Stored references and hidden shared state are not unique just because their slot is.
            let isolated =
                !target.carries_loans(&types) && !types.reaches(target, |ty| hidden(ty, module));
            let frozen = target.is_frozen(&types);
            let mut attributes = String::new();
            if isolated && (*mutable || frozen) {
                attributes.push_str(" noalias");
            }
            if !*captures.get_or_insert_with(|| {
                function.signature.result.carries_loans(&types)
                    || function.parameters.iter().any(|parameter| {
                        !scalar(&parameter.ty)
                            && types.reaches(&parameter.ty, |ty| {
                                hidden(ty, module)
                                    || matches!(ty, Type::Reference(target, true) if target.carries_loans(&types))
                            })
                    })
            }) {
                attributes.push_str(" nocapture");
            }
            attributes.push_str(" noundef nonnull");
            if !mutable && frozen {
                attributes.push_str(" readonly");
            }
            let _ = write!(attributes, " align {align} dereferenceable({size})");
            attributes
        })
        .collect()
}

/// Whether a value of type `ty` is a descriptor whose field 1 is a length word that is never
/// negative (PR09): an array, a slice, a list, a `Vec`, a `string` or a `utf8string`. A `Maybe` of
/// an array or a string is not, even with the same LLVM type: its `None` is a negative length.
fn has_length_word(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::String | Type::Utf8String
    ) || ty.slice_element().is_some()
}

impl FunctionEmitter<'_, '_> {
    /// PR09: tells LLVM that `word`, the length word (field 1) of a collection or string descriptor,
    /// is in `0 ..= i64::MAX`. Every descriptor of these types holds this (a string's word keeps
    /// bit 63 clear beside the Latin-1 mark of bit 62), and an unsigned bounds check is only sound
    /// because of it, so the fact trusts nothing new. An aggregate load cannot carry `!range` and an
    /// aggregate parameter cannot carry `range(...)`, so the fact is an `llvm.assume`, which
    /// code generation drops at every level.
    pub(super) fn assume_length(&mut self, word: &str) {
        let nonnegative = self.value(format!("icmp sge i64 {word}, 0"));
        self.intrinsics
            .insert("declare void @llvm.assume(i1)".into());
        self.instruction(format!("call void @llvm.assume(i1 {nonnegative})"));
    }

    /// PR09: the length facts of the descriptor parameters, once at the head of the body. The
    /// parameter `%pN` is the head's phi, so a fact holds for every round of a self tail call too.
    pub(super) fn assume_parameter_lengths(&mut self) {
        let function = self.function;
        for (index, parameter) in function.parameters.iter().enumerate() {
            if has_length_word(&parameter.ty) {
                let ty = self.ty(&parameter.ty);
                let word = self.value(format!("extractvalue {ty} %p{index}, 1"));
                self.assume_length(&word);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Stack,
    Argument(usize),
    ReadOnlyArgument,
    Buffer(usize),
    Allocation,
    Descriptor(usize),
    /// PR16: the record that the parameter root borrows: the parameter or a reload of it.
    Record(usize),
    /// PR16: exactly the slot of the field at LLVM position `.1` of that record.
    Field(usize, usize),
    /// PR16: another place inside that record: a GEP whose first index is 0 from one of these.
    Inside(usize),
}

struct Root {
    storage: String,
    exclusive: bool,
    /// PR16: the record parameter and the field position of the array whose buffer this is.
    field: Option<(usize, usize)>,
}

/// PR16: at most this many array fields get a scope of their own in one function, the first in
/// the order of the parameters and the positions of the fields.
const FIELD_SCOPES: usize = 16;

/// PR16: a borrowed record whose storage, and the buffers of whose arrays, no other root reaches
/// while the call runs: it holds no loan and no hidden or shared state, and under a shared borrow
/// nothing in it changes (the condition of `noalias` in `parameter_facts`).
fn record_root(target: &Type, exclusive: bool, module: &CheckedModule) -> bool {
    let types = module.types();
    matches!(target, Type::Record(..))
        && !target.carries_loans(&types)
        && !types.reaches(target, |ty| hidden(ty, module))
        && (exclusive || target.is_frozen(&types))
}

/// PR16: the origin of `getelementptr inbounds {ty}, ptr {base}{indices}` from a pointer into a
/// borrowed record. A first index of 0 keeps the address inside the object at the base (the
/// emitter types each step by the value that it is in); `{record}, ptr %pN, i32 0, i32 K` is the
/// slot of field K. Any other step has no origin, and the scan of `provenance` counts it as an
/// escape of the record.
fn record_step(
    ty: &str,
    indices: &str,
    base: Origin,
    record: &str,
    fields: usize,
) -> Option<Origin> {
    let (Origin::Record(root) | Origin::Field(root, _) | Origin::Inside(root)) = base else {
        return None;
    };
    let mut indices = indices.split(", ").skip(1);
    if !matches!(indices.next(), Some("i32 0" | "i64 0")) {
        return None;
    }
    if base != Origin::Record(root) {
        return Some(Origin::Inside(root));
    }
    if ty != record {
        return None;
    }
    let field = indices
        .next()
        .and_then(|index| index.strip_prefix("i32 ")?.parse::<usize>().ok())
        .filter(|field| *field < fields);
    Some(match (field, indices.next()) {
        (Some(field), None) => Origin::Field(root, field),
        _ => Origin::Inside(root),
    })
}

fn instruction(line: &str) -> (Option<&str>, &str) {
    let line = line.trim();
    let line = if line.contains('!') {
        line.split(", !").next().unwrap()
    } else {
        line
    };
    let Some((value, rhs)) = line.split_once('=') else {
        return (None, line);
    };
    if let Some(value) = value.strip_suffix(' ')
        && let Some(rhs) = rhs.strip_prefix(' ')
    {
        return (Some(value), rhs);
    }
    match line.split_once(" = ") {
        Some((value, rhs)) => (Some(value), rhs),
        None => (None, line),
    }
}

fn operand(text: &str) -> &str {
    text.split([',', ' ', ')', ']']).next().unwrap_or("")
}

/// Only the emitted simple load/store grammar; atomics, aggregates with inline types, and
/// unfamiliar instructions fail closed instead of acquiring a guessed access type.
fn access(rhs: &str) -> Option<(&str, &str, bool)> {
    if let Some(load) = rhs.strip_prefix("load ") {
        let (ty, address) = load.split_once(", ptr ")?;
        return (!ty.contains(' ')).then(|| (ty, operand(address), false));
    }
    let store = rhs.strip_prefix("store ")?;
    let (value, address) = store.split_once(", ptr ")?;
    let (ty, _) = value.split_once(' ')?;
    Some((ty, operand(address), true))
}

fn memory_free_call(rhs: &str) -> bool {
    if !rhs.contains("call ") {
        return false;
    }
    let Some((_, name)) = rhs.split_once('@') else {
        return false;
    };
    let name = name.split('(').next().unwrap_or("");
    // An assumption (a length fact of PR09, the counter of a narrow range loop) holds by
    // construction and only informs the optimizer; Clang too keeps `memory(none)` on a function
    // with an `llvm.assume`.
    if name == "llvm.assume" {
        return true;
    }
    // Do not classify constrained FP, memory, pointer, target-specific or experimental intrinsics.
    [
        "llvm.sqrt.",
        "llvm.fma.",
        "llvm.fabs.",
        "llvm.copysign.",
        "llvm.floor.",
        "llvm.ceil.",
        "llvm.trunc.",
        "llvm.roundeven.",
        "llvm.ctpop.",
        "llvm.bswap.",
        "llvm.bitreverse.",
        "llvm.sadd.with.overflow.",
        "llvm.uadd.with.overflow.",
        "llvm.ssub.with.overflow.",
        "llvm.usub.with.overflow.",
        "llvm.smul.with.overflow.",
        "llvm.umul.with.overflow.",
        "llvm.fptosi.sat.",
        "llvm.fptoui.sat.",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

fn nonmemory_instruction(rhs: &str) -> bool {
    if rhs.ends_with(':') || rhs == "]" {
        return true;
    }
    let opcode = rhs.split_whitespace().next().unwrap_or("");
    matches!(
        opcode,
        "ret"
            | "br"
            | "switch"
            | "unreachable"
            | "phi"
            | "select"
            | "add"
            | "sub"
            | "mul"
            | "udiv"
            | "sdiv"
            | "urem"
            | "srem"
            | "shl"
            | "lshr"
            | "ashr"
            | "and"
            | "or"
            | "xor"
            | "fneg"
            | "fadd"
            | "fsub"
            | "fmul"
            | "fdiv"
            | "frem"
            | "icmp"
            | "fcmp"
            | "trunc"
            | "zext"
            | "sext"
            | "fptrunc"
            | "fpext"
            | "fptoui"
            | "fptosi"
            | "uitofp"
            | "sitofp"
            | "ptrtoint"
            | "inttoptr"
            | "bitcast"
            | "getelementptr"
            | "alloca"
            | "extractvalue"
            | "insertvalue"
            | "extractelement"
            | "insertelement"
            | "shufflevector"
    ) || (opcode
        .strip_prefix('i')
        .is_some_and(|bits| bits.parse::<u16>().is_ok())
        && rhs.contains(", label %"))
}

#[derive(Clone, Copy)]
pub(super) enum MetaId {
    Concrete(usize),
    Deferred(u32),
}

impl std::fmt::Display for MetaId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Concrete(id) => write!(f, "{id}"),
            Self::Deferred(slot) => write!(f, "\x1f{slot}\x1f"),
        }
    }
}

fn metadata(globals: &mut Globals, content: impl AsRef<str>) -> MetaId {
    if let Some(deferred) = &mut globals.deferred {
        let slot = deferred.push(DeferredOp::Metadata(content.as_ref().to_owned()));
        return MetaId::Deferred(slot);
    }
    let id = globals.next_metadata;
    globals.next_metadata += 1;
    globals
        .definitions
        .push(format!("!{id} = {}", content.as_ref()));
    MetaId::Concrete(id)
}

fn metadata_distinct(globals: &mut Globals, render: impl FnOnce(MetaId) -> String) -> MetaId {
    if let Some(deferred) = &mut globals.deferred {
        let slot = deferred.reserve();
        let body = render(MetaId::Deferred(slot));
        deferred.set(slot, DeferredOp::Metadata(body));
        return MetaId::Deferred(slot);
    }
    let id = globals.next_metadata;
    globals.next_metadata += 1;
    let body = render(MetaId::Concrete(id));
    globals.definitions.push(format!("!{id} = {body}"));
    MetaId::Concrete(id)
}

pub(super) fn concrete_tbaa(globals: &mut Globals, storage: &str) -> usize {
    if let Some(id) = globals.facts.tbaa.get(storage) {
        return *id;
    }
    let byte = if let Some(id) = globals.facts.tbaa.get("byte") {
        *id
    } else {
        let MetaId::Concrete(root) = metadata(globals, "!{!\"Tsuzuri scalar storage\"}") else {
            unreachable!("concrete_tbaa requires concrete globals");
        };
        let MetaId::Concrete(byte) = metadata(
            globals,
            format!("!{{!\"omnipotent byte\", !{root}, i64 0}}"),
        ) else {
            unreachable!("concrete_tbaa requires concrete globals");
        };
        globals.facts.tbaa.insert("byte".into(), byte);
        byte
    };
    let MetaId::Concrete(base) = metadata(globals, format!("!{{!\"{storage}\", !{byte}, i64 0}}"))
    else {
        unreachable!("concrete_tbaa requires concrete globals");
    };
    let MetaId::Concrete(tag) = metadata(globals, format!("!{{!{base}, !{base}, i64 0}}")) else {
        unreachable!("concrete_tbaa requires concrete globals");
    };
    globals.facts.tbaa.insert(storage.into(), tag);
    tag
}

pub(super) fn concrete_nonnull(globals: &mut Globals) -> usize {
    match globals.facts.nonnull {
        Some(id) => id,
        None => {
            let MetaId::Concrete(id) = metadata(globals, "!{}") else {
                unreachable!("concrete_nonnull requires concrete globals");
            };
            globals.facts.nonnull = Some(id);
            id
        }
    }
}

fn tbaa(globals: &mut Globals, storage: &str) -> MetaId {
    if let Some(deferred) = &mut globals.deferred {
        if let Some(&slot) = deferred.local_tbaa.get(storage) {
            return MetaId::Deferred(slot);
        }
        let slot = deferred.push(DeferredOp::Tbaa(storage.to_owned()));
        deferred.local_tbaa.insert(storage.to_owned(), slot);
        return MetaId::Deferred(slot);
    }
    MetaId::Concrete(concrete_tbaa(globals, storage))
}

fn nonnull_meta(globals: &mut Globals) -> MetaId {
    if let Some(deferred) = &mut globals.deferred {
        if let Some(slot) = deferred.local_nonnull {
            return MetaId::Deferred(slot);
        }
        let slot = deferred.push(DeferredOp::Nonnull);
        deferred.local_nonnull = Some(slot);
        return MetaId::Deferred(slot);
    }
    MetaId::Concrete(concrete_nonnull(globals))
}

fn tbaa_scalar(storage: &str) -> bool {
    // Byte accesses remain untagged and alias every typed access. Signedness and decimal/binary
    // encodings sharing an LLVM integer representation intentionally share their node.
    matches!(storage, "i16" | "i32" | "i64" | "i128" | "float" | "double")
}

fn scopes(
    roots: &BTreeMap<usize, Root>,
    globals: &mut Globals,
) -> BTreeMap<usize, (MetaId, Option<MetaId>)> {
    if roots.len() < 2 || !roots.values().any(|root| root.exclusive) {
        return BTreeMap::new();
    }
    let domain = metadata_distinct(globals, |domain| {
        format!("distinct !{{!{domain}, !\"Tsuzuri loans\"}}")
    });
    let mut nodes = BTreeMap::new();
    for (index, root) in roots {
        let name = match root.field {
            Some((parameter, field)) => format!("argument {parameter} field {field}"),
            None => format!("argument {index}"),
        };
        let node = metadata_distinct(globals, |node| {
            format!("distinct !{{!{node}, !{domain}, !\"{name}\"}}")
        });
        nodes.insert(*index, node);
    }
    roots
        .iter()
        .map(|(index, root)| {
            let own = metadata(globals, format!("!{{!{}}}", nodes[index]));
            let others = roots
                .iter()
                .filter(|(other, other_root)| {
                    *other != index && (root.exclusive || other_root.exclusive)
                })
                .map(|(other, _)| format!("!{}", nodes[other]))
                .collect::<Vec<_>>();
            let other = (!others.is_empty())
                .then(|| metadata(globals, format!("!{{{}}}", others.join(", "))));
            (*index, (own, other))
        })
        .collect()
}

/// A small, closed SSA grammar over the emitter's own instructions. In particular a loaded
/// pointer is NOT based on the pointer it was loaded through. Only a private single-store spill
/// forwards an already-proven value; arbitrary loads, phi/select and pointer casts do not. The one
/// other load that yields a root is that of the descriptor of an array that stays in a field of a
/// borrowed record for the whole call (PR16).
fn provenance(
    function: &CheckedFunction,
    module: &CheckedModule,
    allocas: &[String],
    instructions: &[(Option<&str>, &str)],
) -> (BTreeMap<String, Origin>, BTreeMap<usize, Root>) {
    let mut values = BTreeMap::new();
    let mut roots = BTreeMap::new();
    // PR16: the LLVM type of each borrowed record, and the types of its fields in LLVM order.
    let mut records = BTreeMap::new();
    for (index, parameter) in function.parameters.iter().enumerate() {
        let ty = &parameter.ty;
        if promoted_byval_param(ty, module).is_some() {
            values.insert(format!("%p{index}"), Origin::ReadOnlyArgument);
            continue;
        }
        let Type::Reference(target, exclusive) = ty else {
            continue;
        };
        let (storage, origin) = if let Some(element) = ty.slice_element() {
            if !scalar(element) {
                continue;
            }
            (llvm_type(element, module), Origin::Descriptor(index))
        } else if scalar(target) {
            (llvm_type(target, module), Origin::Argument(index))
        } else if record_root(target, *exclusive, module) {
            let fields: Vec<_> = layout::physical_fields(target, module)
                .into_iter()
                .map(|(_, field)| {
                    let storage = llvm_type(&field, module);
                    (field, storage)
                })
                .collect();
            records.insert(index, (llvm_type(target, module), fields));
            // A record is no scalar storage, so its accesses get no TBAA tag.
            (String::new(), Origin::Record(index))
        } else {
            continue;
        };
        roots.insert(
            index,
            Root {
                storage,
                exclusive: *exclusive,
                field: None,
            },
        );
        values.insert(format!("%p{index}"), origin);
    }
    let mut slots = BTreeSet::new();
    for line in allocas {
        let (Some(value), rhs) = instruction(line) else {
            continue;
        };
        if rhs.starts_with("alloca ") {
            slots.insert(value.to_owned());
            values.insert(value.to_owned(), Origin::Stack);
        }
    }
    let mut stored = BTreeMap::<String, Option<String>>::new();
    let mut exposed = BTreeSet::new();
    for &(_, rhs) in instructions {
        let memory = access(rhs);
        if let Some((_, address, true)) = memory
            && slots.contains(address)
        {
            let source = rhs
                .strip_prefix("store ")
                .and_then(|text| text.split_once(' '))
                .map(|(_, value)| operand(value).to_owned());
            stored
                .entry(address.to_owned())
                .and_modify(|value| *value = None)
                .or_insert(source);
        }
        // A slot used anywhere except as the direct address of a load/store can be aliased.
        for token in
            rhs.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')' | '[' | ']'))
        {
            if token.starts_with('%')
                && slots.contains(token)
                && !memory.is_some_and(|(_, address, _)| address == token)
            {
                exposed.insert(token.to_owned());
            }
        }
    }
    stored
        .retain(|slot, source| slots.contains(slot) && !exposed.contains(slot) && source.is_some());
    let candidates: Vec<_> = instructions
        .iter()
        .copied()
        .filter(|(value, rhs)| {
            value.is_some()
                && (rhs.starts_with("call ptr @tz.alloc(")
                    || rhs.starts_with("getelementptr inbounds ")
                    || rhs.starts_with("extractvalue %tz.array ")
                    || rhs.starts_with("insertvalue %tz.array ")
                    || rhs.starts_with("load %tz.array, ptr ")
                    || access(rhs)
                        .is_some_and(|(_, address, store)| !store && stored.contains_key(address)))
        })
        .collect();
    // `buffers` maps a field that keeps its array to the root of the array's buffer (PR16).
    let propagate = |values: &mut BTreeMap<String, Origin>,
                     buffers: &BTreeMap<(usize, usize), usize>| {
        for _ in 0..8 {
            let previous = values.len();
            for &(value, rhs) in &candidates {
                let value = value.unwrap();
                if values.contains_key(value) {
                    continue;
                }
                let origin = if rhs.starts_with("call ptr @tz.alloc(") {
                    Some(Origin::Allocation)
                } else if let Some(gep) = rhs.strip_prefix("getelementptr inbounds ") {
                    gep.split_once(", ptr ").and_then(|(ty, pointer)| {
                        let base = operand(pointer);
                        match values.get(base).copied()? {
                            Origin::Descriptor(_) => None,
                            origin @ (Origin::Record(root)
                            | Origin::Field(root, _)
                            | Origin::Inside(root)) => {
                                let (record, fields) = &records[&root];
                                record_step(
                                    ty,
                                    &pointer[base.len()..],
                                    origin,
                                    record,
                                    fields.len(),
                                )
                            }
                            origin => Some(origin),
                        }
                    })
                } else if let Some(extract) = rhs.strip_prefix("extractvalue %tz.array ") {
                    extract.split_once(", ").and_then(|(descriptor, index)| {
                        if index != "0" {
                            return None;
                        }
                        match values.get(descriptor) {
                            Some(Origin::Descriptor(root)) => Some(Origin::Buffer(*root)),
                            _ => None,
                        }
                    })
                } else if let Some(insert) = rhs.strip_prefix("insertvalue %tz.array ") {
                    insert.split_once(", ").and_then(|(descriptor, field)| {
                        if let Some(data) = field.strip_prefix("ptr ")
                            && let Some((data, "0")) = data.split_once(", ")
                            && let Some(Origin::Buffer(root)) = values.get(data)
                        {
                            return Some(Origin::Descriptor(*root));
                        }
                        if field.starts_with("i64 ") && field.ends_with(", 1") {
                            return values
                                .get(descriptor)
                                .copied()
                                .filter(|origin| matches!(origin, Origin::Descriptor(_)));
                        }
                        None
                    })
                } else if let Some((_, address, false)) = access(rhs) {
                    match (stored.get(address), values.get(address)) {
                        (Some(source), _) => source
                            .as_ref()
                            .and_then(|source| values.get(source).copied()),
                        (None, Some(Origin::Field(root, field)))
                            if rhs.starts_with("load %tz.array, ptr ") =>
                        {
                            buffers
                                .get(&(*root, *field))
                                .copied()
                                .map(Origin::Descriptor)
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some(origin) = origin {
                    values.insert(value.to_owned(), origin);
                }
            }
            if values.len() == previous {
                break;
            }
        }
    };
    propagate(&mut values, &BTreeMap::new());
    if records.is_empty() {
        return (values, roots);
    }
    // PR16: an array keeps the buffer that its field held at the call for the whole call when
    // nothing writes the field's slot: no store to the slot, no other store into the record (it
    // may cover the slot), and no use of a pointer into the record except as the address of a
    // load or store, the base of a GEP that stays inside, or the value of the one store of a
    // private slot. A callee or a merged pointer that gets the slot of field K can replace only
    // field K's array (there is no pointer arithmetic in the language). Otherwise the old and the
    // new buffer of a replaced array, or a buffer swapped in from another field, would share one
    // scope. `(root, None)` stands for every field of the record.
    let mut replaced = BTreeSet::new();
    let inside = |token: &str| match values.get(token) {
        Some(Origin::Record(root) | Origin::Inside(root)) => Some((*root, None)),
        Some(Origin::Field(root, field)) => Some((*root, Some(*field))),
        _ => None,
    };
    for &(value, rhs) in instructions {
        let memory = access(rhs);
        let gep = rhs
            .strip_prefix("getelementptr inbounds ")
            .and_then(|gep| gep.split_once(", ptr "))
            .map(|(_, pointer)| operand(pointer));
        let mut allowed = match memory {
            Some((_, address, _)) => Some(address),
            None => gep.filter(|_| value.and_then(inside).is_some()),
        };
        for token in
            rhs.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')' | '[' | ']'))
        {
            let Some((root, field)) = inside(token) else {
                continue;
            };
            if allowed == Some(token) {
                allowed = None;
                if let Some((ty, _, true)) = memory {
                    let slot = field.filter(|field| records[&root].1[*field].1 == ty);
                    replaced.insert((root, slot));
                }
            } else if gep == Some(token) {
                // A step that leaves the record: its result has no origin to follow.
                replaced.insert((root, None));
            } else if !memory
                .is_some_and(|(_, address, store)| store && stored.contains_key(address))
            {
                replaced.insert((root, field));
            }
        }
    }
    let mut kept = BTreeMap::new();
    for &(_, rhs) in instructions {
        if let Some(address) = rhs.strip_prefix("load %tz.array, ptr ")
            && let Some(&Origin::Field(root, field)) = values.get(operand(address))
            && !replaced.contains(&(root, None))
            && !replaced.contains(&(root, Some(field)))
            && let Type::Array(element) = &records[&root].1[field].0
            && scalar(element)
        {
            kept.entry((root, field))
                .or_insert_with(|| llvm_type(element, module));
        }
    }
    let mut buffers = BTreeMap::new();
    for ((root, field), storage) in kept.into_iter().take(FIELD_SCOPES) {
        let key = function.parameters.len() + buffers.len();
        let exclusive = roots[&root].exclusive;
        roots.insert(
            key,
            Root {
                storage,
                exclusive,
                field: Some((root, field)),
            },
        );
        buffers.insert((root, field), key);
    }
    if !buffers.is_empty() {
        propagate(&mut values, &buffers);
    }
    (values, roots)
}

fn memory_summarizable(instructions: &[(Option<&str>, &str)]) -> bool {
    instructions.iter().all(|&(_, rhs)| {
        // LLVM may discard an unused call described as memory-free, including at WASM -O0.
        // Language traps and termination are observable. Do not summarize branching bodies
        // without a separate totality proof, and never classify llvm.trap as a pure intrinsic.
        if rhs.starts_with("br ") || rhs.starts_with("switch ") || rhs == "unreachable" {
            return false;
        }
        if rhs.contains("call ") && !memory_free_call(rhs) {
            return false;
        }
        if [
            "atomicrmw ",
            "cmpxchg ",
            "fence ",
            "load atomic ",
            "load volatile ",
            "store atomic ",
            "store volatile ",
        ]
        .iter()
        .any(|word| rhs.starts_with(word))
        {
            return false;
        }
        access(rhs).is_some()
            || (!rhs.starts_with("load ")
                && !rhs.starts_with("store ")
                && (rhs.contains("call ") || nonmemory_instruction(rhs)))
    })
}

fn memory_effects(
    instructions: &[(Option<&str>, &str)],
    values: &BTreeMap<String, Origin>,
) -> String {
    let (mut read, mut write) = (false, false);
    for &(_, rhs) in instructions {
        if let Some((_, address, storing)) = access(rhs) {
            match values.get(address) {
                Some(Origin::Stack) => {}
                Some(Origin::Argument(_) | Origin::ReadOnlyArgument) => {
                    read |= !storing;
                    write |= storing;
                }
                _ => return String::new(),
            }
        }
    }
    match (read, write) {
        (false, false) => " memory(none)",
        (true, false) => " memory(argmem: read)",
        (false, true) => " memory(argmem: write)",
        (true, true) => " memory(argmem: readwrite)",
    }
    .into()
}

fn defined_result(function: &CheckedFunction, instructions: &[(Option<&str>, &str)]) -> bool {
    scalar(&function.signature.result)
        && function.parameters.iter().all(|parameter| {
            scalar(&parameter.ty)
                || matches!(&parameter.ty, Type::Reference(target, _) if scalar(target))
        })
        && instructions.iter().all(|&(_, rhs)| {
            (access(rhs).is_some() || nonmemory_instruction(rhs) || memory_free_call(rhs))
                && (!rhs.contains("call ") || memory_free_call(rhs))
                && !rhs
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| matches!(word, "poison" | "undef" | "nsw" | "nuw" | "exact"))
                && ![
                    "sdiv ",
                    "udiv ",
                    "srem ",
                    "urem ",
                    "shl ",
                    "lshr ",
                    "ashr ",
                    "fptosi ",
                    "fptoui ",
                    "extractelement ",
                    "shufflevector ",
                ]
                .iter()
                .any(|opcode| rhs.starts_with(opcode))
        })
}

/// These two lifted builtins access only their scalar slice (plus disjoint trap state). Their
/// call-site scopes follow the accesses when LLVM inlines the wrapper and the builtin. Never
/// extend this to element Drop, callbacks or an arbitrary function with a similar signature.
fn scalar_slice_call(
    rhs: &str,
    module: &CheckedModule,
    values: &BTreeMap<String, Origin>,
) -> Option<usize> {
    if !rhs.contains('@') {
        return None;
    }
    let (_, call) = rhs.split_once(" @tz.fn.$builtin.")?;
    let (name, arguments) = call.split_once('(')?;
    let id = name.rsplit_once('.')?.1.parse::<usize>().ok()?;
    let function = module.functions.get(id)?;
    if function.module != "$builtin" || function.name != name {
        return None;
    }
    let TypedExprKind::Call(callee, _) = &function.body.kind else {
        return None;
    };
    let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind else {
        return None;
    };
    if !matches!(instance.builtin, Builtin::ArrayWrite | Builtin::ArraySwapIn)
        || !function
            .signature
            .parameters
            .last()?
            .slice_element()
            .is_some_and(scalar)
    {
        return None;
    }
    // The slice is the last argument, after the scalars (an index and a value or a second index).
    let descriptor = operand(arguments.rsplit_once(", ")?.1.strip_prefix("%tz.array ")?);
    match values.get(descriptor) {
        Some(Origin::Descriptor(root)) => Some(*root),
        _ => None,
    }
}

pub(super) fn apply(
    module: &CheckedModule,
    function: &CheckedFunction,
    allocas: &[String],
    lines: &mut Vec<String>,
    single_entry: bool,
    globals: &mut Globals,
    intrinsics: &mut BTreeSet<String>,
) -> Facts {
    let mut facts = Facts {
        parameters: vec![String::new(); function.parameters.len()],
        result: "",
        memory: String::new(),
    };
    if function.capture_count != 0 || function.is_once {
        return facts;
    }
    facts.parameters = parameter_facts(function, module);
    if !single_entry {
        // Updated self-tail phis never use the entry arguments' pointer provenance.
        return facts;
    }
    // A larger or unfamiliar body simply has fewer optimization facts, not different semantics.
    if lines
        .iter()
        .try_fold(BUDGET, |remaining, line| {
            remaining.checked_sub(line.len().saturating_add(16))
        })
        .is_none()
        || function.parameters.len() > 64
        || lines.iter().any(|line| line.contains('\n'))
    {
        return facts;
    }
    let instructions: Vec<_> = lines.iter().map(|line| instruction(line)).collect();
    if defined_result(function, &instructions) {
        facts.result = "noundef ";
    }
    let summarize_memory = memory_summarizable(&instructions);
    let has_roots = function.parameters.iter().any(|parameter| {
        matches!(&parameter.ty, Type::Reference(target, exclusive) if scalar(target)
            || parameter.ty.slice_element().is_some_and(scalar)
            || record_root(target, *exclusive, module))
    });
    let metadata_needed = has_roots
        || instructions
            .iter()
            .any(|&(_, rhs)| rhs.starts_with("call ptr @tz.alloc("));
    // Without a loan root or allocation there is no access metadata to emit. A body
    // already excluded from memory summaries needs no pointer/spill analysis either.
    if !metadata_needed && !summarize_memory {
        return facts;
    }
    let (values, roots) = provenance(function, module, allocas, &instructions);
    if summarize_memory {
        facts.memory = memory_effects(&instructions, &values);
    }
    if !metadata_needed {
        return facts;
    }
    drop(instructions);
    let callbacks = !roots.is_empty()
        && function.parameters.iter().any(|parameter| {
            !scalar(&parameter.ty)
                && module
                    .types()
                    .reaches(&parameter.ty, |ty| hidden(ty, module))
        });
    let scope = if callbacks {
        BTreeMap::new()
    } else {
        scopes(&roots, globals)
    };
    for line in lines.iter_mut() {
        let (value, rhs) = instruction(line);
        let mut suffix = String::new();
        let call_root = (!scope.is_empty())
            .then(|| scalar_slice_call(rhs, module, &values))
            .flatten();
        let allocation = rhs.starts_with("call ptr @tz.alloc(");
        if let Some(root) = call_root
            && let Some((own, other)) = scope.get(&root)
        {
            let _ = write!(suffix, ", !alias.scope !{own}");
            if let Some(other) = other {
                let _ = write!(suffix, ", !noalias !{other}");
            }
        }
        if let Some((ty, address, store)) = access(rhs)
            && let Some(origin) = values.get(address)
        {
            // The storage of a record root is empty: its accesses get a scope but no TBAA tag.
            if let Origin::Argument(root)
            | Origin::Buffer(root)
            | Origin::Record(root)
            | Origin::Field(root, _)
            | Origin::Inside(root) = origin
                && !callbacks
            {
                if let Some((own, other)) = scope.get(root) {
                    let _ = write!(suffix, ", !alias.scope !{own}");
                    if let Some(other) = other {
                        let _ = write!(suffix, ", !noalias !{other}");
                    }
                }
                if roots[root].storage == ty && tbaa_scalar(ty) {
                    let tag = tbaa(globals, ty);
                    let _ = write!(suffix, ", !tbaa !{tag}");
                }
            }
            if !store
                && ty == "ptr"
                && let Some(value) = value
                && matches!(
                    values.get(value),
                    Some(Origin::Allocation | Origin::Argument(_))
                )
            {
                let id = nonnull_meta(globals);
                let _ = write!(suffix, ", !nonnull !{id}");
            }
        }
        if allocation {
            let at = line.find("call ptr @tz.alloc(").unwrap() + "call ".len();
            line.insert_str(at, "nonnull ");
        }
        line.push_str(&suffix);
    }
    if !scope.is_empty() {
        // The declaration models dynamic scope state, not ordinary argument memory.
        facts.memory.clear();
        intrinsics.insert("declare void @llvm.experimental.noalias.scope.decl(metadata)".into());
        let declarations = scope.values().map(|(own, _)| {
            format!("  call void @llvm.experimental.noalias.scope.decl(metadata !{own})")
        });
        lines.splice(0..0, declarations);
    }
    facts
}

fn local_tokens(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let bytes = text.as_bytes();
    let mut cursor = 0;
    std::iter::from_fn(move || {
        while cursor < bytes.len() {
            match bytes[cursor] {
                b';' => {
                    cursor = bytes.len();
                    return None;
                }
                b'"' => cursor = traps::quoted_end(bytes, cursor).unwrap_or(bytes.len()),
                b'%' => {
                    let start = cursor;
                    cursor += 1;
                    while bytes.get(cursor).is_some_and(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$' | b'-')
                    }) {
                        cursor += 1;
                    }
                    return Some((start, &text[start..cursor]));
                }
                _ => cursor += 1,
            }
        }
        None
    })
}

fn replace_locals(text: &str, aliases: &BTreeMap<String, String>) -> String {
    let mut output = String::new();
    let mut copied = 0;
    for (start, token) in local_tokens(text) {
        if let Some(value) = aliases.get(token) {
            output.push_str(&text[copied..start]);
            output.push_str(value);
            copied = start + token.len();
        }
    }
    output.push_str(&text[copied..]);
    output
}

fn unquoted_local(value: &str) -> bool {
    local_tokens(value)
        .next()
        .is_some_and(|(start, token)| start == 0 && token == value && token.len() > 1)
}

fn integer_ir(ty: &str) -> bool {
    ty.strip_prefix('i').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn private_integer_slots<'a>(lines: &[&'a str]) -> BTreeSet<&'a str> {
    let mut slots: BTreeSet<_> = lines
        .iter()
        .filter_map(|line| {
            let (value, rhs) = instruction(line);
            let ty = rhs.strip_prefix("alloca ")?.split([',', ' ']).next()?;
            integer_ir(ty)
                .then_some(value?)
                .filter(|value| unquoted_local(value))
        })
        .collect();
    let mut escaped = BTreeSet::new();
    for line in lines {
        let (value, rhs) = instruction(line);
        for (_, token) in local_tokens(line) {
            if slots.contains(token)
                && value != Some(token)
                && !access(rhs).is_some_and(|(ty, address, _)| integer_ir(ty) && address == token)
            {
                escaped.insert(token);
            }
        }
    }
    slots.retain(|slot| !escaped.contains(slot));
    slots
}

fn has_duplicate_eligible_call_in_block(
    lines: &[&str],
    eligible: &std::collections::HashSet<&str>,
) -> bool {
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for &line in lines {
        let text = line.trim_start();
        let label = if text.starts_with('"') {
            traps::quoted_end(text.as_bytes(), 0).is_some_and(|end| text[end..].starts_with(':'))
        } else {
            text.split_once(':').is_some_and(|(name, _)| {
                !name.is_empty()
                    && name.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$' | b'-')
                    })
            })
        };
        if label {
            seen.clear();
            continue;
        }
        if !text.contains(" = call ") {
            continue;
        }
        let (_, rhs) = instruction(line);
        if !rhs.starts_with("call ") {
            continue;
        }
        if let Some(call) = traps::callable(rhs, false)
            && eligible.contains(call.name)
            && call.close + 1 == rhs.len()
            && !seen.insert(call.name)
        {
            return true;
        }
    }
    false
}

fn reuse_in_function_opt(
    lines: &[&str],
    eligible: &std::collections::HashSet<&str>,
) -> Option<String> {
    if lines
        .iter()
        .try_fold(BUDGET, |remaining, line| remaining.checked_sub(line.len()))
        .is_none()
        || !has_duplicate_eligible_call_in_block(lines, eligible)
    {
        return None;
    }
    let private = private_integer_slots(lines);
    let mut stored = BTreeMap::new();
    let mut values = BTreeMap::new();
    let mut calls = BTreeMap::<String, String>::new();
    let mut aliases = BTreeMap::new();
    let mut removed = BTreeSet::new();
    for (position, line) in lines.iter().enumerate() {
        let text = line.trim_start();
        let label = if text.starts_with('"') {
            traps::quoted_end(text.as_bytes(), 0).is_some_and(|end| text[end..].starts_with(':'))
        } else {
            text.split_once(':').is_some_and(|(name, _)| {
                !name.is_empty()
                    && name.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$' | b'-')
                    })
            })
        };
        if label {
            calls.clear();
            stored.clear();
        }
        let (value, rhs) = instruction(line);
        // A source scalar is spilled even at -O0. Only slots whose address never escapes may
        // supply a known value across calls; borrowed, atomic and volatile slots never do.
        if let Some((ty, address, storing)) = access(rhs)
            && integer_ir(ty)
            && private.contains(address)
        {
            if storing {
                let contents = rhs
                    .strip_prefix("store ")
                    .and_then(|text| text.split_once(' '))
                    .and_then(|(_, text)| text.split_once(", ptr "))
                    .map(|(value, _)| value);
                match contents {
                    Some(value) if !matches!(value, "undef" | "poison") => {
                        stored.insert(address, replace_locals(value, &values));
                    }
                    _ => {
                        stored.remove(address);
                    }
                }
            } else if let Some(value) = value
                && let Some(contents) = stored.get(address)
            {
                values.insert(value.to_owned(), contents.clone());
            }
        }
        let Some(value) = value else {
            continue;
        };
        if !rhs.starts_with("call ")
            || !unquoted_local(value)
            || value.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
        {
            continue;
        }
        let Some(call) = traps::callable(rhs, false) else {
            continue;
        };
        if !eligible.contains(call.name) || call.close + 1 != rhs.len() {
            continue;
        };
        let key = replace_locals(rhs, &values);
        match calls.get(&key) {
            Some(previous) => {
                values.insert(value.to_owned(), previous.clone());
                aliases.insert(value.to_owned(), previous.clone());
                removed.insert(position);
            }
            None => {
                calls.insert(key, value.to_owned());
            }
        }
    }
    if aliases.is_empty() {
        return None;
    }
    // A loop phi can precede the call that supplies its back edge. Rewrite the whole function
    // only after collecting aliases; replacing later lines alone leaves an undefined SSA value.
    Some(
        lines
            .iter()
            .enumerate()
            .filter(|(position, _)| !removed.contains(position))
            .map(|(_, line)| replace_locals(line, &aliases))
            .collect(),
    )
}

#[cfg(test)]
fn reuse_in_function(lines: &[&str], eligible: &BTreeSet<&str>) -> String {
    let set: std::collections::HashSet<&str> = eligible.iter().copied().collect();
    reuse_in_function_opt(lines, &set).unwrap_or_else(|| lines.concat())
}

/// Reuse only an already executed integer-scalar call in its own basic block. Source purity
/// and the independently emitted memory(none) proof are both necessary, never interchangeable.
pub(super) fn reuse_pure_calls(
    module: &CheckedModule,
    function_names: &[String],
    ir: String,
) -> String {
    let pure: std::collections::HashSet<String> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| {
            function.origin.pure
                && function.capture_count == 0
                && !function.is_once
                && function.origin.cpu == 0
                && matches!(function.signature.result, Type::Integer(..))
                && function
                    .signature
                    .parameters
                    .iter()
                    .all(|ty| matches!(ty, Type::Integer(..)))
        })
        .filter_map(|(id, _)| {
            let name = function_names.get(id).map(String::as_str).unwrap_or("");
            (!name.is_empty()).then(|| format!("@tz.fn.{name}"))
        })
        .collect();
    if pure.is_empty() {
        return ir;
    }
    let eligible: std::collections::HashSet<&str> = ir
        .lines()
        .filter(|line| line.starts_with("define internal ") && line.contains(" memory(none)"))
        .filter_map(|line| traps::callable(line, true))
        .map(|call| call.name)
        .filter(|name| pure.contains(*name))
        .collect();
    if eligible.is_empty() {
        return ir;
    }
    // Collect top-level spans `(start..end, is_function)` so untouched functions are copied directly
    // by byte slice and large function lists run across worker threads (PB10).
    let mut spans: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
    let mut cursor = 0usize;
    let bytes = ir.as_bytes();
    while cursor < bytes.len() {
        if ir[cursor..].starts_with("define ") {
            let start = cursor;
            let mut line_start = cursor;
            let mut end = bytes.len();
            while line_start < bytes.len() {
                let nl = bytes[line_start..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(bytes.len(), |pos| line_start + pos + 1);
                let trimmed = ir[line_start..nl].trim_end();
                line_start = nl;
                if trimmed == "}" {
                    end = line_start;
                    break;
                }
            }
            spans.push((start..end, true));
            cursor = end;
        } else {
            let start = cursor;
            while cursor < bytes.len() && !ir[cursor..].starts_with("define ") {
                cursor = bytes[cursor..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(bytes.len(), |pos| cursor + pos + 1);
            }
            spans.push((start..cursor, false));
        }
    }
    let fn_indices: Vec<usize> = spans
        .iter()
        .enumerate()
        .filter_map(|(i, (_, is_fn))| (*is_fn).then_some(i))
        .collect();
    let workers = if fn_indices.len() < 64 {
        1
    } else {
        crate::parallel::active().workers(fn_indices.len(), 16)
    };
    let mut rewrites: Vec<Option<String>> = (0..spans.len()).map(|_| None).collect();
    let mut any_rewritten = false;
    crate::parallel::ordered_for_each(
        fn_indices.len(),
        workers,
        16,
        None,
        |idx| {
            let range = &spans[fn_indices[idx]].0;
            let lines: Vec<&str> = ir[range.clone()].split_inclusive('\n').collect();
            reuse_in_function_opt(&lines, &eligible)
        },
        |idx, item| {
            if let Some(rewritten) = item.get() {
                any_rewritten = true;
                rewrites[fn_indices[idx]] = Some(rewritten);
            }
            std::ops::ControlFlow::Continue(())
        },
    );
    if !any_rewritten {
        return ir;
    }
    let mut output = String::with_capacity(ir.len());
    for (index, (range, _)) in spans.into_iter().enumerate() {
        match rewrites[index].take() {
            Some(rewritten) => output.push_str(&rewritten),
            None => output.push_str(&ir[range]),
        }
    }
    output
}

pub(super) fn reuse_pure_calls_sections(
    module: &CheckedModule,
    function_names: &[String],
    sections: &mut [String],
) {
    let pure: std::collections::HashSet<String> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| {
            function.origin.pure
                && function.capture_count == 0
                && !function.is_once
                && function.origin.cpu == 0
                && matches!(function.signature.result, Type::Integer(..))
                && function
                    .signature
                    .parameters
                    .iter()
                    .all(|ty| matches!(ty, Type::Integer(..)))
        })
        .filter_map(|(id, _)| {
            let name = function_names.get(id).map(String::as_str).unwrap_or("");
            (!name.is_empty()).then(|| format!("@tz.fn.{name}"))
        })
        .collect();
    if pure.is_empty() {
        return;
    }
    let eligible_owned: Vec<String> = sections
        .iter()
        .flat_map(|sec| sec.lines())
        .filter(|line| line.starts_with("define internal ") && line.contains(" memory(none)"))
        .filter_map(|line| traps::callable(line, true))
        .map(|call| call.name)
        .filter(|name| pure.contains(*name))
        .map(str::to_owned)
        .collect();
    if eligible_owned.is_empty() {
        return;
    }
    let eligible: std::collections::HashSet<&str> =
        eligible_owned.iter().map(String::as_str).collect();
    let workers = if sections.len() < 64 {
        1
    } else {
        crate::parallel::active().workers(sections.len(), 16)
    };
    let mut updated: Vec<Option<String>> = (0..sections.len()).map(|_| None).collect();
    crate::parallel::ordered_for_each(
        sections.len(),
        workers,
        16,
        None,
        |idx| {
            let sec = &sections[idx];
            if !sec.contains("define ") {
                return None;
            }
            if !sec.starts_with("define ") || sec.matches("\ndefine ").count() > 0 {
                // Multi-function postamble section: run `reuse_pure_calls` on this small chunk.
                let mut out = String::new();
                let mut cur = 0usize;
                let bytes = sec.as_bytes();
                let mut changed = false;
                while cur < bytes.len() {
                    if sec[cur..].starts_with("define ") {
                        let start = cur;
                        let mut ls = cur;
                        let mut end = bytes.len();
                        while ls < bytes.len() {
                            let nl = bytes[ls..]
                                .iter()
                                .position(|&b| b == b'\n')
                                .map_or(bytes.len(), |p| ls + p + 1);
                            let trimmed = sec[ls..nl].trim_end();
                            ls = nl;
                            if trimmed == "}" {
                                end = ls;
                                break;
                            }
                        }
                        let lines: Vec<&str> = sec[start..end].split_inclusive('\n').collect();
                        if let Some(rewritten) = reuse_in_function_opt(&lines, &eligible) {
                            changed = true;
                            out.push_str(&rewritten);
                        } else {
                            out.push_str(&sec[start..end]);
                        }
                        cur = end;
                    } else {
                        let start = cur;
                        while cur < bytes.len() && !sec[cur..].starts_with("define ") {
                            cur = bytes[cur..]
                                .iter()
                                .position(|&b| b == b'\n')
                                .map_or(bytes.len(), |p| cur + p + 1);
                        }
                        out.push_str(&sec[start..cur]);
                    }
                }
                return changed.then_some(out);
            }
            let lines: Vec<&str> = sec.split_inclusive('\n').collect();
            reuse_in_function_opt(&lines, &eligible)
        },
        |idx, item| {
            if let Some(rewritten) = item.get() {
                updated[idx] = Some(rewritten);
            }
            std::ops::ControlFlow::Continue(())
        },
    );
    for (sec, repl) in sections.iter_mut().zip(updated) {
        if let Some(rewritten) = repl {
            *sec = rewritten;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_reuse_preserves_first_calls_blocks_and_forward_phis() {
        let source = "entry:\n  br label %loop\nloop:\n  %p = phi i64 [ 0, %entry ], [ %v1, %loop ]\n  %v0 = call i64 @f(i64 %p)\n  %v1 = call i64 @f(i64 %p), !dbg !12\n  %v10 = add i64 %v1, 1\n  br label %other\nother: ; a label may carry a comment\n  %v2 = call i64 @f(i64 %p)\n  ret i64 %v2\n";
        let lines: Vec<_> = source.split_inclusive('\n').collect();
        let actual = reuse_in_function(&lines, &BTreeSet::from(["@f"]));
        assert_eq!(actual.matches("call i64 @f").count(), 2);
        assert!(actual.contains("%v0 = call i64 @f(i64 %p)\n"));
        assert!(actual.contains("[ %v0, %loop ]"));
        assert!(actual.contains("%v10 = add i64 %v0, 1"));
        assert!(actual.contains("%v2 = call i64 @f(i64 %p)"));
    }

    #[test]
    fn scalar_reuse_tracks_only_non_escaping_integer_spills() {
        for (middle, count) in [
            ("call void @unrelated()", 1),
            ("store i64 2, ptr %slot", 2),
            ("call void @mutate(ptr %slot)", 2),
            ("%\"esc=ape\" = call i64 @mutate(ptr %slot)", 2),
            (
                "%alias = getelementptr i64, ptr %slot, i64 0\nstore i64 2, ptr %alias",
                2,
            ),
            ("store volatile i64 2, ptr %slot", 2),
            ("store atomic i64 2, ptr %slot seq_cst, align 8", 2),
            ("store ptr %slot, ptr %outside", 2),
        ] {
            let source = format!(
                "entry:\n  %slot = alloca i64, align 8\n  store i64 1, ptr %slot\n  %a = load i64, ptr %slot\n  %first = call i64 @f(i64 %a)\n  {middle}\n  %b = load i64, ptr %slot\n  %second = call i64 @f(i64 %b)\n  ret i64 %second\n"
            );
            let lines: Vec<_> = source.split_inclusive('\n').collect();
            let actual = reuse_in_function(&lines, &BTreeSet::from(["@f"]));
            assert_eq!(actual.matches("call i64 @f").count(), count, "{actual}");
        }
    }

    #[test]
    fn scalar_reuse_rewrites_only_complete_unquoted_ssa_tokens() {
        let aliases = BTreeMap::from([("%v1".into(), "%v0".into())]);
        let source = "%v10 = add i64 %v1, %v11 ; %v1 stays in a comment\n";
        assert_eq!(
            replace_locals(source, &aliases),
            "%v10 = add i64 %v0, %v11 ; %v1 stays in a comment\n"
        );
        let source = "call void @debug(ptr c\"%v1\\22%v1\", i64 %v1)";
        assert_eq!(
            replace_locals(source, &aliases),
            "call void @debug(ptr c\"%v1\\22%v1\", i64 %v0)"
        );
    }

    #[test]
    fn scalar_reuse_leaves_quoted_and_numbered_local_definitions_unchanged() {
        let source = "entry:\n  %0 = call i64 @f(i64 1)\n  %1 = call i64 @f(i64 1)\n  %\"left\" = call i64 @f(i64 1)\n  %\"right\" = call i64 @f(i64 1)\n  ret i64 %1\n";
        let lines: Vec<_> = source.split_inclusive('\n').collect();
        assert_eq!(reuse_in_function(&lines, &BTreeSet::from(["@f"])), source);
        let source = "entry:\n  %\"slot\" = alloca i64, align 8\n  store i64 1, ptr %\"slot\"\n  %a = load i64, ptr %\"slot\"\n  %first = call i64 @f(i64 %a)\n  call void @mutate(ptr %\"slot\")\n  %b = load i64, ptr %\"slot\"\n  %second = call i64 @f(i64 %b)\n  ret i64 %second\n";
        let lines: Vec<_> = source.split_inclusive('\n').collect();
        assert_eq!(reuse_in_function(&lines, &BTreeSet::from(["@f"])), source);
    }

    #[test]
    fn scalar_reuse_normalizes_arguments_but_keeps_different_calls_and_bundles() {
        let source = "entry:\n  %a = call i64 @f(i64 1)\n  %b = call i64 @f(i64 1)\n  %c = call i64 @f(i64 %a)\n  %d = call i64 @f(i64 %b)\n  %e = call i64 @f(i64 2)\n  %f = call i64 @f(i64 2) [ \"deopt\"(i64 0) ]\n  %g = call i64 @other(i64 2)\n  ret i64 %d\n";
        let lines: Vec<_> = source.split_inclusive('\n').collect();
        let actual = reuse_in_function(&lines, &BTreeSet::from(["@f"]));
        assert_eq!(actual.matches("call i64 @f").count(), 4);
        assert!(actual.contains("ret i64 %c"));
        assert!(actual.contains("%f = call i64 @f(i64 2) [ \"deopt\"(i64 0) ]"));
        assert!(actual.contains("%g = call i64 @other(i64 2)"));
        assert_eq!(reuse_in_function(&lines, &BTreeSet::new()), source);
        let large = format!("; {}\n{source}", "x".repeat(BUDGET));
        let lines: Vec<_> = large.split_inclusive('\n').collect();
        assert_eq!(reuse_in_function(&lines, &BTreeSet::from(["@f"])), large);
    }

    fn annotate(source: &str, allocas: &[&str], instructions: &[&str]) -> Vec<String> {
        let module = crate::analyze(source).unwrap();
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "f")
            .unwrap();
        let mut lines = instructions.iter().map(|line| (*line).to_owned()).collect();
        apply(
            &module,
            function,
            &allocas
                .iter()
                .map(|line| (*line).to_owned())
                .collect::<Vec<_>>(),
            &mut lines,
            true,
            &mut Globals::default(),
            &mut BTreeSet::new(),
        );
        lines
    }

    #[test]
    fn allocator_reload_nonnull_requires_a_private_single_store_slot() {
        let source = "def f :: unit -> unit = \\unused -> ()";
        let initial = [
            "%allocation = call ptr @tz.alloc(i64 8)",
            "store ptr %allocation, ptr %slot",
            "%loaded = load ptr, ptr %slot",
        ];
        let lines = annotate(source, &["%slot = alloca ptr, align 16"], &initial);
        assert!(lines[0].contains("call nonnull ptr"));
        assert!(lines[2].contains("!nonnull"));
        for instructions in [
            vec![
                initial[0],
                initial[1],
                "store ptr null, ptr %slot",
                initial[2],
            ],
            vec![
                initial[0],
                initial[1],
                "call void @unknown(ptr %slot)",
                initial[2],
            ],
            vec![
                initial[0],
                initial[1],
                "%alias = getelementptr inbounds ptr, ptr %slot, i64 0",
                initial[2],
            ],
        ] {
            assert!(
                !annotate(source, &["%slot = alloca ptr, align 16"], &instructions)
                    .iter()
                    .any(|line| line.contains("!nonnull"))
            );
        }
    }

    #[test]
    fn arbitrary_loaded_pointers_and_changed_reference_spills_have_no_provenance() {
        let source = "def f :: ref i64 -> i64 = \\value -> deref value";
        for instructions in [
            vec![
                "store ptr %p0, ptr %slot",
                "store ptr null, ptr %slot",
                "%loaded = load ptr, ptr %slot",
                "%number = load i64, ptr %loaded",
            ],
            vec![
                "%address = ptrtoint ptr %p0 to i64",
                "%pointer = inttoptr i64 %address to ptr",
                "%number = load i64, ptr %pointer",
            ],
            vec![
                "%pointer = load ptr, ptr %p0",
                "%number = load i64, ptr %pointer",
            ],
        ] {
            let lines = annotate(source, &["%slot = alloca ptr, align 16"], &instructions);
            assert!(
                !lines
                    .iter()
                    .any(|line| line.contains("!tbaa") || line.contains("!nonnull"))
            );
        }
    }

    #[test]
    fn field_buffers_need_a_slot_that_nothing_but_loads_and_contained_steps_use() {
        // PR16: field 0's descriptor is read from its slot, and an element of its buffer written.
        let source = "record S { a: [i64], b: [i64] }\n\
                      def f :: ref mut S -> ref mut [i64..] -> unit = \\s out -> ()";
        let module = crate::analyze(source).unwrap();
        let record = module.records.iter().position(|r| r.name == "Main.S");
        let ty = Type::Record(record.unwrap(), Box::default());
        assert_eq!(llvm_type(&ty, &module), "%tz.record.Main.S");
        let base = [
            "%a = getelementptr inbounds %tz.record.Main.S, ptr %p0, i32 0, i32 0",
            "%da = load %tz.array, ptr %a",
            "%ba = extractvalue %tz.array %da, 0",
            "%ea = getelementptr inbounds i64, ptr %ba, i64 1",
            "store i64 7, ptr %ea",
            "%bo = extractvalue %tz.array %p1, 0",
            "store i64 1, ptr %bo",
        ];
        let element = |allocas: &[&str], extra: &[&str]| {
            let instructions: Vec<_> = extra.iter().chain(&base).copied().collect();
            let lines = annotate(source, allocas, &instructions);
            let line = |start: &str| lines.iter().find(|line| line.starts_with(start)).unwrap();
            // The record's own storage keeps its scope in every case.
            assert!(line("%da = ").contains("!alias.scope"), "{lines:?}");
            line("store i64 7,").contains("!alias.scope")
        };
        assert!(element(&[], &[]));
        // A store to the other field's slot, and a reload of the record from a private slot.
        assert!(element(
            &[],
            &[
                "%b = getelementptr inbounds %tz.record.Main.S, ptr %p0, i32 0, i32 1",
                "store %tz.array zeroinitializer, ptr %b",
            ]
        ));
        let spilled = [
            "store ptr %p0, ptr %slot",
            "%r = load ptr, ptr %slot",
            "%a2 = getelementptr inbounds %tz.record.Main.S, ptr %r, i32 0, i32 0",
            "%d2 = load %tz.array, ptr %a2",
        ];
        assert!(element(&["%slot = alloca ptr, align 16"], &spilled));
        for extra in [
            // The slot of field 0 is written, or written with another type.
            &["store %tz.array zeroinitializer, ptr %a"][..],
            &["store i64 0, ptr %a"],
            // A step that may leave the record, or one through another type.
            &["%x = getelementptr inbounds i8, ptr %p0, i64 16"],
            &["%x = getelementptr inbounds %tz.array, ptr %p0, i32 0, i32 0"],
            // The record or the slot escapes.
            &["call void @g(ptr %p0)"],
            &["%q = phi ptr [ %a, %entry ]"],
            &["store ptr %a, ptr %outside"],
            // A store elsewhere in the record.
            &[
                "%i = getelementptr inbounds %tz.array, ptr %a, i32 0, i32 1",
                "store i64 0, ptr %i",
            ],
        ] {
            assert!(!element(&[], extra), "{extra:?}");
        }
        // The record escapes through a slot that is not private.
        let exposed = ["store ptr %p0, ptr %slot", "call void @g(ptr %slot)"];
        assert!(!element(&["%slot = alloca ptr, align 16"], &exposed));
    }

    #[test]
    fn analysis_budget_exhaustion_omits_optional_facts() {
        let source = "def f :: ref i64 -> i64 = \\value -> deref value";
        let instructions = vec!["%number = load i64, ptr %p0"; BUDGET / 16 + 1];
        let lines = annotate(source, &[], &instructions);
        assert!(!lines.iter().any(|line| line.contains("!tbaa")));
    }

    #[test]
    fn skipped_and_linear_bodies_keep_exact_ir_and_facts() {
        let module = crate::analyze("def f :: i64 -> i64 = \\value -> value").unwrap();
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "f")
            .unwrap();
        for (single_entry, body, result, memory) in [
            (
                true,
                vec!["  %sum = add i64 %p0, 1, !dbg !0", "  ret i64 %sum"],
                "noundef ",
                " memory(none)",
            ),
            (
                true,
                vec![
                    "  br i1 true, label %yes, label %no",
                    "yes:",
                    "  ret i64 %p0",
                    "no:",
                    "  ret i64 0",
                ],
                "noundef ",
                "",
            ),
            (
                false,
                vec!["  %sum = add i64 %p0, 1", "  ret i64 %sum"],
                "",
                "",
            ),
        ] {
            let original: Vec<_> = body.into_iter().map(str::to_owned).collect();
            let mut lines = original.clone();
            let mut globals = Globals::default();
            let mut intrinsics = BTreeSet::new();
            let facts = apply(
                &module,
                function,
                &[],
                &mut lines,
                single_entry,
                &mut globals,
                &mut intrinsics,
            );
            assert_eq!(lines, original);
            assert_eq!(facts.parameters, [" noundef"]);
            assert_eq!(facts.result, result);
            assert_eq!(facts.memory, memory);
            assert!(globals.definitions.is_empty());
            assert!(intrinsics.is_empty());
        }
    }
}
