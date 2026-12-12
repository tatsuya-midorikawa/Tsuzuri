"""LLDB formatters for programs that `tsuzuri build -g` compiles.

Load them with `command script import <path>/tsuzuri_lldb.py`. They show strings, arrays,
slices, `Vec`, lists, unions (including `Maybe` and `Result`), `Map`, `Set`, characters, `unit`,
and function values as Tsuzuri values. They read the DWARF shapes that the compiler emits (the
"Debug information" section of `docs/architecture.md`): types carry their Tsuzuri names, and a
union stores `$tag` and `$payload`, or `$niche` and `$payload` when it has no tag, names that no
Tsuzuri identifier can take. Only LLDB's own `lldb` module is used. A value that cannot be read,
such as an uninitialized local, gets a summary in angle brackets, and an element at an address
past the address space gets no child, instead of an exception.
"""

import lldb
TEXT_LIMIT = 1024
LENGTH_LIMIT = 1 << 32
ADDRESS_LIMIT = 1 << 64
NEST_LIMIT = 3
LATIN1 = 1 << 62
INLINE = 1 << 61
CATEGORY = "tsuzuri"
ESCAPES = {0: "\\0", 9: "\\t", 10: "\\n", 13: "\\r", 0x5C: "\\\\"}


def __lldb_init_module(debugger, _dict):
    module = __name__
    recognized = [
        # Summaries also apply through references; children only to values of the type itself.
        # `-e` prints a collection's elements after its summary; `-v` hides the pointer that
        # holds a character or a recursive union's node.
        ("summary", "-v -F", "char_summary", "is_char"),
        ("summary", "-e -F", "sequence_summary", "is_sequence"),
        ("synthetic", "-p -r -l", "SequenceProvider", "is_sequence"),
        ("summary", "-e -F", "list_summary", "is_list"),
        ("synthetic", "-p -r -l", "ListProvider", "is_list"),
        ("summary", "-e -F", "collection_summary", "is_collection"),
        ("synthetic", "-p -r -l", "CollectionProvider", "is_collection"),
        ("summary", "-v -F", "union_summary", "is_union"),
        ("synthetic", "-p -r -l", "UnionProvider", "is_union"),
        ("summary", "-F", "function_summary", "is_function"),
        ("summary", "-F", "dyn_summary", "is_dyn"),
    ]
    commands = [
        f"type category define {CATEGORY}",
        f"type summary add -w {CATEGORY} -F {module}.string_summary string",
        f"type summary add -w {CATEGORY} -F {module}.utf8_summary utf8string",
        f'type summary add -w {CATEGORY} -v -s "()" unit',
    ]
    for kind, options, formatter, recognizer in recognized:
        commands.append(
            f"type {kind} add -w {CATEGORY} {options} {module}.{formatter} "
            f"--recognizer-function {module}.{recognizer}"
        )
    commands.append(f"type category enable {CATEGORY}")
    for command in commands:
        debugger.HandleCommand(command)


class Unreadable(Exception):
    """A value whose memory or fields do not hold a valid Tsuzuri value."""

    def __init__(self, summary="<unreadable>"):
        super().__init__(summary)
        self.summary = summary


def guarded(summary):
    """A summary function for LLDB that reports an unreadable value instead of raising."""

    def run(valobj, _dict, *_options):
        try:
            return summary(valobj)
        except Unreadable as error:
            return error.summary
        except Exception:
            return "<unreadable>"

    run.__name__ = summary.__name__
    return run


def strip(sbtype):
    """`sbtype` without the typedefs around it, keeping the names inside it."""
    while sbtype.IsTypedefType():
        sbtype = sbtype.GetTypedefedType()
    return sbtype


def field_names(sbtype):
    sbtype = sbtype.GetCanonicalType()
    return [sbtype.GetFieldAtIndex(index).GetName() for index in range(sbtype.GetNumberOfFields())]


def target(valobj):
    """The value itself, or the value that a reference to it points to."""
    value = valobj.GetNonSyntheticValue()
    while value.GetType().GetCanonicalType().IsPointerType():
        if value.GetValueAsUnsigned(0) == 0:
            raise Unreadable()
        value = value.Dereference().GetNonSyntheticValue()
    if not value.IsValid() or value.GetError().Fail():
        raise Unreadable()
    return value


def member(value, name):
    child = value.GetChildMemberWithName(name)
    if not child.IsValid() or child.GetError().Fail():
        raise Unreadable()
    return child


