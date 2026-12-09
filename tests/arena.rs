use tsuzuri::{analyze, analyze_with_edition, llvm, syntax::Edition};

fn rejects(source: &str, code: &str) -> String {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error.into_data().message
}

fn rejects_2028(source: &str, code: &str) -> String {
    let error = analyze_with_edition(source, Edition::E2028).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error.into_data().message
}

fn emits(source: &str) -> [String; 2] {
    let module = analyze(source).unwrap_or_else(|error| {
        panic!("{source}\n{}: {}", error.code, error.message);
    });
    [false, true].map(|wasm| {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "{source}: IR is deterministic"
        );
        ir
    })
}

fn emits_2028(source: &str) -> [String; 2] {
    let module = analyze_with_edition(source, Edition::E2028).unwrap_or_else(|error| {
        panic!("{source}\n{}: {}", error.code, error.message);
    });
    [false, true].map(|wasm| {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "{source}: IR is deterministic"
        );
        ir
    })
}

const NODE: &str = "record Node { value: i64, edges: Vec<Arena.Handle<Node>> }\n\
def link :: Arena.Handle<Node> -> Node -> Node\n\
fn link target node =\n    match node with\n    | Node { value = value, edges = edges } -> Node { value: value, edges: Vec.push target edges }\n";

#[test]
fn arena_id_primitive_is_private() {
    for source in [
        "Arena.__next_id()",
        "def f :: i64\nfn f = Arena.__next_id()\nf()",
        "let next = Arena.__next_id\nnext()",
    ] {
        let message = rejects(source, "E1022");
        assert!(
            message.contains("private to the standard Arena module"),
            "{message}"
        );
    }
}

#[test]
fn phantom_parameters_are_std_opaque_only() {
    let message = rejects("record Tag<'a> { id: i64 }\n0", "E1024");
    assert!(message.contains("is not used by any field"), "{message}");
    rejects(
        "record Tag<'a> { id: i64 }\nrecord Handle<'b> { tag: Tag<'b> }\n0",
        "E1024",
    );
    emits(&format!(
        "{NODE}let mut graph: Arena<Node> = Arena.empty()\nlet handle = Arena.insert (Node {{ value: 1, edges: Vec.empty() }}) (ref mut graph)\nArena.length (ref graph) + (Arena.at handle (ref graph)).value"
    ));
    rejects("record Bad { value: i64, edges: Vec<Bad> }\n0", "E1010");
}

#[test]
fn arena_types_are_opaque_noncopy_owned_values() {
    for source in [
        "let arena: Arena<i64> = Arena { id: 0, values: Vec.empty(), owners: Vec.empty(), slots: Vec.empty(), free: -1 }\n0",
        "let arena: Arena<i64> = Arena.empty()\narena.values.length",
        "let arena: Arena<i64> = Arena.empty()\nlet other = { arena with free = 0 }\n0",
        "let arena: Arena<i64> = Arena.empty()\nmatch arena with\n| Arena { id = id, values = values, owners = owners, slots = slots, free = free } -> free",
        "let handle: Arena.Handle<i64> = Arena.Handle { arena: 0, index: 0, generation: 0 }\n0",
        "let mut arena: Arena<i64> = Arena.empty()\nlet handle = Arena.insert 5 (ref mut arena)\nhandle.index",
        "let mut arena: Arena<i64> = Arena.empty()\nmatch Arena.insert 5 (ref mut arena) with\n| Arena.Handle { arena = id, index = index, generation = generation } -> index",
    ] {
        let message = rejects(source, "E1022");
        assert!(message.contains("is opaque"), "{source}\n{message}");
    }
    rejects(
        "let arena: Arena<i64> = Arena.empty()\nlet other = arena\nArena.length (ref arena) + Arena.length (ref other)",
        "E1012",
    );
    rejects(
        "export def bad :: Arena<i64>\nfn bad = Arena.empty()",
        "E1008",
    );
    rejects("const bad: Arena<i64> = Arena.empty()\n0", "E1026");
    let error = tsuzuri::analyze_modules(&[("Arena", "")]).unwrap_err();
    assert_eq!(error.code, "E1011", "{}", error.message);
    let source = "let mut first: Arena<i64> = Arena.empty()\nlet mut second: Arena<string> = Arena.with_capacity 2\nlet _handle = Arena.insert 1 (ref mut first)\nlet other = Arena.insert \"x\" (ref mut second)\nArena.length (ref first) + Arena.length (ref second) + (if Arena.contains other (ref second) then 1 else 0)";
    emits(source);
}