def length_of(value, name="length"):
    length = member(value, name).GetValueAsSigned()
    if not 0 <= length < LENGTH_LIMIT:
        raise Unreadable(f"<invalid length {length}>")
    return length


def string_length(value):
    """The number of units of a `string`, whether they are Latin-1 bytes, and whether they live
    inline inside the 16-byte descriptor (PM03 bit 62 = Latin-1, PM16 bit 61 = inline SSO,
    PM01 bit 63 = Maybe<string>::None niche)."""
    word = member(value, "length").GetValueAsSigned()
    if word < 0:
        raise Unreadable(f"<invalid length {word}>")
    latin1 = bool(word & LATIN1)
    if word & INLINE:
        length = (word >> 56) & 15
        limit = 15 if latin1 else 7
        if length == 0 or length > limit:
            raise Unreadable(f"<invalid inline length {length}>")
        return length, latin1, True
    length = word & (INLINE - 1)
    if length >= LENGTH_LIMIT:
        raise Unreadable(f"<invalid length {word}>")
    return length, latin1, False


def read(valobj, address, size):
    if size == 0:
        return b""
    error = lldb.SBError()
    data = valobj.GetProcess().ReadMemory(address, size, error)
    if error.Fail() or data is None or len(data) != size:
        raise Unreadable()
    return data


def escape(code, quote):
    """The text of code point `code` inside a Tsuzuri literal quoted with `quote`."""
    if code == quote:
        return "\\" + chr(quote)
    if code in ESCAPES:
        return ESCAPES[code]
    if 0xD800 <= code <= 0xDFFF or not chr(code).isprintable():
        return "\\u{%x}" % code
    return chr(code)


def text(codes, quote, truncated):
    return "".join(escape(code, ord(quote)) for code in codes) + ("..." if truncated else "")


def utf16(units):
    """The code points of UTF-16 `units`; a lone surrogate stays a surrogate, shown as an escape."""
    codes = []
    index = 0
    while index < len(units):
        unit = units[index]
        if (
            0xD800 <= unit < 0xDC00
            and index + 1 < len(units)
            and 0xDC00 <= units[index + 1] < 0xE000
        ):
            codes.append(0x10000 + ((unit - 0xD800) << 10) + units[index + 1] - 0xDC00)
            index += 2
        else:
            codes.append(unit)
            index += 1
    return codes


@guarded
def string_summary(valobj):
    value = target(valobj)
    length, latin1, inline = string_length(value)
    count = min(length, TEXT_LIMIT)
    if inline:
        byte_count = count if latin1 else 2 * count
        raw = value.GetData()
        error = lldb.SBError()
        data = raw.ReadRawData(error, 0, byte_count)
        if error.Fail() or data is None or len(data) != byte_count:
            address = value.GetLoadAddress()
            if address == lldb.LLDB_INVALID_ADDRESS:
                raise Unreadable()
            data = read(valobj, address, byte_count)
        if latin1:
            units = list(data)
        else:
            units = [data[index] | data[index + 1] << 8 for index in range(0, len(data), 2)]
    else:
        address = member(value, "data").GetValueAsUnsigned()
        if latin1:
            units = list(read(valobj, address, count))
        else:
            data = read(valobj, address, 2 * count)
            units = [data[index] | data[index + 1] << 8 for index in range(0, len(data), 2)]
    return '"' + text(utf16(units), '"', length > count) + '"'


@guarded
def utf8_summary(valobj):
    value = target(valobj)
    length = length_of(value)
    count = min(length, TEXT_LIMIT)
    data = read(valobj, member(value, "data").GetValueAsUnsigned(), count)
    codes = [ord(character) for character in data.decode("utf-8", errors="replace")]
    return 'u8"' + text(codes, '"', length > count) + '"'


def is_char(sbtype, _dict):
    return sbtype.IsTypedefType() and sbtype.GetName() in ("char", "utf8char")


@guarded
def char_summary(valobj):
    value = target(valobj)
    code = value.GetValueAsUnsigned()
    if code > 0x10FFFF:
        raise Unreadable(f"<invalid character {code}>")
    prefix = "u8" if value.GetType().GetName() == "utf8char" else ""
    return prefix + "'" + escape(code, ord("'")) + "'"


def is_sequence(sbtype, _dict):
    """An array `[T]`, a slice `ref [T]` or `ref mut [T..]`, or a `Vec<T>`."""
    name = sbtype.GetName() or ""
    if name.startswith("[|") or not name.startswith(("[", "ref [", "ref mut [", "Vec<")):
        return False
    return field_names(sbtype) in (["data", "length"], ["data", "length", "capacity"])


@guarded
def sequence_summary(valobj):
    value = target(valobj)
    summary = f"length={length_of(value)}"
    if value.GetChildMemberWithName("capacity").IsValid():
        summary += f" capacity={length_of(value, 'capacity')}"
    return summary


def child_at(valobj, name, address, sbtype):
    """The child `name` of type `sbtype` at `address`, or None when the address that a garbage
    pointer gives is outside the address space (LLDB raises OverflowError for it)."""
    if not 0 <= address < ADDRESS_LIMIT:
        return None
    try:
        return valobj.CreateValueFromAddress(name, address, sbtype)
    except Exception:
        return None


def child_index(name):
    if name.startswith("[") and name.endswith("]") and name[1:-1].isdecimal():
        return int(name[1:-1])
    return -1


class SequenceProvider:
    """The elements `[0]`, `[1]`, ... of an array, a slice, or a `Vec`."""

    def __init__(self, valobj, _dict):
        self.valobj = valobj
        self.update()

    def update(self):
        self.count = 0
        try:
            value = self.valobj.GetNonSyntheticValue()
            data = member(value, "data")
            self.element = strip(data.GetType()).GetPointeeType()
            self.stride = self.element.GetByteSize()
            self.address = data.GetValueAsUnsigned()
            if self.element.IsValid() and self.stride > 0:
                self.count = length_of(value)
        except Exception:
            self.count = 0
        return False

    def num_children(self, max_children=LENGTH_LIMIT):
        return min(self.count, max_children)

    def has_children(self):
        return self.count > 0

    def get_child_index(self, name):
        return child_index(name)

    def get_child_at_index(self, index):
        if not 0 <= index < self.count:
            return None
        return child_at(
            self.valobj, f"[{index}]", self.address + index * self.stride, self.element
        )


def is_list(sbtype, _dict):
    name = sbtype.GetName() or ""
    return name.startswith("[|") and field_names(sbtype) == ["head", "length"]


@guarded
def list_summary(valobj):
    return f"length={length_of(target(valobj))}"


class ListProvider:
    """The elements of a list, in order. Its chunks follow the `next` links, and a chunk holds the
    last `live` of its slots, `live` being the length from that chunk on, less its `rest`."""

    def __init__(self, valobj, _dict):
        self.valobj = valobj
        self.update()

    def update(self):
        self.count = 0
        self.chunks = []
        self.starts = []
        try:
            value = self.valobj.GetNonSyntheticValue()
            head = member(value, "head")
            chunk = strip(head.GetType()).GetPointeeType()
            fields = {
                chunk.GetFieldAtIndex(index).GetName(): chunk.GetFieldAtIndex(index)
                for index in range(chunk.GetNumberOfFields())
            }
            self.rest = fields["rest"].GetOffsetInBytes()
            self.capacity = fields["capacity"].GetOffsetInBytes()
            self.slots = fields["slots"].GetOffsetInBytes()
            self.element = fields["slots"].GetType().GetArrayElementType()
            self.stride = self.element.GetByteSize()
            self.head = head.GetValueAsUnsigned()
            self.count = length_of(value)
        except Exception:
            self.count = 0
        return False

    def word(self, address, size):
        error = lldb.SBError()
        value = self.valobj.GetProcess().ReadUnsignedFromMemory(address, size, error)
        if error.Fail():
            raise Unreadable()
        return value

    def chunk(self, number):
        """The chunk `number` as `(address, position of its first element, its elements, its
        first slot)`, found along the links from the last chunk visited."""
        while len(self.chunks) <= number:
            if self.chunks:
                address, position, live, _ = self.chunks[-1]
                position += live
                address = self.word(address, self.valobj.GetProcess().GetAddressByteSize())
            else:
                address, position = self.head, 0
            if address == 0 or position >= self.count:
                raise Unreadable()
            rest = self.word(address + self.rest, 8)
            capacity = self.word(address + self.capacity, 8)
            live = self.count - position - rest
            if not 0 < live <= capacity:
                raise Unreadable()
            self.chunks.append((address, position, live, capacity - live))
            self.starts.append(position)
        return self.chunks[number]

    def num_children(self, max_children=LENGTH_LIMIT):
        return min(self.count, max_children)

    def has_children(self):
        return self.count > 0

    def get_child_index(self, name):
        return child_index(name)

    def get_child_at_index(self, index):
        if not 0 <= index < self.count:
            return None
        try:
            while not self.chunks or index >= self.starts[-1] + self.chunks[-1][2]:
                self.chunk(len(self.chunks))
            # The last chunk that starts at or before `index`.
            low, high = 0, len(self.starts) - 1
            while low < high:
                middle = (low + high + 1) // 2
                if self.starts[middle] <= index:
                    low = middle
                else:
                    high = middle - 1
            address, position, _, first = self.chunks[low]
            slot = first + index - position
        except Exception:
            return None
        return child_at(
            self.valobj, f"[{index}]", address + self.slots + slot * self.stride, self.element
        )