#[test]
fn handles_are_typed_copy_and_send() {
    emits(
        "let mut arena: Arena<string> = Arena.empty()\nlet handle = Arena.insert \"x\" (ref mut arena)\nlet copy = handle\nlet checked = (Parallel.init 1 (\\_index -> copy))[0] == handle\nassert (checked && Arena.contains copy (ref arena) && Arena.contains handle (ref arena))\nArena.length (ref arena)",
    );
    emits(
        "let mut arena: Arena<ref string> = Arena.empty()\nlet text = \"borrowed\"\nlet handle = Arena.insert (ref text) (ref mut arena)\n(Parallel.init 1 (\\_index -> handle))[0] == handle",
    );
    rejects(
        "let numbers: Arena<i64> = Arena.empty()\nlet mut words: Arena<string> = Arena.empty()\nlet handle = Arena.insert \"x\" (ref mut words)\nArena.get handle (ref numbers)",
        "E1003",
    );
}

#[test]
fn arena_borrows_follow_ownership_rules() {
    let message = rejects(
        "let mut filled: Arena<string> = Arena.empty()\nlet handle = Arena.insert \"x\" (ref mut filled)\nlet text = Arena.at handle (ref filled)\nlet _more = Arena.insert \"y\" (ref mut filled)\ntext.length",
        "E1014",
    );
    assert!(
        message.starts_with("access conflicts with a live borrow"),
        "{message}"
    );
    let message = rejects(
        "let arena: Arena<string> = Arena.empty()\nlet view = ref arena\ntzroutine { let _length = Arena.length view }\n0",
        "E1013",
    );
    assert!(
        message.starts_with("values that move to another tzroutine or thread must be owned"),
        "{message}"
    );
    let message = rejects(
        "let arena: Arena<i64> = Arena.empty()\nlet _moved = Arena.insert_owned 5 arena\nArena.length (ref arena)",
        "E1012",
    );
    assert!(
        message.starts_with("use of moved or partially moved value 'arena'"),
        "{message}"
    );
}

#[test]
fn arena_ir_has_one_atomic_counter() {
    let source = "let first: Arena<i64> = Arena.empty()\nlet second: Arena<string> = Arena.with_capacity 4\nArena.length (ref first) + Arena.length (ref second)";
    for ir in emits(source) {
        assert_eq!(
            ir.matches("@tz.arena.next_id = internal global i64 0")
                .count(),
            1
        );
        assert_eq!(
            ir.matches("define internal i64 @tz.builtin.Arena.__next_id()")
                .count(),
            1
        );
        assert!(ir.contains("atomicrmw add ptr @tz.arena.next_id, i64 1 monotonic"));
        assert_eq!(ir.matches("atomicrmw").count(), 1);
        assert!(ir.matches("declare void @llvm.trap").count() <= 1);
    }
    for ir in emits("let map = Map.singleton 1 2\nMap.length (ref map)") {
        assert!(!ir.contains("tz.arena"));
        assert!(!ir.contains("atomicrmw"));
    }
}

#[test]
fn arena_api_programs_emit_for_both_targets() {
    for source in [
        "let mut arena: Arena<string> = Arena.with_capacity 2\nlet a = Arena.insert \"a\" (ref mut arena)\nlet b = Arena.insert \"bc\" (ref mut arena)\nlet first = Arena.get a (ref arena)\nlet total = (match first with | Maybe.Some text -> text.length | Maybe.None -> 0) + (Arena.at b (ref arena)).length\nlet value = Arena.remove a (ref mut arena)\nlet c = Arena.insert \"def\" (ref mut arena)\ntotal + Arena.length (ref arena) + (if Arena.contains a (ref arena) then 100 else 0) + (if c == a then 1000 else 0) + (match value with | Maybe.Some text -> text.length | Maybe.None -> 0)",
        "let mut arena: Arena<i64> = Arena.empty()\nlet handle = Arena.insert 1 (ref mut arena)\nArena.update handle (\\value -> value + 41) (ref mut arena)\nlet mut total = 0\nfor (key, value) in Arena.iter (ref arena) do\n    if key == handle then total = total + deref value\ntotal",
        &format!(
            "{NODE}def cycle :: i64\nfn cycle =\n    let mut graph: Arena<Node> = Arena.empty()\n    let a = Arena.insert (Node {{ value: 1, edges: Vec.empty() }}) (ref mut graph)\n    let b = Arena.insert (Node {{ value: 20, edges: Vec.push a (Vec.empty()) }}) (ref mut graph)\n    Arena.update a (link b) (ref mut graph)\n    let first = Arena.at a (ref graph)\n    let second = Arena.at first.edges[0] (ref graph)\n    let back = Arena.at second.edges[0] (ref graph)\n    let mut total = 0\n    for (handle, node) in Arena.iter (ref graph) do\n        total = total + node.value\n        if handle == a then total = total + 100\n    first.value + second.value + back.value + total\ncycle()"
        ),
        "let arena: Arena<i64> = Arena.empty()\nmatch Arena.insert_owned 1 arena with\n| (filled, handle) ->\n    match Arena.remove_owned handle filled with\n    | (removed, _value) ->\n        let updated = Arena.update_owned handle (\\value -> value + 1) removed\n        Arena.length (ref updated)",
        "let keys: Map<Arena.Handle<i64>, i64> = Map.empty()\nlet mut arena: Arena<i64> = Arena.empty()\nlet handle = Arena.insert 7 (ref mut arena)\nlet map = Map.insert handle 3 keys\nlet table = HashMap.insert handle 4 (HashMap.empty())\nMaybe.get (Map.get handle (ref map)) + Maybe.get (HashMap.get handle (ref table)) + Arena.length (ref arena)",
    ] {
        emits(source);
    }
}