def is_collection(sbtype, _dict):
    """The std `Map<K, V>` or `Set<K>`, a record of its sorted chunks and entry count."""
    name = sbtype.GetName() or ""
    return name.startswith(("Map<", "Set<")) and field_names(sbtype) == ["head", "rest", "length"]


@guarded
def collection_summary(valobj):
    return f"size={length_of(target(valobj))}"


class CollectionProvider:
    """Entries of `head`, then each chunk of `rest`; read chunk headers only on demand."""

    def __init__(self, valobj, _dict):
        self.valobj = valobj
        self.update()

    def update(self):
        self.count = 0
        self.chunks = 0
        self.read = 0
        self.firsts = []
        self.ends = []
        try:
            value = self.valobj.GetNonSyntheticValue()
            head = member(value, "head")
            data = member(head, "data")
            self.element = strip(data.GetType()).GetPointeeType()
            self.stride = self.element.GetByteSize()
            rest = member(value, "rest")
            rest_data = member(rest, "data")
            self.chunk_type = strip(rest_data.GetType()).GetPointeeType()
            self.chunk_stride = self.chunk_type.GetByteSize()
            self.chunk_address = rest_data.GetValueAsUnsigned()
            self.chunks = length_of(rest)
            self.firsts.append(data.GetValueAsUnsigned())
            self.ends.append(length_of(head))
            if self.element.IsValid() and self.stride > 0 and self.chunk_stride > 0:
                self.count = length_of(value)
        except Exception:
            self.count = 0
        return False

    def address(self, index):
        """The address of element `index`, or None when the chunks do not reach it."""
        while self.ends[-1] <= index:
            if self.read >= self.chunks:
                return None
            chunk = child_at(
                self.valobj,
                "chunk",
                self.chunk_address + self.read * self.chunk_stride,
                self.chunk_type,
            )
            if chunk is None:
                return None
            chunk = chunk.GetNonSyntheticValue()
            self.read += 1
            self.firsts.append(member(chunk, "data").GetValueAsUnsigned())
            self.ends.append(self.ends[-1] + length_of(chunk))
        low, high = 0, len(self.ends) - 1
        while low < high:
            middle = (low + high) // 2
            if self.ends[middle] <= index:
                low = middle + 1
            else:
                high = middle
        number = low
        before = self.ends[number - 1] if number else 0
        return self.firsts[number] + (index - before) * self.stride

    def num_children(self, max_children=LENGTH_LIMIT):
        return min(self.count, max_children)

    def has_children(self):
        return self.count > 0

    def get_child_index(self, name):
        return child_index(name)

    def get_child_at_index(self, index):
        if not 0 <= index < self.count:
            return None
        try:
            address = self.address(index)
        except Exception:
            return None
        if address is None:
            return None
        return child_at(self.valobj, f"[{index}]", address, self.element)


def union_node_type(sbtype):
    """The structure with `$tag`, `$niche`, or `$empty` that a value of `sbtype` holds, or that it
    points to as a recursive union's node; otherwise None."""
    node = sbtype.GetCanonicalType()
    if node.IsPointerType():
        node = node.GetPointeeType().GetCanonicalType()
        if not (node.GetName() or "").endswith(".node"):
            return None
    if node.GetTypeClass() != lldb.eTypeClassStruct:
        return None
    names = field_names(node)
    return node if "$tag" in names or "$niche" in names or "$empty" in names else None


def is_union(sbtype, _dict):
    return union_node_type(sbtype) is not None


def empty_case(node):
    """The case that a null node stands for: the `$empty` enumerator of a tagless node, or the
    first case without a payload in `$tag`."""
    payloads = set()
    tag = None
    for index in range(node.GetNumberOfFields()):
        field = node.GetFieldAtIndex(index)
        if field.GetName() == "$empty":
            members = strip(field.GetType()).GetEnumMembers()
            if members.GetSize() > 0:
                return members.GetTypeEnumMemberAtIndex(0).GetName()
        elif field.GetName() == "$tag":
            tag = strip(field.GetType())
        elif field.GetName() == "$payload":
            payloads = set(field_names(field.GetType()))
    if tag is not None:
        for case in tag.GetEnumMembers():
            if case.GetName() not in payloads:
                return case.GetName()
    raise Unreadable()


def active_case(valobj):
    """The case name and payload (None if nullary) of a union value or of the union that a
    reference points to."""
    value = valobj.GetNonSyntheticValue()
    while value.GetType().GetCanonicalType().IsPointerType():
        if value.GetValueAsUnsigned(0) == 0:
            node = union_node_type(value.GetType())
            if node is None:
                raise Unreadable()
            return empty_case(node), None
        value = value.Dereference().GetNonSyntheticValue()
    if not value.IsValid() or value.GetError().Fail():
        raise Unreadable()
    niche = value.GetChildMemberWithName("$niche")
    if niche.IsValid():
        return niche_case(value, niche)
    if value.GetChildMemberWithName("$empty").IsValid():
        payload = member(value, "$payload")
        if payload.GetNumChildren() != 1:
            raise Unreadable()
        case = payload.GetChildAtIndex(0)
        return case.GetName(), case
    tag = member(value, "$tag")
    code = tag.GetValueAsUnsigned()
    names = {case.GetValueAsUnsigned(): case.GetName() for case in strip(tag.GetType()).GetEnumMembers()}
    if code not in names:
        raise Unreadable(f"<invalid tag {code}>")
    payload = value.GetChildMemberWithName("$payload")
    if payload.IsValid():
        payload = payload.GetChildMemberWithName(names[code])
    return names[code], payload if payload.IsValid() else None


def niche_case(value, niche):
    """The case name and payload (None if nullary) of a union that stores no tag. Its `$niche`
    field overlays the payload and holds the value of the nullary case, which no payload has; any
    other value means the one case with a payload, the only member of `$payload`."""
    if niche.GetError().Fail():
        raise Unreadable()
    code = niche.GetValueAsSigned()
    for case in strip(niche.GetType()).GetEnumMembers():
        if case.GetValueAsSigned() == code:
            return case.GetName(), None
    payload = member(value, "$payload")
    if payload.GetNumChildren() != 1:
        raise Unreadable()
    case = payload.GetChildAtIndex(0)
    return case.GetName(), case


def parts(payload):
    """The values of a payload: the elements of a tuple, or the payload itself. An anonymous union
    `(i64 | string)` is named with a parenthesis like a tuple `(i64 * string)`, but it is one value
    that shows its own case (A24)."""
    ty = payload.GetType()
    if (strip(ty).GetName() or "").startswith("(") and not is_union(ty, None):
        return [payload.GetChildAtIndex(index) for index in range(payload.GetNumChildren())]
    return [payload]


def describe(value, depth):
    if is_union(value.GetType(), None):
        return union_text(value, depth + 1)
    summary = value.GetSummary()
    if summary:
        return summary
    return value.GetValue() or "{...}"


def union_text(valobj, depth):
    try:
        name, payload = active_case(valobj)
    except Unreadable as error:
        return error.summary
    if payload is None:
        return name
    if depth >= NEST_LIMIT:
        return name + "(...)"
    return name + "(" + ", ".join(describe(part, depth) for part in parts(payload)) + ")"


@guarded
def union_summary(valobj):
    return union_text(valobj, 0)


class UnionProvider:
    """The payload of the active case: a tuple's elements, or the payload as `0`."""

    def __init__(self, valobj, _dict):
        self.valobj = valobj
        self.update()

    def update(self):
        self.children = []
        try:
            _name, payload = active_case(self.valobj)
            if payload is not None:
                for index, part in enumerate(parts(payload)):
                    self.children.append(
                        self.valobj.CreateValueFromAddress(
                            str(index), part.GetLoadAddress(), part.GetType()
                        )
                    )
        except Exception:
            self.children = []
        return False

    def num_children(self, max_children=LENGTH_LIMIT):
        return min(len(self.children), max_children)

    def has_children(self):
        return bool(self.children)

    def get_child_index(self, name):
        return int(name) if name.isdecimal() and int(name) < len(self.children) else -1

    def get_child_at_index(self, index):
        return self.children[index] if 0 <= index < len(self.children) else None