#[test]
fn arena_reserve_put_and_place_indexing_work_and_enforce_borrows() {
    let cyclic_and_place = "\
record Cyclic { value: i64, next: Arena.Handle<Cyclic>, label: string }
@inline(never)
def read_value :: ref Arena<Cyclic> -> Arena.Handle<Cyclic> -> i64
fn read_value graph h = graph[h].value

export def build :: i64
fn build =
    let mut graph: Arena<Cyclic> = Arena.empty()
    let a = Arena.reserve (ref mut graph)
    let b = Arena.reserve (ref mut graph)
    Arena.put a (Cyclic { value: 10, next: b, label: \"alpha\" }) (ref mut graph)
    Arena.put b (Cyclic { value: 20, next: a, label: \"beta\" }) (ref mut graph)
    graph[a].value = graph[b].value + 5
    graph[b].value += 3
    let (na, nb) = ref mut graph[a, b]
    na.value += 100
    nb.value += 200
    let (ra, rb) = ref graph[a, b]
    let pair_len = ra.label.length + rb.label.length
    (graph[a].value, graph[b].value) = (graph[b].value, graph[a].value)
    read_value graph a + graph[graph[a].next].value + pair_len
";
    for ir in emits_2028(cyclic_and_place) {
        let start = ir
            .find("define internal fastcc i64 @tz.fn.Main.read_value(")
            .expect(&ir);
        let end = ir[start..].find("\n}\n").expect(&ir) + start;
        let read_body = &ir[start..end];
        assert!(
            !read_body.contains("@tz.alloc(") && !read_body.contains("@tz.string.clone"),
            "g[h].value on non-Copy record must not clone or allocate:\n{read_body}"
        );
    }

    // Multi-handle 3- and 4-tuple shared and exclusive borrows.
    emits_2028(
        "let mut g: Arena<i64> = Arena.empty()\n\
         let h0 = Arena.insert 1 (ref mut g)\n\
         let h1 = Arena.insert 2 (ref mut g)\n\
         let h2 = Arena.insert 3 (ref mut g)\n\
         let h3 = Arena.insert 4 (ref mut g)\n\
         let (a, b, c) = ref mut g[h2, h0, h1]\n\
         deref a += 10\n\
         deref b += 20\n\
         deref c += 30\n\
         let (x0, x1, x2, x3) = ref mut g[h3, h1, h2, h0]\n\
         deref x0 += 100\n\
         deref x1 += 200\n\
         deref x2 += 300\n\
         deref x3 += 400\n\
         let (s0, s1, s2, s3) = ref g[h0, h1, h2, h3]\n\
         deref s0 + deref s1 + deref s2 + deref s3",
    );

    // Exclusive field borrow through place index (`ref mut g[h].edges`).
    emits_2028(
        "record Bag { items: Vec<i64> }\n\
         let mut g: Arena<Bag> = Arena.empty()\n\
         let h = Arena.insert (Bag { items: Vec.empty() }) (ref mut g)\n\
         Vec.push 42 (ref mut g[h].items)\n\
         g[h].items.length + g[h].items[0]",
    );

    // Moving non-Copy element out of `g[h]` is rejected (`E1012`).
    rejects_2028(
        "let mut g: Arena<string> = Arena.empty()\n\
         let h = Arena.insert \"hi\" (ref mut g)\n\
         let moved = g[h]\n\
         moved.length",
        "E1012",
    );

    // Multi-handle indexing without `ref` / `ref mut` is rejected with `E1042` (D-66d).
    rejects_2028(
        "let mut g: Arena<i64> = Arena.empty()\n\
         let h1 = Arena.insert 1 (ref mut g)\n\
         let h2 = Arena.insert 2 (ref mut g)\n\
         let _pair = g[h1, h2]\n0",
        "E1042",
    );

    // Mismatched handle element type on `g[h]` is `E1003`; non-handle key `g[0]` is `E1005`.
    rejects_2028(
        "let g: Arena<i64> = Arena.empty()\n\
         let mut words: Arena<string> = Arena.empty()\n\
         let hw = Arena.insert \"a\" (ref mut words)\n\
         g[hw]",
        "E1003",
    );
    rejects_2028(
        "let g: Arena<i64> = Arena.empty()\n\
         g[0]",
        "E1005",
    );

    // Live shared borrow conflicts with `g[h].field = ...` and `ref mut g[h1, h2]` (`E1014`).
    rejects_2028(
        "record Cell { v: i64 }\n\
         let mut g: Arena<Cell> = Arena.empty()\n\
         let h1 = Arena.insert (Cell { v: 1 }) (ref mut g)\n\
         let h2 = Arena.insert (Cell { v: 2 }) (ref mut g)\n\
         let held = ref g[h2]\n\
         g[h1].v = 9\n\
         held.v",
        "E1014",
    );
    rejects_2028(
        "let mut g: Arena<i64> = Arena.empty()\n\
         let h1 = Arena.insert 1 (ref mut g)\n\
         let h2 = Arena.insert 2 (ref mut g)\n\
         let (a, b) = ref mut g[h1, h2]\n\
         let _len = Arena.length (ref g)\n\
         deref a + deref b",
        "E1014",
    );

    // Static duplicate place in tuple assignment `(g[h], g[h]) = (1, 2)` is rejected (`E1014`).
    rejects_2028(
        "let mut g: Arena<i64> = Arena.empty()\n\
         let h = Arena.insert 1 (ref mut g)\n\
         (g[h], g[h]) = (10, 20)\n\
         g[h]",
        "E1014",
    );

    // A31 store-loan tracking through `g[h] = ref local_str`.
    rejects_2028(
        "let static_text = \"initial\"\n\
         let mut g: Arena<ref string> = Arena.empty()\n\
         let h = Arena.insert (ref static_text) (ref mut g)\n\
         let mut local_text = \"borrowed\"\n\
         g[h] = ref local_text\n\
         local_text = \"mutated\"\n\
         g[h].length",
        "E1014",
    );

    // Edition 2026 rejects `g[h] = val` without `deref` (`E1012`).
    rejects(
        "let mut g: Arena<i64> = Arena.empty()\n\
         let h = Arena.insert 1 (ref mut g)\n\
         g[h] = 2\n\
         g[h]",
        "E1012",
    );
}

#[test]
fn a55_optional_chaining_and_arena_cyclic_diagnostics() {
    // Touching the arena inside an `Arena.cyclic` node initializer conflicts with the block's
    // exclusive borrow of the arena (`E1014`).
    rejects_2028(
        "record Node { peer: Arena.Handle<Node>, seen: i64 }\n\
         let mut g: Arena<Node> = Arena.empty()\n\
         let h = Arena.cyclic g {\n\
             let a = Node { peer: a, seen: Arena.length (ref g) }\n\
             a\n\
         }\n\
         g[h].seen",
        "E1014",
    );
    rejects_2028(
        "record Node { peer: Arena.Handle<Node> }\n\
         let mut g: Arena<Node> = Arena.empty()\n\
         Arena.cyclic g {\n\
             let a = { let _extra = Arena.insert (Node { peer: a }) (ref mut g); Node { peer: a } }\n\
         }\n\
         0",
        "E1014",
    );

    // `Arena.cyclic` requires a mutable arena place (`E1014`).
    rejects_2028(
        "record Node { peer: Arena.Handle<Node> }\n\
         let g: Arena<Node> = Arena.empty()\n\
         Arena.cyclic g {\n\
             let a = Node { peer: a }\n\
         }\n\
         0",
        "E1014",
    );

    // `?.field` requires `Maybe<_>` on the receiver (`E1003`).
    rejects_2028(
        "record Node { v: i64 }\n\
         let n = Node { v: 1 }\n\
         match n?.v with | Maybe.Some x -> x | Maybe.None -> 0",
        "E1003",
    );

    // `?[key]` on a non-indexable type reports `E1005`.
    rejects_2028(
        "let x: i64 = 42\n\
         match x?[0] with | Maybe.Some v -> v | Maybe.None -> 0",
        "E1005",
    );

    // Borrowing a non-Copy field or element via `?.` / `?[` keeps the receiver borrowed (`E1014`).
    rejects_2028(
        "record Labeled { text: string }\n\
         let mut opt = Maybe.Some (Labeled { text: \"alpha\" })\n\
         let held = opt?.text\n\
         opt = Maybe.None\n\
         match held with | Maybe.Some s -> s.length | Maybe.None -> 0",
        "E1014",
    );
    rejects_2028(
        "let mut words = [\"hello\", \"world\"]\n\
         let held = words?[0]\n\
         words[0] = \"changed\"\n\
         match held with | Maybe.Some s -> s.length | Maybe.None -> 0",
        "E1014",
    );

    // Borrowing a non-Copy field out of a temporary `Arc.upgrade` cannot escape (`E1013`).
    rejects_2028(
        "record Bag { label: string }\n\
         def leak :: ref Arc.Weak<Bag> -> i64 = \\w ->\n    \
             let dangling = (Arc.upgrade w)?.label\n    \
             match dangling with | Maybe.Some s -> s.length | Maybe.None -> 0\n\
         let strong = Arc.new (Bag { label: \"hi\" })\n\
         let weak = Arc.downgrade (ref strong)\n\
         leak (ref weak)",
        "E1013",
    );

    // Generic `Copy<'a>` bounds produce value `Maybe<'a>` in `?[...]`, `?.field`, and flattened
    // `Maybe<'a>` projection, while unconstrained `'a` preserves borrowed `Maybe<ref 'a>`, and
    // `Arena.cyclic` accepts indexed mutable arena places such as `worlds[w]`.
    let generic_and_nested = "\
record Boxed<'a> { item: 'a, opt: Maybe<'a> }
record Cell { value: i64, next: Arena.Handle<Cell> }
def first_copy :: Copy<'a> => ref ['a] -> Maybe<'a> = \\xs -> xs?[0]
def first_ref :: ref ['a] -> Maybe<ref 'a> = \\xs -> xs?[0]
def proj_copy :: Copy<'a> => ref Maybe<Boxed<'a>> -> Maybe<'a> = \\m -> m?.item
def proj_ref :: ref Maybe<Boxed<'a>> -> Maybe<ref 'a> = \\m -> m?.item
def flat_copy :: Copy<'a> => ref Maybe<Boxed<'a>> -> Maybe<'a> = \\m -> m?.opt
def flat_ref :: ref Maybe<Boxed<'a>> -> Maybe<ref 'a> = \\m -> m?.opt

let mut worlds: Arena<Arena<Cell>> = Arena.empty()
let w = Arena.insert (Arena.empty()) worlds
let c = Arena.cyclic worlds[w] {
    let a = Cell { value: 7, next: b }
    let b = Cell { value: 8, next: a }
    a
}
let nums = [5i64]
let words = [\"ab\"]
let b1 = Maybe.Some (Boxed { item: 10i64, opt: Maybe.Some 20i64 })
let b2 = Maybe.Some (Boxed { item: \"ok\", opt: Maybe.Some \"yes\" })
let s1 = Maybe.default_value 0 (first_copy nums) + Maybe.default_value 0 (proj_copy b1) + Maybe.default_value 0 (flat_copy b1)
let f1 = match first_ref words with | Maybe.Some r -> r.length | Maybe.None -> 0
let f2 = match proj_ref b2 with | Maybe.Some r -> r.length | Maybe.None -> 0
let f3 = match flat_ref b2 with | Maybe.Some r -> r.length | Maybe.None -> 0
worlds[w][c].value + worlds[w][worlds[w][c].next].value + s1 + f1 + f2 + f3
";
    for ir in emits_2028(generic_and_nested) {
        assert!(!ir.is_empty());
    }

    let ref_keys_and_semicolon = "\
record Key { id: i64 }
instance Eq<ref Key> {
    fn eq a b = (deref (deref a)).id == (deref (deref b)).id
    fn ne a b = (deref (deref a)).id != (deref (deref b)).id
}
instance Ord<ref Key> {
    fn lt a b = (deref (deref a)).id < (deref (deref b)).id
    fn le a b = (deref (deref a)).id <= (deref (deref b)).id
    fn gt a b = (deref (deref a)).id > (deref (deref b)).id
    fn ge a b = (deref (deref a)).id >= (deref (deref b)).id
}
instance Hash<ref Key> { fn hash k = Hash.hash (ref (deref (deref k)).id) }
record Node { value: i64, next: Arena.Handle<Node> }
def lookup_map :: ref Map<ref Key, i64> -> ref Key -> Maybe<ref i64> = \\m k -> m?[k]
def lookup_map_opt :: ref Map<ref Key, i64> -> Maybe<ref Key> -> Maybe<ref i64> = \\m mk -> m?[mk]
def lookup_hm :: ref HashMap<ref Key, i64> -> ref Key -> Maybe<ref i64> = \\m k -> m?[k]

let s = Key { id: 10 }
let m = Map.insert (ref s) 42i64 (Map.empty())
let hm = HashMap.insert (ref s) 7i64 (HashMap.empty())
let mut g: Arena<Node> = Arena.empty()
let u: unit = Arena.cyclic g { let a = Node { value: 1, next: b }; let b = Node { value: 2, next: a }; 42i64; }
let () = u
let a1 = match lookup_map m (ref s) with | Maybe.Some r -> deref r | Maybe.None -> 0
let a2 = match lookup_map_opt m (Maybe.Some (ref s)) with | Maybe.Some r -> deref r | Maybe.None -> 0
let a3 = match lookup_hm hm (ref s) with | Maybe.Some r -> deref r | Maybe.None -> 0
a1 + a2 + a3 + Arena.length g
";
    for ir in emits_2028(ref_keys_and_semicolon) {
        assert!(!ir.is_empty());
    }
}

/// Two copies of one arena, made by copying a function value that captured it, keep its id.
const SNAPSHOTS: &str = "def without :: own Arena<i64> -> Arena.Handle<i64> -> Arena<i64>
fn without arena handle =
    match Arena.remove_owned handle arena with
    | (next, _value) -> next

def snapshots :: i64
fn snapshots =
    let mut base: Arena<i64> = Arena.empty()
    let mut handles: Vec<Arena.Handle<i64>> = Vec.empty()
    let mut index = 0
    while index < 5 do
        let handle = Arena.insert ((index + 1) * 10) (ref mut base)
        handles = Vec.push_owned handle handles
        index = index + 1
    let frozen = base
    let snapshot = \\() -> frozen
    let first = without (without (snapshot ()) handles[1]) handles[0]
    match Arena.insert_owned 99 (without (snapshot ()) handles[0]) with
    | (second, key) ->
        let mut flags = 0
        if Arena.contains key (ref first) then flags = flags + 1000
        match Arena.get key (ref first) with
        | Maybe.Some _value -> flags = flags + 200
        | Maybe.None -> flags = flags + 100
        match Arena.remove_owned key first with
        | (kept, removed) ->
            match removed with
            | Maybe.Some _value -> flags = flags + 20
            | Maybe.None -> flags = flags + 10
            if !(Arena.contains handles[0] (ref second)) && deref (Arena.at key (ref second)) == 99 then flags = flags + 1
            let mut refilled = kept
            let mut value = 7
            while value < 10 do
                let _handle = Arena.insert value (ref mut refilled)
                value = value + 1
            let mut digits = 0
            for (_handle, item) in Arena.iter (ref refilled) do digits = digits * 100 + deref item
            digits * 10000 + flags

snapshots()
";

#[test]
fn handles_never_match_free_slots_of_another_copy() {
    use std::{
        fs,
        path::PathBuf,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    emits(SNAPSHOTS);
    let scratch_parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/scratch");
    fs::create_dir_all(&scratch_parent).unwrap();
    let root = scratch_parent.join(format!(
        "tsuzuri-arena-snapshots-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("Main.tz"), SNAPSHOTS).unwrap();
    for optimization in ["-O0", "-O3"] {
        let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .arg("run")
            .arg(&root)
            .arg(optimization)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        // The second copy's handle names slot 0, which is free in the first copy: not found
        // there (100), not removed (10), and the first copy stays consistent: it keeps 40, 50, 30
        // and refills with 7, 8, 9. Matching the free slot gave 40300708091221.
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim(),
            "4050300708090111"
        );
    }
    fs::remove_dir_all(&root).unwrap();
}