def is_function(sbtype, _dict):
    """Only the generated function value types: a record may name its fields the same,
    but its `descriptor` never points to a structure whose `code` is a function pointer, and its
    type name has no `->`."""
    try:
        canonical = sbtype.GetCanonicalType()
        if field_names(canonical) != ["descriptor", "environment"]:
            return False
        name = strip(sbtype).GetName() or ""
        descriptor = canonical.GetFieldAtIndex(0).GetType().GetCanonicalType()
        if not descriptor.IsPointerType():
            return False
        entries = descriptor.GetPointeeType().GetCanonicalType()
        if entries.GetFieldAtIndex(0).GetName() != "code":
            return False
        code = entries.GetFieldAtIndex(0).GetType().GetCanonicalType()
        return (
            code.IsPointerType()
            and code.GetPointeeType().IsFunctionType()
            and "->" in name
        )
    except Exception:
        return False


@guarded
def function_summary(valobj):
    value = target(valobj)
    descriptor = member(value, "descriptor")
    code = 0
    if descriptor.GetValueAsUnsigned() != 0:
        code = member(descriptor.Dereference(), "code").GetValueAsUnsigned()
    return f"<fn {function_name(valobj.GetTarget(), code)}>"


def function_name(sbtarget, code):
    """The source name of the function that a function value calls. Its code is the adapter
    `tz.apply.<symbol>.<captures>`, which calls `tz.fn.<symbol>`."""
    symbol = sbtarget.ResolveLoadAddress(code).GetSymbol()
    name = symbol.GetName() if symbol.IsValid() else None
    if not name:
        return f"0x{code:x}"
    if name.startswith("tz.apply."):
        callee = "tz.fn." + name[len("tz.apply."):].rsplit(".", 1)[0]
        for context in sbtarget.FindSymbols(callee):
            function = context.GetSymbol().GetStartAddress().GetFunction()
            if function.IsValid() and function.GetName():
                return function.GetName()
        return callee
    function = symbol.GetStartAddress().GetFunction()
    return function.GetName() if function.IsValid() and function.GetName() else name


def is_dyn(sbtype, _dict):
    """Only generated `dyn` existential values `{ data, vtable }` whose `vtable` points to the
    vtable header `{ drop, clone, size, align }` (PM19)."""
    try:
        canonical = sbtype.GetCanonicalType()
        if field_names(canonical) != ["data", "vtable"]:
            return False
        name = strip(sbtype).GetName() or ""
        if not name.startswith("dyn "):
            return False
        vtable = canonical.GetFieldAtIndex(1).GetType().GetCanonicalType()
        if not vtable.IsPointerType():
            return False
        entries = vtable.GetPointeeType().GetCanonicalType()
        return field_names(entries) == ["drop", "clone", "size", "align"]
    except Exception:
        return False


def dyn_stored_type(sbtarget, vtable_addr):
    """Extracts the concrete stored type name from a vtable symbol `tz.vtable.<Classes>[<Type>]`."""
    symbol = sbtarget.ResolveLoadAddress(vtable_addr).GetSymbol()
    name = symbol.GetName() if symbol.IsValid() else None
    if name:
        trimmed = name.lstrip("_")
        if trimmed.startswith("tz.vtable.") and "[" in trimmed and trimmed.endswith("]"):
            return trimmed[trimmed.index("[") + 1 : -1]
    return f"0x{vtable_addr:x}"


@guarded
def dyn_summary(valobj):
    value = target(valobj)
    data = member(value, "data")
    vtable = member(value, "vtable")
    vtable_addr = vtable.GetValueAsUnsigned()
    if vtable_addr == 0:
        return "<moved dyn>"
    header = vtable.Dereference()
    drop_addr = member(header, "drop").GetValueAsUnsigned()
    size = member(header, "size").GetValueAsUnsigned()
    raw = data.GetValueAsUnsigned()
    label = dyn_stored_type(valobj.GetTarget(), vtable_addr)
    if drop_addr == 0:
        return f"<dyn {label} inline>" if size == 0 else f"<dyn {label} inline=0x{raw:x}>"
    return f"<dyn {label} heap=0x{raw:x}>"
