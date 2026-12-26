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
        "{NODE}let mut graph: Arena<Node> = Arena.empty()\nlet handle = Arena.insert (Node {{ value: 1, edges: Vec.empty() }}) (ref mut graph)\nArena.len (ref graph) + (Arena.at handle (ref graph)).value"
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
        "let arena: Arena<i64> = Arena.empty()\nlet other = arena\nArena.len (ref arena) + Arena.len (ref other)",
        "E1012",
    );
    rejects(
        "export def bad :: Arena<i64>\nfn bad = Arena.empty()",
        "E1008",
    );
    rejects("const bad: Arena<i64> = Arena.empty()\n0", "E1026");
    let error = tsuzuri::analyze_modules(&[("Arena", "")]).unwrap_err();
    assert_eq!(error.code, "E1011", "{}", error.message);
    let source = "let mut first: Arena<i64> = Arena.empty()\nlet mut second: Arena<string> = Arena.with_cap 2\nlet _handle = Arena.insert 1 (ref mut first)\nlet other = Arena.insert \"x\" (ref mut second)\nArena.len (ref first) + Arena.len (ref second) + (if Arena.contains other (ref second) then 1 else 0)";
    emits(source);
}

#[test]
fn handles_are_typed_copy_and_send() {
    emits(
        "let mut arena: Arena<string> = Arena.empty()\nlet handle = Arena.insert \"x\" (ref mut arena)\nlet copy = handle\nlet checked = (Parallel.init 1 (\\_index -> copy))[0] == handle\nassert (checked && Arena.contains copy (ref arena) && Arena.contains handle (ref arena))\nArena.len (ref arena)",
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
        "let arena: Arena<string> = Arena.empty()\nlet view = ref arena\ntzroutine { let _length = Arena.len view }\n0",
        "E1013",
    );
    assert!(
        message.starts_with("values that move to another tzroutine or thread must be owned"),
        "{message}"
    );
    let message = rejects(
        "let arena: Arena<i64> = Arena.empty()\nlet _moved = Arena.insert_owned 5 arena\nArena.len (ref arena)",
        "E1012",
    );
    assert!(
        message.starts_with("use of moved or partially moved value 'arena'"),
        "{message}"
    );
}

#[test]
fn arena_ir_has_one_atomic_counter() {
    let source = "let first: Arena<i64> = Arena.empty()\nlet second: Arena<string> = Arena.with_cap 4\nArena.len (ref first) + Arena.len (ref second)";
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
    for ir in emits("let map = Map.singleton 1 2\nMap.len (ref map)") {
        assert!(!ir.contains("tz.arena"));
        assert!(!ir.contains("atomicrmw"));
    }
}

#[test]
fn arena_api_programs_emit_for_both_targets() {
    for source in [
        "let mut arena: Arena<string> = Arena.with_cap 2\nlet a = Arena.insert \"a\" (ref mut arena)\nlet b = Arena.insert \"bc\" (ref mut arena)\nlet first = Arena.get a (ref arena)\nlet total = (match first with | Maybe.Some text -> text.length | Maybe.None -> 0) + (Arena.at b (ref arena)).length\nlet value = Arena.remove a (ref mut arena)\nlet c = Arena.insert \"def\" (ref mut arena)\ntotal + Arena.len (ref arena) + (if Arena.contains a (ref arena) then 100 else 0) + (if c == a then 1000 else 0) + (match value with | Maybe.Some text -> text.length | Maybe.None -> 0)",
        "let mut arena: Arena<i64> = Arena.empty()\nlet handle = Arena.insert 1 (ref mut arena)\nArena.update handle (\\value -> value + 41) (ref mut arena)\nlet mut total = 0\nfor (key, value) in Arena.iter (ref arena) do\n    if key == handle then total = total + deref value\ntotal",
        &format!(
            "{NODE}def cycle :: i64\nfn cycle =\n    let mut graph: Arena<Node> = Arena.empty()\n    let a = Arena.insert (Node {{ value: 1, edges: Vec.empty() }}) (ref mut graph)\n    let b = Arena.insert (Node {{ value: 20, edges: Vec.push a (Vec.empty()) }}) (ref mut graph)\n    Arena.update a (link b) (ref mut graph)\n    let first = Arena.at a (ref graph)\n    let second = Arena.at first.edges[0] (ref graph)\n    let back = Arena.at second.edges[0] (ref graph)\n    let mut total = 0\n    for (handle, node) in Arena.iter (ref graph) do\n        total = total + node.value\n        if handle == a then total = total + 100\n    first.value + second.value + back.value + total\ncycle()"
        ),
        "let arena: Arena<i64> = Arena.empty()\nmatch Arena.insert_owned 1 arena with\n| (filled, handle) ->\n    match Arena.remove_owned handle filled with\n    | (removed, _value) ->\n        let updated = Arena.update_owned handle (\\value -> value + 1) removed\n        Arena.len (ref updated)",
        "let keys: Map<Arena.Handle<i64>, i64> = Map.empty()\nlet mut arena: Arena<i64> = Arena.empty()\nlet handle = Arena.insert 7 (ref mut arena)\nlet map = Map.insert handle 3 keys\nlet table = HashMap.insert handle 4 (HashMap.empty())\nMaybe.get (Map.get handle (ref map)) + Maybe.get (HashMap.get handle (ref table)) + Arena.len (ref arena)",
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
         let _len = Arena.len (ref g)\n\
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
             let a = Node { peer: a, seen: Arena.len (ref g) }\n\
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
let s1 = Maybe.or 0 (first_copy nums) + Maybe.or 0 (proj_copy b1) + Maybe.or 0 (flat_copy b1)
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
a1 + a2 + a3 + Arena.len g
";
    for ir in emits_2028(ref_keys_and_semicolon) {
        assert!(!ir.is_empty());
    }
}

#[test]
fn a56_postfix_at_lookup_places_borrows_and_diagnostics() {
    const NODE: &str = "record Node { value: i64, label: string }\n\
         let mut g: Arena<Node> = Arena.empty()\n\
         let h = Arena.insert (Node { value: 1, label: \"a\" }) (ref mut g)\n\
         let h2 = Arena.insert (Node { value: 2, label: \"b\" }) (ref mut g)\n";

    // Reads, place assignments, compound assignments, explicit borrows and tuple handles compile
    // for native and WebAssembly, and `key@[container]` is `container[key]` for a simple container.
    let places = format!(
        "{NODE}\
         h@[g].value = h2@[g].value + 1\n\
         h@[g].value += 10\n\
         h2@[g] = Node {{ value: 5, label: \"c\" }}\n\
         (h@[g].value, h2@[g].value) = (h2@[g].value, h@[g].value)\n\
         let shared = ref h@[g]\n\
         let seen = shared.value + (ref h2@[g]).label.length\n\
         let (a, b) = ref mut (h, h2)@[g]\n\
         a.value = a.value + b.value\n\
         let one = ref mut h@[g]\n\
         one.value = one.value + seen\n\
         let xs = [10, 20, 30]\n\
         let rows = [[1, 2], [3, 4]]\n\
         let word = \"ab\"\n\
         h@[g].value + 1@[xs] + 0@[1@[rows]] + word.length@[xs]"
    );
    let bracket = places
        .replace("(h, h2)@[g]", "g[(h, h2)]")
        .replace("h2@[g]", "g[h2]")
        .replace("h@[g]", "g[h]")
        .replace("word.length@[xs]", "xs[word.length]")
        .replace("0@[1@[rows]]", "rows[1][0]")
        .replace("1@[xs]", "xs[1]");
    assert!(!bracket.contains("@["), "{bracket}");
    assert_eq!(emits_2028(&places), emits_2028(&bracket));

    // A duplicate place in one tuple assignment is rejected like `(g[h], g[h]) = ...` (`E1014`).
    rejects_2028(
        &format!(
            "{NODE}(h@[g], h@[g]) = (Node {{ value: 2, label: \"x\" }}, Node {{ value: 3, label: \"y\" }})\n0"
        ),
        "E1014",
    );
    // An immutable arena is not a place to write (`E1014`).
    rejects_2028(
        "record Node { value: i64 }\n\
         let g: Arena<Node> = Arena.empty()\n\
         let mut other: Arena<Node> = Arena.empty()\n\
         let h = Arena.insert (Node { value: 1 }) (ref mut other)\n\
         h@[g].value = 2\n\
         0",
        "E1014",
    );
    // A live exclusive element borrow excludes another access (`E1014`).
    rejects_2028(
        &format!("{NODE}let held = ref mut h@[g]\nlet seen = h@[g].value\nheld.value = seen\n0"),
        "E1014",
    );
    // `key?@[container]` keeps the container borrowed for a non-Copy element (`E1014`).
    rejects_2028(
        "let mut words = [\"hello\", \"world\"]\n\
         let held = 0?@[words]\n\
         0@[words] = \"changed\"\n\
         match held with | Maybe.Some s -> s.length | Maybe.None -> 0",
        "E1014",
    );
    // A borrow of an element of a local arena cannot leave its block (`E1013`).
    rejects_2028(
        "record Node { label: string }\n\
         def leak :: Arena.Handle<Node> -> ref string = \\h ->\n    \
             let mut g: Arena<Node> = Arena.empty()\n    \
             ref h@[g].label\n\
         0",
        "E1013",
    );
    // The key is evaluated first, so it may still change the container; `g[key]` borrows `g`
    // before its key and rejects the same key (`E1014`).
    let key_changes_container =
        format!("{NODE}(Arena.insert (Node {{ value: 7, label: \"n\" }}) (ref mut g))@[g].value");
    for ir in emits_2028(&key_changes_container) {
        assert!(!ir.is_empty());
    }
    rejects_2028(
        &format!("{NODE}g[Arena.insert (Node {{ value: 7, label: \"n\" }}) (ref mut g)].value"),
        "E1014",
    );

    // Non-indexable containers report the diagnostics of `container[key]` and `container?[key]`.
    rejects_2028("let x: i64 = 42\n0@[x]", "E1005");
    rejects_2028(
        "let x: i64 = 42\nmatch 0?@[x] with | Maybe.Some v -> v | Maybe.None -> 0",
        "E1005",
    );

    // `@[...]` takes exactly one container, and needs no space on either side of `@`.
    for source in [
        "let xs = [1, 2]\n0@[]",
        "let xs = [1, 2]\n0?@[]",
        "let xs = [1, 2]\nlet ys = [3]\n0@[xs, ys]",
        "let xs = [1, 2]\nlet y = 0 @[xs]\ny",
        "let xs = [1, 2]\nlet y = 0@ [xs]\ny",
        "let xs = [1, 2]\nlet y = 0? @[xs]\n0",
    ] {
        rejects_2028(source, "E0002");
    }
    let empty = rejects_2028("let xs = [1, 2]\n0@[]", "E0002");
    assert!(
        empty.contains("expected a container expression inside '@[...]'"),
        "{empty}"
    );

    // A built-in element that is written or borrowed stays a place, so its key cannot be moved
    // in front of a container that has effects of its own (`postfix_at_place_order`).
    let order = analyze_with_edition(
        "def next :: ref mut i64 -> i64 = \\n ->\n    deref n = deref n + 1\n    deref n\n\
         let mut n = 0\n\
         let mut rows = [[1, 2], [3, 4], [5, 6]]\n\
         (next (ref mut n))@[(next (ref mut n))@[rows]] = 9\n\
         n",
        Edition::E2028,
    )
    .expect_err("place order")
    .into_data();
    assert_eq!(order.code, "E1005", "{}", order.message);
    assert_eq!(order.kind, Some("postfix_at_place_order"));
    // The same holds where a non-Copy element is read in place; a Copy element is read by value,
    // with its key in a local in front of the container.
    const NEXT: &str = "def next :: ref mut i64 -> i64 = \\n ->\n    deref n = deref n + 1\n    deref n\n\
         let mut n = -1\n";
    let in_place = analyze_with_edition(
        &format!(
            "{NEXT}let rows = [[\"a\", \"bc\"], [\"d\", \"ef\"]]\n\
             (next (ref mut n))@[(next (ref mut n))@[rows]].length"
        ),
        Edition::E2028,
    )
    .expect_err("non-Copy element")
    .into_data();
    assert_eq!(in_place.kind, Some("postfix_at_place_order"));
    for ir in emits_2028(&format!(
        "{NEXT}let rows = [[1, 2], [3, 4]]\n(next (ref mut n))@[(next (ref mut n))@[rows]]"
    )) {
        assert!(!ir.is_empty());
    }
    // Pure keys and containers commute, so nested places stay writable.
    for ir in emits_2028(
        "let mut rows = [[1, 2], [3, 4]]\n\
         let i = 1\n\
         let j = 0\n\
         j@[i@[rows]] = 7\n\
         j@[i@[rows]] += 1\n\
         let r = ref mut j@[i@[rows]]\n\
         deref r = deref r + 1\n\
         rows[1][0]",
    ) {
        assert!(!ir.is_empty());
    }

    // A container behind a reference that the key can redirect is never read first: a written
    // or borrowed element is rejected (`postfix_at_place_order`), with '=' and '+=' alike.
    const REDIRECT: &str = "let mut xs = [1, 2, 3]\n\
         let mut ys = [4, 5, 6]\n\
         let mut r = ref mut xs\n";
    let place_order = |source: &str| {
        let error = analyze_with_edition(source, Edition::E2028)
            .expect_err(source)
            .into_data();
        assert_eq!(error.code, "E1005", "{source}\n{}", error.message);
        assert_eq!(error.kind, Some("postfix_at_place_order"), "{source}");
        assert_eq!(
            error.help.as_deref(),
            Some("bind the key to an immutable 'let' first, then write 'k@[...]'"),
            "{source}"
        );
    };
    place_order(&format!(
        "{REDIRECT}{{ r = ref mut ys; 0 }}@[deref r] = 50\nxs[0] + ys[0]"
    ));
    place_order(&format!(
        "{REDIRECT}{{ r = ref mut ys; 0 }}@[deref r] += 50\nxs[0] + ys[0]"
    ));
    place_order(&format!(
        "{REDIRECT}let e = ref mut {{ r = ref mut ys; 0 }}@[deref r]\nderef e = 9\nxs[0] + ys[0]"
    ));
    place_order(
        "record Holder { items: [i64] }\n\
         let mut h1 = Holder { items: [1, 2] }\n\
         let mut h2 = Holder { items: [3, 4] }\n\
         let mut rh = ref mut h1\n\
         { rh = ref mut h2; 0 }@[rh.items] = 77\n\
         h1.items[0] + h2.items[0]",
    );
    place_order(
        "record P { a: i64 }\n\
         let mut ps = [P { a: 1 }]\n\
         let mut qs = [P { a: 2 }]\n\
         let mut r = ref mut ps\n\
         { r = ref mut qs; 0 }@[deref r].a = 50\n\
         ps[0].a + qs[0].a",
    );
    // A key that is bound to an immutable `let` has one value whenever it is read, so the help
    // of the rejection is a fix; and built-in arithmetic in the container is no effect.
    for source in [
        "def next :: ref mut i64 -> i64 = \\n ->\n    deref n = deref n + 1\n    deref n\n\
         let mut rows = [[1, 2], [3, 4]]\n\
         let mut n = -1\n\
         let k = next (ref mut n)\n\
         k@[(next (ref mut n))@[rows]] = 9\n\
         rows[1][0]",
        "let mut rows = [[1, 2], [3, 4]]\n\
         let k = 0\n\
         let i = 1\n\
         k@[rows[i + 0]] = 7\n\
         let r = ref mut (k + 1)@[rows[i * 1]]\n\
         deref r = 8\n\
         rows[1][0]",
        "record Holder { items: [i64] }\n\
         def pick { r } :: ref mut { r } Holder -> ref mut { r } Holder = \\h -> h\n\
         let mut h = Holder { items: [1, 2] }\n\
         let k = 0\n\
         k@[(pick (ref mut h)).items] = 9\n\
         h.items[0]",
        // The key may change the container that is read after it: a built-in array, a `Map`
        // behind an `Index` instance, a borrowed `Arena` element, and `?@[`.
        "def grow :: ref mut [i64] -> i64 = \\xs ->\n    deref xs = [7, 8, 9]\n    2\n\
         let mut xs = [1, 2, 3]\n\
         (grow (ref mut xs))@[xs] + { xs = [9, 9, 9]; 0 }@[xs]",
        "def add :: ref mut HashMap<string, i64> -> string = \\m ->\n    \
             let _old = HashMap.insert_mut \"k\" 7 m\n    \"k\"\n\
         let mut m: HashMap<string, i64> = HashMap.empty()\n\
         (add (ref mut m))@[m]",
        "record Node { value: i64 }\n\
         let mut g: Arena<Node> = Arena.empty()\n\
         let r = ref (Arena.insert (Node { value: 5 }) (ref mut g))@[g]\n\
         r.value",
        "let xs = [10, 20, 30]\n\
         let mut i = 0\n\
         Maybe.or 0 (i?@[{ i = 2; ref xs }]) + i",
        // `key?@[container]` is an argument of a `ref` parameter like `container?[key]`.
        "def has :: ref Maybe<i64> -> bool = \\m -> Maybe.is_some m\n\
         let xs = [1, 2, 3]\n\
         if has 1?@[xs] && !(has (5?@[xs])) && has xs?[1] then 1 else 0",
        // A constant initializer reads a constant table in either form.
        "const TABLE: [i64; 3] = [10, 20, 30]\n\
         const A: i64 = 0@[TABLE]\n\
         const B: i64 = TABLE[1]\n\
         A + B",
    ] {
        for ir in emits_2028(source) {
            assert!(!ir.is_empty());
        }
    }
    // An element that stays a place keeps its container lent across the key when the container
    // is a variable: a key that changes it is a borrow conflict (`E1014`), not a reordering.
    rejects_2028(
        "let mut xs = [1, 2, 3]\n{ xs = [7, 8, 9]; 0 }@[xs] = 50\nxs[0]",
        "E1014",
    );
    // A position from the end is not a key of `@[...]` (`E0002`).
    rejects_2028("let xs = [1, 2, 3]\n(^1)@[xs]", "E0002");
    // The diagnostic of a container that has no lookup names the form that was written.
    let at_form = rejects_2028(
        "let x: i64 = 42\nmatch 0?@[x] with | Maybe.Some v -> v | Maybe.None -> 0",
        "E1005",
    );
    assert!(at_form.contains("optional indexing '?@[...]'"), "{at_form}");
    let bracket_form = rejects_2028(
        "let x: i64 = 42\nmatch x?[0] with | Maybe.Some v -> v | Maybe.None -> 0",
        "E1005",
    );
    assert!(
        bracket_form.contains("optional indexing '?[...]'"),
        "{bracket_form}"
    );

    // Attributes keep their parse: `@checked` on the next line is not a postfix `@[`.
    for ir in emits_2028(
        "def f :: i64 -> i64 = \\x ->\n    let y = x\n    @checked (y + 1)\n\
         @inline\n\
         def g :: i64 -> i64 = \\x -> x\n\
         f 41 + g 1",
    ) {
        assert!(!ir.is_empty());
    }

    // A tuple key in an argument position takes its own `@[...]`: `id (1, 0)@[grid]` is
    // `id ((1, 0)@[grid])`, like `id (x)@[grid]`.
    for ir in emits_2028(
        "record Grid { cells: [i64], width: i64 }\n\
         instance Index<Grid, (i64 * i64), i64> {\n    \
             fn index key self =\n        \
                 let (row, column) = deref key\n        \
                 self.cells[row * self.width + column]\n\
         }\n\
         def id :: i64 -> i64 = \\x -> x\n\
         let grid = Grid { cells: [1, 2, 3, 4], width: 2 }\n\
         let one = 1\n\
         id (1, 0)@[grid] + id (one)@[grid.cells] + (1, 1)@[grid]",
    ) {
        assert!(!ir.is_empty());
    }

    // So does `()`: `id ()@[boxed]` is `id (()@[boxed])`, not `(id ())@[boxed]`.
    for ir in emits_2028(
        "record Boxed { value: i64 }\n\
         instance Index<Boxed, unit, i64> {\n    \
             fn index key self =\n        \
                 let () = deref key\n        \
                 self.value\n\
         }\n\
         def id :: i64 -> i64 = \\x -> x\n\
         let boxed = Boxed { value: 7 }\n\
         id ()@[boxed] + ()@[boxed]",
    ) {
        assert!(!ir.is_empty());
    }

    // Generic and reference-key lookups follow `container?[key]`.
    let generic_and_ref_keys = "\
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
def first_copy :: Copy<'a> => ref ['a] -> Maybe<'a> = \\xs -> 0?@[xs]
def first_ref :: ref ['a] -> Maybe<ref 'a> = \\xs -> 0?@[xs]
def lookup_map :: ref Map<ref Key, i64> -> ref Key -> Maybe<ref i64> = \\m k -> k?@[m]
def lookup_map_opt :: ref Map<ref Key, i64> -> Maybe<ref Key> -> Maybe<ref i64> = \\m mk -> mk?@[m]
def lookup_hm :: ref HashMap<ref Key, i64> -> ref Key -> Maybe<ref i64> = \\m k -> k?@[m]
def lookup_opt_map :: Maybe<ref Map<string, i64>> -> ref string -> Maybe<ref i64> = \\m k -> k?@[m]

let s = Key { id: 10 }
let m = Map.insert (ref s) 42i64 (Map.empty())
let hm = HashMap.insert (ref s) 7i64 (HashMap.empty())
let names = Map.insert \"k\" 5i64 (Map.empty())
let a1 = match lookup_map m (ref s) with | Maybe.Some r -> deref r | Maybe.None -> 0
let a2 = match lookup_map_opt m (Maybe.Some (ref s)) with | Maybe.Some r -> deref r | Maybe.None -> 0
let a3 = match lookup_hm hm (ref s) with | Maybe.Some r -> deref r | Maybe.None -> 0
let key = \"k\"
let a4 = match lookup_opt_map (Maybe.Some (ref names)) (ref key) with | Maybe.Some r -> deref r | Maybe.None -> 0
let nums = [5i64]
let words = [\"ab\"]
let a5 = Maybe.or 0 (first_copy nums) + (match first_ref words with | Maybe.Some r -> r.length | Maybe.None -> 0)
a1 + a2 + a3 + a4 + a5 + \"k\"@[names]
";
    for ir in emits_2028(generic_and_ref_keys) {
        assert!(!ir.is_empty());
    }
}

#[test]
fn a57_optional_pipe_and_pipe_topic_ownership() {
    // A payload read through a reference stays lent (`$` is a `ref`), a `Maybe<ref T>` hands its
    // reference on, and an owned `Maybe<T>` moves into the stage.
    let lent_and_owned = "\
record Bag { label: string, count: i64 }
record Node { value: i64, next: Maybe<Arena.Handle<Node>> }
def owned_length :: Maybe<Bag> -> Maybe<i64> = \\m -> m |?> $.label.length
def lent_length :: ref Maybe<Bag> -> Maybe<i64> = \\m -> m |?> $.label.length
def lent_label :: ref Maybe<Bag> -> Maybe<ref string> = \\m -> m |?> $.label
def ref_label :: Maybe<ref Bag> -> Maybe<ref string> = \\m -> m |?> $.label
def rc_count :: ref Rc<Maybe<Bag>> -> Maybe<i64> = \\m -> m |?> $.count
record Shelf { top: Maybe<Bag>, tag: Maybe<i64> }
def top_label :: ref Maybe<Shelf> -> Maybe<i64> = \\m -> m |?> $.top |?> $.label.length
def top_bag :: ref Maybe<Shelf> -> Maybe<ref Bag> = \\m -> m |?> $.top
def shelf_tag :: ref Maybe<Shelf> -> Maybe<i64> = \\m -> m |?> $.tag
def count_of :: ref Bag -> i64 = \\bag -> bag.count
def lent_argument :: ref Maybe<Bag> -> Maybe<i64> = \\m -> m |?> count_of
def take :: own Bag -> i64 = \\bag -> bag.count
def owned_argument :: own Maybe<Bag> -> Maybe<i64> = \\m -> m |?> take
def walk :: ref Arena<Node> -> Arena.Handle<Node> -> Maybe<i64> = \\g h ->
    g?[h]?.next
    |?> g?[$]?.next
    |?> $@[g].value

let bag = Bag { label: \"abc\", count: 2 }
let some = Maybe.Some (Bag { label: \"hello\", count: 4 })
let shared = Rc.new (Maybe.Some (Bag { label: \"rc\", count: 6 }))
let mut g: Arena<Node> = Arena.empty()
let c = Arena.insert (Node { value: 30, next: Maybe.None }) (ref mut g)
let b = Arena.insert (Node { value: 20, next: Maybe.Some c }) (ref mut g)
let a = Arena.insert (Node { value: 10, next: Maybe.Some b }) (ref mut g)
let l1 = Maybe.or 0 (lent_length (ref some))
let l2 = match lent_label (ref some) with | Maybe.Some text -> text.length | Maybe.None -> 0
let l3 = match ref_label (Maybe.Some (ref bag)) with | Maybe.Some text -> text.length | Maybe.None -> 0
let l4 = Maybe.or 0 (rc_count (ref shared))
let l5 = Maybe.or 0 (lent_argument (ref some))
let l6 = Maybe.or 0 (walk (ref g) a)
let l7 = Maybe.or 0 (owned_length (Maybe.Some (Bag { label: \"moved\", count: 1 })))
let shelf = Maybe.Some (Shelf { top: Maybe.Some (Bag { label: \"top\", count: 9 }), tag: Maybe.Some 3 })
let l9 = Maybe.or 0 (top_label (ref shelf)) + Maybe.or 0 (shelf_tag (ref shelf))
let l10 = match top_bag (ref shelf) with | Maybe.Some bag -> bag.count | Maybe.None -> 0
let l8 = Maybe.or 0 (owned_argument some)
l1 + l2 + l3 + l4 + l5 + l6 + l7 + l8 + l9 + l10
";
    for ir in emits_2028(lent_and_owned) {
        assert!(!ir.is_empty());
    }

    // The stage is expanded in line: no closure is made for `$`, and none for a point-free stage.
    let inline = emits_2028(
        "def half :: i64 -> Maybe<i64> = \\x -> if x % 2 == 0 then Maybe.Some (x / 2) else Maybe.None\n\
         def chain :: Maybe<i64> -> i64 -> Maybe<i64> = \\m k -> m |?> half |?> $ + k |> ($ |?> $ * 2)\n\
         def boxed :: Maybe<i64> -> i64 -> Maybe<i64> = \\m k -> Maybe.map (\\x -> x + k) m\n\
         Maybe.or 0 (chain (Maybe.Some 8) 1) + Maybe.or 0 (boxed (Maybe.Some 8) 1)",
    );
    for ir in inline {
        let body = |name: &str| {
            let start = ir
                .find(&format!("@tz.fn.Main.{name}("))
                .unwrap_or_else(|| panic!("{name}\n{ir}"));
            let end = ir[start..].find("\n}\n").expect("the end of the function") + start;
            ir[start..end].to_owned()
        };
        // `Maybe.map` with a lambda builds a closure value; the pipeline builds none.
        assert!(body("boxed").contains("%tz.closure"), "{ir}");
        assert!(!body("chain").contains("%tz.closure"), "{ir}");
        assert!(!body("chain").contains("$lambda"), "{ir}");
    }

    // A stage is an argument of a `ref` (read) parameter like the other `Maybe` forms, with and
    // without `$`; a field or an element that holds the `Maybe` is lent, not moved out of what
    // holds it; and the topic itself is handed on with its own type, also when it is an `Rc`
    // or a `ref mut`.
    let arguments_places_and_topics = "\
record Bag { label: Maybe<string>, count: i64 }
record Node { name: Maybe<string> }
def inc :: i64 -> i64 = \\x -> x + 1
def some :: ref Maybe<i64> -> bool = \\m -> Maybe.is_some m
def bang :: ref string -> string = \\text -> text + \"!\"
def len :: Maybe<string> -> i64 = \\m -> Maybe.or 0 (m |?> $.length)
def take :: string -> i64 = \\text -> text.length
def field_length :: Bag -> Maybe<i64> = \\b -> b.label |?> $.length
def field_point_free :: ref Bag -> Maybe<i64> = \\b -> b.label |?> take
def pass :: own Maybe<Rc<Bag>> -> Maybe<Rc<Bag>> = \\m -> m |?> $
def pass_block :: own Maybe<Rc<Bag>> -> Maybe<Rc<Bag>> = \\m -> m |?> { $ }
def pass_mut { r } :: own Maybe<ref mut { r } Bag> -> Maybe<ref mut { r } Bag> = \\m -> m |?> $
def lent_nested :: ref Maybe<Maybe<string>> -> Maybe<ref string> = \\m -> m |?> $
def owned_nested :: own Maybe<Maybe<string>> -> Maybe<string> = \\m -> m |?> $
def copy_nested :: ref Maybe<Maybe<i64>> -> Maybe<i64> = \\m -> m |?> $

let m = Maybe.Some 4
let t = Maybe.Some \"ab\"
let a = Maybe.is_some (m |?> inc) && some (m |?> inc $) && some (m |> Maybe.map inc $)
let b = len ((ref t) |?> bang)
let bag = Bag { label: Maybe.Some \"abc\", count: 1 }
let xs = [Maybe.Some \"x\", Maybe.None]
let mut g: Arena<Node> = Arena.empty()
let h = Arena.insert (Node { name: Maybe.Some \"n\" }) (ref mut g)
let c = Maybe.or 0 (field_length bag) + Maybe.or 0 (field_point_free (ref bag))
let d = Maybe.or 0 (bag.label |?> take) + Maybe.or 0 (xs[0] |?> take) + Maybe.or 0 (g[h].name |?> take)
let kept = bag.count + xs.length
let rc = pass (pass_block (Maybe.Some (Rc.new (Bag { label: Maybe.None, count: 7 }))))
let e = match rc with | Maybe.Some shared -> shared.count | Maybe.None -> 0
let nested = Maybe.Some (Maybe.Some \"four\")
let f = match lent_nested (ref nested) with | Maybe.Some text -> text.length | Maybe.None -> 0
let numbers = Maybe.Some (Maybe.Some 5)
let n = Maybe.or 0 (copy_nested (ref numbers)) + Maybe.or 0 ((owned_nested nested) |?> $.length)
if a then b + c + d + kept + e + f + n else 0
";
    for ir in emits_2028(arguments_places_and_topics) {
        assert!(!ir.is_empty());
    }
    for ir in emits_2028(
        "record Bag { count: i64 }\n\
         def pass_mut { r } :: own Maybe<ref mut { r } Bag> -> Maybe<ref mut { r } Bag> = \\m -> m |?> $\n\
         let mut bag = Bag { count: 1 }\n\
         match pass_mut (Maybe.Some (ref mut bag)) with | Maybe.Some b -> b.count | Maybe.None -> 0",
    ) {
        assert!(!ir.is_empty());
    }
    // The move of a topic that the stage binds is reported with its name.
    let moved_twice = rejects_2028(
        "def twice :: own string -> own string -> i64 = \\a b -> a.length + b.length\n\
         \"a\" + \"b\" |> twice $ $",
        "E1012",
    );
    assert!(
        moved_twice.contains("use of moved or partially moved value '$'"),
        "{moved_twice}"
    );

    // A non-Copy topic is moved like any other value: two moves are `E1012`.
    rejects_2028(
        "def twice :: own string -> own string -> i64 = \\a b -> a.length + b.length\n\
         let s = \"ab\"\n\
         s |> twice $ $",
        "E1012",
    );
    rejects_2028(
        "def twice :: own string -> own string -> i64 = \\a b -> a.length + b.length\n\
         Maybe.or 0 (Maybe.Some \"ab\" |?> twice $ $)",
        "E1012",
    );
    // A stage with `$` binds a left side that is a `let mut` variable, so a non-Copy one is moved
    // into it (`E1012` on a later use); lending it with `ref` keeps it. An immutable variable is
    // not bound (A59, the test below).
    rejects_2028(
        "def len :: ref string -> i64 = \\s -> s.length\n\
         let mut s = \"ab\"\n\
         let n = s |> len $\n\
         n + s.length",
        "E1012",
    );
    for ir in emits_2028(
        "def len :: ref string -> i64 = \\s -> s.length\n\
         let mut s = \"ab\"\n\
         let n = (ref s) |> len $\n\
         n + s.length",
    ) {
        assert!(!ir.is_empty());
    }
    // A lent payload cannot be moved out of its `Maybe` (`E1012`).
    rejects_2028(
        "def take :: own string -> i64 = \\a -> a.length\n\
         def keep :: ref Maybe<string> -> Maybe<i64> = \\m -> m |?> take\n\
         keep (ref (Maybe.Some \"abc\"))",
        "E1012",
    );
    // A borrow of a temporary payload cannot leave the stage (`E1013`).
    rejects_2028(
        "record Bag { label: string }\n\
         def leak :: ref Arc.Weak<Bag> -> i64 = \\w ->\n    \
             let dangling = (Arc.upgrade w) |?> $.label\n    \
             match dangling with | Maybe.Some s -> s.length | Maybe.None -> 0\n\
         let strong = Arc.new (Bag { label: \"hi\" })\n\
         let weak = Arc.downgrade (ref strong)\n\
         leak (ref weak)",
        "E1013",
    );
    // The lent payload keeps its `Maybe` borrowed while the result lives (`E1014`).
    rejects_2028(
        "record Bag { label: string }\n\
         let mut some = Maybe.Some (Bag { label: \"alpha\" })\n\
         let held = (ref some) |?> $.label\n\
         some = Maybe.None\n\
         match held with | Maybe.Some s -> s.length | Maybe.None -> 0",
        "E1014",
    );
}

/// A59: a stage with `$` whose left side is an immutable non-Copy place does not bind it. `$`
/// is that place, so each `$` is checked as the place written there would be.
#[test]
fn a59_pipe_topic_is_the_immutable_place_on_the_left() {
    const PRELUDE: &str = "\
record Bag { label: string, count: i64 }
def len :: string -> i64 = \\s -> s.length
def pad :: string -> i64 -> i64 = \\s n -> s.length + n
def consume :: own string -> i64 = \\s -> s.length
def twice :: own string -> own string -> i64 = \\a b -> a.length + b.length
";
    let accepts = |body: &str| {
        for ir in emits_2028(&format!("{PRELUDE}{body}")) {
            assert!(!ir.is_empty());
        }
    };
    let rejects = |body: &str, code: &str| rejects_2028(&format!("{PRELUDE}{body}"), code);
    let moved = |body: &str, name: &str| {
        let message = rejects(body, "E1012");
        assert!(
            message.contains(&format!("use of moved or partially moved value '{name}'")),
            "{body}\n{message}"
        );
    };

    // The stage lends the place where the function reads it, as `len s` and `pad s 10` do.
    accepts("let s = \"ab\"\nlet a = len s + (s |> len)\na + s.length");
    accepts("let s = \"ab\"\nlet a = s |> len $\na + s.length");
    accepts("let s = \"ab\"\nlet a = s |> pad $ 10\na + s.length");
    accepts("let s = \"ab\"\ns |> pad $ s.length");
    accepts(
        "let bag = Bag { label: \"ab\", count: 1 }\nlet a = bag.label |> len $\na + bag.label.length",
    );
    accepts("let s = \"ab\"\nlet a = (ref s) |> len $\na + s.length");
    accepts("def both :: own string -> i64 = \\s -> (s |> pad $ 1) + s.length\nboth \"ab\"");
    accepts(
        "let m = Maybe.Some \"ab\"\n\
         match m with\n\
         | Maybe.Some text -> (text |> pad $ 1) + text.length\n\
         | Maybe.None -> 0",
    );
    // A field read through a shared reference is such a place too; binding it would move it out
    // of the reference.
    accepts(
        "def label_length :: ref Bag -> i64 = \\r -> r.label |> len $\n\
         label_length (ref (Bag { label: \"abc\", count: 1 }))",
    );

    // An `own` parameter takes the place by a move, and the diagnostics name the place.
    accepts("let s = \"ab\"\ns |> consume $");
    moved("let s = \"ab\"\nlet a = s |> consume $\na + s.length", "s");
    moved("let s = \"ab\"\ns |> twice $ $", "s");
    moved(
        "let bag = Bag { label: \"ab\", count: 1 }\nlet a = bag.label |> consume $\na + bag.label.length",
        "bag",
    );
    let out_of_reference = rejects(
        "def label_length :: ref Bag -> i64 = \\r -> r.label |> consume $\n\
         label_length (ref (Bag { label: \"abc\", count: 1 }))",
        "E1012",
    );
    assert!(
        out_of_reference.contains("cannot move a non-Copy value out of a reference"),
        "{out_of_reference}"
    );
    // `$` has the type of the left side, without a `ref`, and moves where a value is taken.
    accepts("let s = \"ab\"\nlet t: string = s |> $\nt.length");
    moved(
        "let s = \"ab\"\nlet t: string = s |> $\nt.length + s.length",
        "s",
    );
    const PAIR: &str =
        "let s = \"ab\"\nlet pair: (string * i64) = s |> ($, 1)\nlet (text, n) = pair\n";
    accepts(&format!("{PAIR}text.length + n"));
    moved(&format!("{PAIR}text.length + n + s.length"), "s");

    // A lambda captures the variable of the place, as it does when the variable is written.
    accepts("let s = \"ab\"\nlet f = s |> (\\extra -> len $ + extra)\nf 4");
    let through_topic = rejects(
        "let s = \"ab\"\nlet f = s |> (\\extra -> len $ + extra)\nf 4 + s.length",
        "E1012",
    );
    let written = rejects(
        "let s = \"ab\"\nlet f = \\extra -> len s + extra\nf 4 + s.length",
        "E1012",
    );
    assert_eq!(through_topic, written);
    // So a `$` that is a field makes the lambda capture the whole variable, which a stage that
    // bound the field did not (the decided change of A59): the rest of the variable is moved
    // with it, and the type of the variable, not of the field, has to be `Capture`. A block on
    // the left makes the field a value, which the stage binds as before; and a field read
    // through a shared reference is captured as that reference.
    const BAG: &str = "let bag = Bag { label: \"ab\", count: 1 }\n";
    let field_topic = rejects(
        &format!("{BAG}let f = bag.label |> (\\extra -> len $ + extra)\nf 4 + bag.count"),
        "E1012",
    );
    assert_eq!(
        field_topic,
        rejects(
            &format!("{BAG}let f = \\extra -> len bag.label + extra\nf 4 + bag.count"),
            "E1012"
        )
    );
    assert!(field_topic.contains("'bag'"), "{field_topic}");
    accepts(&format!(
        "{BAG}let f = {{ bag.label }} |> (\\extra -> len $ + extra)\nf 4 + bag.count"
    ));
    accepts(
        "def run :: ref Bag -> i64 = \\r -> { let f = r.label |> (\\extra -> len $ + extra); f 4 + r.count }\n\
         run (ref (Bag { label: \"abc\", count: 1 }))",
    );
    const HOLDER: &str = "\
record Loud { name: string }
instance Drop<Loud> {
    fn drop _value = ()
}
record Holder { label: string, loud: Loud }
let holder = Holder { label: \"ab\", loud: Loud { name: \"v\" } }
";
    let not_capture = rejects(
        &format!("{HOLDER}let f = holder.label |> (\\extra -> len $ + extra)\nf 4"),
        "E1005",
    );
    assert_eq!(
        not_capture,
        rejects(
            &format!("{HOLDER}let f = \\extra -> len holder.label + extra\nf 4"),
            "E1005"
        )
    );
    assert!(
        not_capture.contains("cannot capture Main.Holder"),
        "{not_capture}"
    );
    accepts(&format!(
        "{HOLDER}let f = {{ holder.label }} |> (\\extra -> len $ + extra)\nf 4"
    ));
    // A binding of the same name on the right side does not take `$`.
    accepts("let s = \"ab\"\ns |> (\\s -> len $ + s) 4");
    accepts("let s = \"ab\"\nlet a = s |> { let s = 1; len $ + s }\na + s.length");
    accepts("let n = 10\nn |> { let n = 99; $ + n }");
    // The `$` of an inner stage reaches the place of the outer one.
    accepts("let s = \"ab\"\nlet a = s |> ($ |> pad $ 1)\na + s.length");
    moved("let s = \"ab\"\ns |> ($ |> twice $ $)", "s");
    accepts("10 |> ($ + (2 |> $ * 3))");
    // The value that `do!` hands to its stages is an immutable local.
    accepts(
        "def text_of :: i64 -> Maybe<string> = \\n -> if n > 0 then Maybe.Some \"abc\" else Maybe.None\n\
         let built = Maybe {\n    \
             let! n = Maybe.Some 5\n    \
             do! text_of n |> pad $ 1 |> ignore $\n    \
             return n + 1\n\
         }\n\
         Maybe.or 0 built",
    );

    // The stages that still bind: a `let mut` variable, what an exclusive reference reaches (the
    // stage could write either), a Copy place, and a value.
    moved("let mut s = \"ab\"\nlet a = s |> len $\na + s.length", "s");
    accepts("let mut s = \"ab\"\nlet a = s |> { s = \"x\" + \"y\"; len $ }\na + s.length");
    let through_exclusive = rejects(
        "def label_length :: ref mut Bag -> i64 = \\m -> m.label |> len $\n\
         let mut bag = Bag { label: \"abc\", count: 1 }\n\
         label_length (ref mut bag)",
        "E1012",
    );
    assert!(
        through_exclusive.contains("cannot move a non-Copy value out of a reference"),
        "{through_exclusive}"
    );
    accepts("let mut a: [i64; 3] = [1, 2, 3]\na |> { Array.write 0 9 a; $[0] }");
    accepts("let n = 2\n(n |> Int.max $ 3) + n");
    moved("\"a\" + \"b\" |> twice $ $", "$");

    // A place stage is the code of the call that it stands for.
    let ir_of = |body: &str| emits_2028(&format!("{PRELUDE}{body}"));
    assert_eq!(
        ir_of("def both :: own string -> i64 = \\s -> (s |> pad $ 10) + s.length\nboth \"ab\""),
        ir_of("def both :: own string -> i64 = \\s -> (pad s 10) + s.length\nboth \"ab\""),
    );
}

/// A59: what follows from a place stage that moves nothing (the borrows and the life of the
/// value, what the right side captures, the result of the stage), where its diagnostics point,
/// and the left sides at the edges of the rule.
#[test]
fn a59_place_stage_lifetimes_captures_results_and_spans() {
    const PRELUDE: &str = "\
record Bag { label: string, count: i64 }
def len :: string -> i64 = \\s -> s.length
def pad :: string -> i64 -> i64 = \\s n -> s.length + n
def twice :: own string -> own string -> i64 = \\a b -> a.length + b.length
";
    let accepts = |body: &str| {
        for ir in emits_2028(&format!("{PRELUDE}{body}")) {
            assert!(!ir.is_empty());
        }
    };
    // The code, the message and the start of the primary span, as an offset in `body`.
    let failure = |body: &str| {
        let source = format!("{PRELUDE}{body}");
        let error = analyze_with_edition(&source, Edition::E2028)
            .expect_err(&source)
            .into_data();
        (
            error.code.to_string(),
            error.message,
            error.span.start - PRELUDE.len(),
        )
    };
    let fails = |body: &str, code: &str, part: &str| {
        let (found, message, start) = failure(body);
        assert_eq!(found, code, "{body}\n{message}");
        assert!(message.contains(part), "{body}\n{message}");
        start
    };
    let same_failure = |topic: &str, written: &str, code: &str, part: &str| {
        fails(topic, code, part);
        assert_eq!(failure(topic).1, failure(written).1);
    };

    // The value stays where it is, so a borrow that it holds lives as long as its variable: a
    // write to what it borrows is `E1014`, as after `peek g`. A block on the left moves the
    // value into the stage, which ends it there.
    const GUARD: &str = "\
record Guard {r} { target: ref {r} string, n: i64 }
instance Drop<Guard> {
    fn drop g = Debug.print (ref g.n)
}
def peek :: Guard -> i64 = \\g -> g.target.length + g.n
def run :: i64 -> i64
fn run n =
    let mut s = \"ab\" + \"c\"
    let g = Guard { target: ref s, n: n }
";
    const AFTER: &str = "    s = \"longer\" + \"!\"\n    seen + s.length\nrun 1";
    let write = fails(
        &format!("{GUARD}    let seen = g |> peek $\n{AFTER}"),
        "E1014",
        "access conflicts with a live borrow",
    );
    assert_eq!(
        write,
        GUARD.len() + "    let seen = g |> peek $\n    ".len()
    );
    assert_eq!(
        failure(&format!("{GUARD}    let seen = g |> peek $\n{AFTER}")).1,
        failure(&format!("{GUARD}    let seen = peek g\n{AFTER}")).1
    );
    accepts(&format!("{GUARD}    let seen = {{ g }} |> peek $\n{AFTER}"));

    // A `tzroutine`, the body of a computation expression and a callback capture the variable
    // of the place, like a lambda and like the written form: a field on the left takes the
    // whole variable with it, and a block on the left hands the field alone.
    const BAG: &str = "let bag = Bag { label: \"ab\", count: 1 }\n";
    same_failure(
        &format!("{BAG}bag.label |> tzroutine {{ Debug.print (len $) }}\nbag.count"),
        &format!("{BAG}tzroutine {{ Debug.print (len bag.label) }}\nbag.count"),
        "E1012",
        "'bag'",
    );
    accepts(&format!(
        "{BAG}{{ bag.label }} |> tzroutine {{ Debug.print (len $) }}\nbag.count"
    ));
    same_failure(
        &format!(
            "{BAG}let m = bag.label |> Maybe {{ let! n = Maybe.Some 1; return pad $ n }}\n\
             let shown = Maybe.or 0 m\nshown + bag.count"
        ),
        &format!(
            "{BAG}let m = Maybe {{ let! n = Maybe.Some 1; return pad bag.label n }}\n\
             let shown = Maybe.or 0 m\nshown + bag.count"
        ),
        "E1012",
        "'bag'",
    );
    accepts(&format!(
        "{BAG}let m = {{ bag.label }} |> Maybe {{ let! n = Maybe.Some 1; return pad $ n }}\n\
         let shown = Maybe.or 0 m\nshown + bag.count"
    ));
    same_failure(
        &format!(
            "{BAG}let xs = [1, 2]\nlet ys = bag.label |> Array.map (\\n -> pad $ n) (ref xs)\nys[0] + bag.count"
        ),
        &format!(
            "{BAG}let xs = [1, 2]\nlet ys = Array.map (\\n -> pad bag.label n) (ref xs)\nys[0] + bag.count"
        ),
        "E1012",
        "'bag'",
    );

    // The stage is a value. One that ends in `$`, or in a field of `$`, moves that out, where
    // the place written there would be lent.
    let moved_out = fails(
        "let s = \"ab\"\nlet a = len (s |> $)\na + s.length",
        "E1012",
        "'s'",
    );
    assert_eq!(
        moved_out,
        "let s = \"ab\"\nlet a = len (s |> $)\na + ".len()
    );
    fails(
        &format!("{BAG}let a = bag |> $.label |> len $\na + bag.label.length"),
        "E1012",
        "'bag'",
    );
    accepts(&format!(
        "{BAG}let a = bag |> $.label |> len $\na + bag.count"
    ));
    const THROUGH: &str = "def run :: ref Bag -> i64 = \\r -> len (r.label |> $)\n";
    let out_of_reference = fails(
        &format!("{THROUGH}run (ref (Bag {{ label: \"abc\", count: 1 }}))"),
        "E1012",
        "cannot move a non-Copy value out of a reference",
    );
    assert_eq!(out_of_reference, THROUGH.find('$').unwrap());

    // `E1012` points at the `$` that moves: here the second one. `E1013` points at the stage
    // whose value leaves, and names the borrow at `$` in a note.
    const TWICE: &str = "let s = \"ab\"\ns |> twice $ $";
    assert_eq!(fails(TWICE, "E1012", "'s'"), TWICE.len() - 1);
    const LEAK: &str = "def first :: ref string -> ref string = \\text -> text\n\
                        def leak :: own string -> ref string = \\s -> s |> first (ref $)\n";
    let leaked = fails(
        &format!("{LEAK}(leak \"ab\").length"),
        "E1013",
        "cannot return a reference to a local value",
    );
    assert_eq!(leaked, LEAK.find("s |> first").unwrap());

    // A type that is not known to be Copy makes a place stage: a type variable, and the open
    // type of a lambda's parameter.
    accepts(
        "def both :: (ref 'a -> i64) -> own 'a -> i64 = \\f x -> (x |> f (ref $)) + (x |> f (ref $))\n\
         def size :: ref string -> i64 = \\s -> s.length\n\
         both size \"ab\"",
    );
    accepts("let f = \\x -> (x |> pad $ 1) + (x |> pad $ 2)\nf \"ab\"");

    // What an exclusive reference reaches stays a stage that binds, however the reference is
    // held: the move out of the reference is reported at the left side.
    const HOLDER: &str = "record Holder {r} { inner: ref mut {r} Bag, n: i64 }\n";
    for (body, left) in [
        (
            "let mut bag = Bag { label: \"ab\", count: 1 }\nlet m = ref mut bag\nm.label |> len $"
                .to_owned(),
            "m.label |>",
        ),
        (
            format!(
                "{HOLDER}let mut bag = Bag {{ label: \"ab\", count: 1 }}\n\
                 let h = Holder {{ inner: ref mut bag, n: 1 }}\nh.inner.label |> len $"
            ),
            "h.inner.label |>",
        ),
        (
            format!(
                "{HOLDER}def run {{r}} :: ref Holder {{r}} -> i64 = \\r -> r.inner.label |> len $\n\
                 let mut bag = Bag {{ label: \"ab\", count: 1 }}\n\
                 let h = Holder {{ inner: ref mut bag, n: 1 }}\nrun (ref h)"
            ),
            "r.inner.label |>",
        ),
    ] {
        let start = fails(
            &body,
            "E1012",
            "cannot move a non-Copy value out of a reference",
        );
        assert_eq!(start, body.find(left).unwrap(), "{body}");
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

#[test]
fn a58_pipe_topic_and_optional_pipe_immutable_places() {
    // Ordinary `|>` place stages: immutable locals, fields, `ref` / `Rc` / `Arc` dereferences,
    // `for` element views, generic read parameters, unannotated lambdas, and immutable `ref mut`
    // reborrows do not move the left-hand place when the right-hand side borrows it.
    let ordinary_pipe_places = "\
record Bag { label: string, count: i64 }
def len :: string -> i64 = \\s -> s.length
def pad :: string -> i64 -> i64 = \\s width -> s.length + width
def fill :: mut Bag -> i64 -> unit = \\b delta -> b.count = b.count + delta
def via_generic :: 'a -> (ref 'a -> i64 -> i64) -> i64 = \\x g -> (x |> g $ 1) + (x |> g $ 2)
def consume :: own string -> i64 = \\s -> s.length

let s = \"hello\"
let a1 = (s |> len $) + (s |> pad $ 10) + (s |> pad $ s.length) + s.length
let bag = Bag { label: \"world\", count: 3 }
let a2 = (bag.label |> len $) + bag.label.length
let r_bag: ref Bag = ref bag
let rc_bag = Rc.new (Bag { label: \"rc\", count: 4 })
let arc_bag = Arc.new (Bag { label: \"arc\", count: 5 })
let a3 = (r_bag.label |> len $) + (rc_bag.label |> len $) + (arc_bag.label |> len $) + rc_bag.count + arc_bag.count
let strings = [\"aa\", \"bbb\"]
let mut loop_sum = 0
for item in strings do
    loop_sum = loop_sum + (item |> pad $ 1)
let a4 = via_generic s pad + s.length
let unannotated = \\text -> (text |> pad $ $.length) + text.length
let unannotated_read: ref string -> i64 = \\text -> (text |> pad $ $.length) + text.length
let a5 = unannotated \"unannot\" + unannotated_read (ref s) + s.length
let mut mbag = Bag { label: \"m\", count: 1 }
let r_mut = ref mut mbag
r_mut |> fill $ 2
fill r_mut 3
let a6 = mbag.count
let moved_val: string = \"gone\" |> $
let moved_pair: (string * i64) = { let tmp = \"pair\"; tmp |> ($, 7) }
let cap_ref_fn = r_bag.label |> (\\extra -> len $ + extra)
let cap_let_rec = s |> {
    let rec add_len: i64 -> i64 = \\extra -> len $ + extra;
    add_len 4
}
let cap_owned_fn = {
    let s_for_owned = \"hello\";
    let f = s_for_owned |> Owned.function (\\extra -> len $ + extra);
    Owned.call (ref f) 4
}
let s_for_closure = \"hello\"
let cap_move_fn = s_for_closure |> (\\extra -> len $ + extra)
let a7 = cap_ref_fn 4 + cap_let_rec + cap_owned_fn + cap_move_fn 4 + s.length + r_bag.count
let s_shadow = \"hello\"
let shadow1 = s_shadow |> (\\s_shadow -> len $ + s_shadow) 1
let shadow2 = (s |> { let s = 2; len $ + s }) + s.length
let n = 10
let shadow3 = n |> { let n = 99; $ + n }
let nest1 = (s |> ($ |> pad $ 1)) + s.length
let nest2 = (s |> (len $ + (10 |> $ + 1))) + s.length
let nest3 = (10 |> ($ + (s |> len $))) + s.length
a1 + a2 + a3 + loop_sum + a4 + a5 + a6 + consume moved_val + (match moved_pair with | (p, k) -> p.length + k) + a7 + shadow1 + shadow2 + shadow3 + nest1 + nest2 + nest3
";
    for ir in emits_2028(ordinary_pipe_places) {
        assert!(!ir.is_empty());
    }

    // Optional `|?>` on owned immutable `Maybe<T>` places and `for` borrowed views.
    let optional_pipe_places = "\
record Bag { label: string, count: i64, opt: Maybe<string> }
record PipeLink { value: i64, next: Maybe<Rc<PipeLink>> }
record Pair { a: string, b: string }
def count_of :: Bag -> i64 = \\b -> b.count
def pad_bag :: Bag -> i64 -> i64 = \\b k -> b.label.length + b.count + k
def bump :: mut Bag -> i64 = \\b -> { b.count = b.count + 10; b.count }
def take_bag :: own Bag -> i64 = \\b -> b.label.length + b.count

let m = Maybe.Some (Bag { label: \"hello\", count: 4, opt: Maybe.Some \"inner\" })
let b1 = Maybe.or 0 (m |?> count_of) +
    Maybe.or 0 (m |?> pad_bag $ 10) +
    Maybe.or 0 (m |?> $.count) +
    Maybe.or 0 (m |?> $.label.length)
let borrowed_lbl: Maybe<ref string> = m |?> (ref $.label)
let borrowed_opt: Maybe<ref string> = m |?> (ref $.opt)
let b2 = (match borrowed_lbl with | Maybe.Some t -> t.length | Maybe.None -> 0) +
    (match borrowed_opt with | Maybe.Some t -> t.length | Maybe.None -> 0)
let cap_m_rec = Maybe.or 0 (m |?> {
    let rec add_bag: i64 -> i64 = \\extra -> $.label.length + extra;
    add_bag 6
})
let shadow_m_block = Maybe.or 0 (m |?> { let m = 3; $.label.length + m })
let m_for_closure = Maybe.Some (Bag { label: \"hello\", count: 4, opt: Maybe.None })
let cap_m = m_for_closure |?> (\\extra -> $.label.length + extra)
let m_shadow = Maybe.Some (Bag { label: \"hello\", count: 4, opt: Maybe.None })
let b3 = cap_m_rec +
    shadow_m_block +
    (match cap_m with | Maybe.Some f -> f 6 | Maybe.None -> 0) +
    Maybe.or 0 (m_shadow |?> (\\m_shadow -> $.label.length + m_shadow) 3)
let consumed_m = Maybe.or 0 (m |?> take_bag)

let rows = Maybe.Some [[1, 2], [3, 4]]
let b4 = Maybe.or 0 (rows |?> $[1][0]) +
    Maybe.or 0 (rows |?> $?[1] |?> $?[1]) +
    Maybe.or 0 (rows |?> $.length)
let tail = Rc.new (PipeLink { value: 20, next: Maybe.None })
let first = Maybe.Some (Rc.new (PipeLink { value: 10, next: Maybe.Some tail }))
let b5 = Maybe.or 0 (first |?> $.next |?> $.value) +
    Maybe.or 0 (first |?> $.value)
let mut target = Bag { label: \"mut\", count: 1, opt: Maybe.None }
let m_ref_mut = Maybe.Some (ref mut target)
let b6 = Maybe.or 0 (m_ref_mut |?> bump) + Maybe.or 0 (m_ref_mut |?> bump $)
let b6_after = target.count

let maybes = [Maybe.Some (Bag { label: \"x\", count: 2, opt: Maybe.None }), Maybe.None]
let mut view_sum = 0
for elem in maybes do {
    let v_lbl: Maybe<ref string> = elem |?> $.label;
    view_sum = view_sum +
        Maybe.or 0 (elem |?> count_of) +
        Maybe.or 0 (elem |?> $.label.length) +
        (match v_lbl with | Maybe.Some s -> s.length | Maybe.None -> 0)
}

let nested = Maybe.Some (Maybe.Some \"abcd\")
let b7 = Maybe.or 0 (nested |?> ($ |?> $.length)) +
    Maybe.or 0 (nested |?> $ |?> $.length)
let mp = Maybe.Some (Pair { a: \"aa\", b: \"bbb\" })
let only_a: Maybe<string> = mp |?> $.a
let b8 = Maybe.or 0 (only_a |?> $.length)
let mut reassign = Maybe.Some \"hello\"
let b9 = Maybe.or 0 (reassign |?> { reassign = Maybe.None; $.length })
b1 + b2 + b3 + consumed_m + b4 + b5 + b6 + b6_after + view_sum + b7 + b8 + b9
";
    for ir in emits_2028(optional_pipe_places) {
        assert!(!ir.is_empty());
    }

    let opt_after_move = rejects_2028(
        "record Bag { label: string }\n\
         def take :: own Bag -> i64 = \\b -> b.label.length\n\
         let m = Maybe.Some (Bag { label: \"ab\" })\n\
         let a = Maybe.or 0 (m |?> take)\n\
         a + Maybe.or 0 (m |?> $.label.length)",
        "E1012",
    );
    assert!(
        opt_after_move.contains("use of moved or partially moved value 'm'"),
        "{opt_after_move}"
    );

    let opt_twice = rejects_2028(
        "def twice :: own string -> own string -> i64 = \\a b -> a.length + b.length\n\
         let m = Maybe.Some \"ab\"\n\
         Maybe.or 0 (m |?> twice $ $)",
        "E1012",
    );
    assert!(
        opt_twice.contains("use of moved or partially moved value 'm'"),
        "{opt_twice}"
    );

    rejects_2028(
        "record Bag { label: string }\n\
         def leak :: i64 -> Maybe<ref string> = \\_ -> {\n    \
             let m = Maybe.Some (Bag { label: \"ab\" });\n    \
             m |?> (ref $.label)\n\
         }\n\
         match leak 0 with | Maybe.Some s -> s.length | Maybe.None -> 0",
        "E1013",
    );

    rejects_2028(
        "record Bag { label: string }\n\
         def take :: own Maybe<Bag> -> i64 = \\_ -> 0\n\
         let m = Maybe.Some (Bag { label: \"ab\" })\n\
         let held = m |?> (ref $.label)\n\
         let moved = take m\n\
         moved + (match held with | Maybe.Some s -> s.length | Maybe.None -> 0)",
        "E1014",
    );
}

#[test]
fn ga05_optional_pipe_payload_place_compound_assign_and_postfix_at() {
    let source = "\
record Bag { label: string, count: i64 }
record Holder { rows: [[string]] }

def one :: unit -> i64 = \\() -> 1

def update_param {r} :: own Maybe<ref mut {r} Bag> -> i64 = \\m ->
    let a = m |?> { $.count += 5; $.count }
    let b = m |?> { $.count += $.count; $.label += \"x\"; (deref $).count += 2; $.count + $.label.length }
    let c = m |?> $.count
    Maybe.or 0 a + Maybe.or 0 b + Maybe.or 0 c

def read_rows_param :: own Maybe<[[string]]> -> i64 = \\rows ->
    Maybe.or 0 (rows |?> (one ())@[$].length)

let mut bag = Bag { label: \"m\", count: 1 }
let m = Maybe.Some (ref mut bag)
let a1 = m |?> { $.count += 5; $.count }
let a2 = m |?> { $.count += $.count; $.label += \"x\"; (deref $).count += 2; $.count + $.label.length }
let a3 = m |?> $.count
let bag_after = bag.count

let mut bag_p = Bag { label: \"p\", count: 1 }
let from_param = update_param (Maybe.Some (ref mut bag_p))

let mut arr = [1, 2, 3]
let ma = Maybe.Some (ref mut arr)
let b1 = ma |?> { $[0] += 9; 0@[$] += 1; $[0] += $[1]; (one ())@[$] += 10; $[0] + $[1] }

let mut n = 10
let mn = Maybe.Some (ref mut n)
let c1 = mn |?> { deref $ += 5; deref $ += deref $; deref $ }

let rows = Maybe.Some [[\"a\", \"bb\"], [\"ccc\"]]
let mut k = 1
let d1 = rows |?> (one ())@[$].length
let d2 = rows |?> k@[$].length
let d3 = rows |?> { let r = ref ((one ())@[$]); r.length }
let d4 = read_rows_param (Maybe.Some [[\"a\", \"bb\"], [\"ccc\"]])

let holder = Maybe.Some (Holder { rows: [[\"a\", \"bb\"], [\"ccc\"]] })
let d5 = holder |?> (one ())@[$.rows].length

let mut sarr = [\"a\", \"bb\"]
let ms = Maybe.Some (ref mut sarr)
let d6 = ms |?> { (one ())@[$] = \"zzz\"; (one ())@[$].length }

let nested = Maybe.Some (Maybe.Some [[\"a\", \"bb\"], [\"ccc\"]])
let d7 = nested |?> ($ |?> (one ())@[$].length)

let mut mut_bag = Bag { label: \"q\", count: 2 }
let mut mut_m = Maybe.Some (ref mut mut_bag)
let e1 = mut_m |?> { mut_m = Maybe.None; $.count += 5; $.count }
let mut mut_rows = Maybe.Some [[\"a\", \"bb\"], [\"ccc\"]]
let e2 = mut_rows |?> { mut_rows = Maybe.None; (one ())@[$].length }

Maybe.or 0 a1 + Maybe.or 0 a2 + Maybe.or 0 a3 + bag_after +
    from_param + Maybe.or 0 b1 + Maybe.or 0 c1 +
    Maybe.or 0 d1 + Maybe.or 0 d2 + Maybe.or 0 d3 + d4 +
    Maybe.or 0 d5 + Maybe.or 0 d6 + Maybe.or 0 d7 +
    Maybe.or 0 e1 + Maybe.or 0 e2
";
    for ir in emits_2028(source) {
        assert!(!ir.is_empty());
    }

    // Read-only `key@[$]` on an optional-pipe payload place works in Edition 2026 too.
    for ir in emits(
        "def one :: unit -> i64 = \\() -> 1\n\
         let rows = Maybe.Some [[\"a\", \"bb\"], [\"ccc\"]]\n\
         Maybe.or 0 (rows |?> (one ())@[$].length)",
    ) {
        assert!(!ir.is_empty());
    }

    // A key that mutates the container through `$` still conflicts with the element's borrow.
    rejects_2028(
        "let mut rows = [[\"a\"], [\"bb\"]]\n\
         let m = Maybe.Some (ref mut rows)\n\
         Maybe.or 0 (m |?> ({ Array.write 0 [\"x\"] $; 1 })@[$].length)",
        "E1014",
    );
}

#[test]
fn ga07_pipe_topic_copy_diagnostic_spans_and_borrowed_note() {
    use tsuzuri::analyze_all;
    use tsuzuri::diagnostic::RelatedRole;

    let common = "\
record Bag { label: string, count: i64 }
record Holder {r} { inner: ref {r} Bag, name: string }
record Shelf { rc: Rc<Bag>, n: i64 }
def pad :: string -> i64 -> i64 = \\s k -> s.length + k
def first :: ref string -> ref string = \\text -> text
def consume_holder {r} :: own Holder {r} -> i64 = \\h -> h.name.length
def consume_rc :: own Rc<Bag> -> i64 = \\b -> b.count
def consume_arc :: own Arc<Bag> -> i64 = \\b -> b.count
def consume_shelf :: own Shelf -> i64 = \\s -> s.n
";

    // Program A: field through a reference field of a moved holder -> E1012 and E1013 both have `$`'s 1-byte span.
    let prog_a = format!(
        "{common}def f :: i64 =\n\
         \x20   let bag = Bag {{ label: \"ab\", count: 1 }}\n\
         \x20   let h = Holder {{ inner: ref bag, name: \"n\" + \"m\" }}\n\
         \x20   let k = consume_holder h\n\
         \x20   k + (h.inner.label |> pad $ 1)\n"
    );
    let dollar_a = prog_a.find("$ 1").unwrap();
    let errs_a = analyze_all(&prog_a).expect_err("program A").diagnostics;
    assert!(
        errs_a.iter().any(|d| d.code == "E1012"),
        "expected E1012: {errs_a:?}"
    );
    assert!(
        errs_a.iter().any(|d| d.code == "E1013"),
        "expected E1013: {errs_a:?}"
    );
    for d in &errs_a {
        assert_eq!(
            (d.span.start, d.span.end),
            (dollar_a, dollar_a + 1),
            "program A diagnostic {}: {d:?}",
            d.code
        );
    }

    // Program B (Rc, nested Shelf.rc, move inside stage block, Arc): E1012 carries `$`'s 1-byte span.
    for (label, body) in [
        (
            "rc",
            "def f :: i64 =\n\
             \x20   let rc = Rc.new (Bag { label: \"ab\", count: 1 })\n\
             \x20   let n = consume_rc rc\n\
             \x20   n + (rc.label |> pad $ 1)\n",
        ),
        (
            "shelf_rc",
            "def f :: i64 =\n\
             \x20   let shelf = Shelf { rc: Rc.new (Bag { label: \"ab\", count: 1 }), n: 2 }\n\
             \x20   let n = consume_shelf shelf\n\
             \x20   n + (shelf.rc.label |> pad $ 1)\n",
        ),
        (
            "rc_block",
            "def f :: i64 =\n\
             \x20   let rc = Rc.new (Bag { label: \"ab\", count: 1 })\n\
             \x20   rc.label |> { let k = consume_rc rc; k + pad $ 1 }\n",
        ),
        (
            "arc",
            "def f :: i64 =\n\
             \x20   let arc = Arc.new (Bag { label: \"ab\", count: 1 })\n\
             \x20   let n = consume_arc arc\n\
             \x20   n + (arc.label |> pad $ 1)\n",
        ),
    ] {
        let src = format!("{common}{body}");
        let dollar = src.find("$ 1").unwrap();
        let errs = analyze_all(&src).expect_err(label).diagnostics;
        let e1012 = errs
            .iter()
            .find(|d| d.code == "E1012")
            .unwrap_or_else(|| panic!("{label}: expected E1012, got {errs:?}"));
        assert_eq!(
            (e1012.span.start, e1012.span.end),
            (dollar, dollar + 1),
            "{label}: E1012 span {e1012:?}"
        );
    }

    // Program C (Rc and Arc): E1014 carries the `value borrowed here` note pointing at `$`.
    for (label, body) in [
        (
            "rc_conflict",
            "def f :: i64 =\n\
             \x20   let rc = Rc.new (Bag { label: \"ab\", count: 1 })\n\
             \x20   let r = rc.label |> first $\n\
             \x20   let n = consume_rc rc\n\
             \x20   r.length + n\n",
        ),
        (
            "arc_conflict",
            "def f :: i64 =\n\
             \x20   let arc = Arc.new (Bag { label: \"ab\", count: 1 })\n\
             \x20   let r = arc.label |> first $\n\
             \x20   let n = consume_arc arc\n\
             \x20   r.length + n\n",
        ),
    ] {
        let src = format!("{common}{body}");
        let dollar = src.find("$\n").unwrap();
        let errs = analyze_all(&src).expect_err(label).diagnostics;
        let e1014 = errs
            .iter()
            .find(|d| d.code == "E1014")
            .unwrap_or_else(|| panic!("{label}: expected E1014, got {errs:?}"));
        let borrowed = e1014
            .related
            .iter()
            .find(|r| r.role == RelatedRole::BorrowedHere)
            .unwrap_or_else(|| panic!("{label}: missing BorrowedHere note in {e1014:?}"));
        assert_eq!(borrowed.message, "value borrowed here", "{label}");
        assert_eq!(
            (borrowed.span.start, borrowed.span.end),
            (dollar, dollar + 1),
            "{label}: BorrowedHere span {borrowed:?}"
        );
    }
}

#[test]
fn ga09_optional_pipe_copy_view_local_uses_value_at_entry_ir() {
    fn fn_body<'a>(ir: &'a str, name: &str) -> &'a str {
        let marker = format!("@tz.fn.Main.{name}(");
        let start = ir
            .find(&marker)
            .unwrap_or_else(|| panic!("missing function {name} in IR"));
        let rest = &ir[start..];
        let end = rest.find("\n}\n").map(|i| i + 2).unwrap_or(rest.len());
        &rest[..end]
    }

    // Exact GA09 program: view local `m` with `Copy` payload (`i64`) takes value-at-entry path,
    // matching an explicit `let v = m; v |?> $ + 1` owned local and pre-A58 (`7e2fa907`) IR.
    let view_src = "\
def total :: [Maybe<i64>] -> i64 = \\maybes ->
    let mut sum = 0
    for m in maybes do
        sum = sum + Maybe.or 0 (m |?> $ + 1)
    sum

total [Maybe.Some 1, Maybe.None, Maybe.Some 3]
";
    let owned_src = "\
def total :: [Maybe<i64>] -> i64 = \\maybes ->
    let mut sum = 0
    for m in maybes do
        let v = m
        sum = sum + Maybe.or 0 (v |?> $ + 1)
    sum

total [Maybe.Some 1, Maybe.None, Maybe.Some 3]
";
    let [view_native, view_wasm] = emits(view_src);
    let [owned_native, owned_wasm] = emits(owned_src);
    for (target, view_ir, owned_ir) in [
        ("native", &view_native, &owned_native),
        ("wasm32", &view_wasm, &owned_wasm),
    ] {
        let body = fn_body(view_ir, "total");
        assert!(
            body.contains("alloca %\"tz.union.Maybe.Maybe[i64]\""),
            "{target}: expected value-at-entry alloca in Main.total:\n{body}"
        );
        assert!(
            body.contains("load %\"tz.union.Maybe.Maybe[i64]\""),
            "{target}: expected whole-Maybe load in Main.total:\n{body}"
        );
        // The value-at-entry `for m in maybes` loop loads the element once into the `$opt.val.`
        // slot, without lending `&m` to an `$opt.ref.` pointer and branching before payload load.
        let owned_body = fn_body(owned_ir, "total");
        assert!(
            owned_body.contains("load %\"tz.union.Maybe.Maybe[i64]\""),
            "{target}: owned reference path:\n{owned_body}"
        );
    }

    // All other `Copy`-payload view-local shapes from GA09: omitted `$`, binary call, `Maybe<ref
    // Bag>`, pattern-bound view through `ref Box`, and `Maybe<(i64 * i64)>`.
    let shapes = "\
record Bag { label: string, count: i64 }
union Box = Full of Maybe<i64> | Empty
def inc :: i64 -> i64 = \\x -> x + 1
def sub :: i64 -> i64 -> i64 = \\a b -> a - b

def sum_inc :: [Maybe<i64>] -> i64 = \\xs ->
    let mut s = 0
    for m in xs do
        s = s + Maybe.or 0 (m |?> inc)
    s

def sum_sub :: [Maybe<i64>] -> i64 = \\xs ->
    let mut s = 0
    for m in xs do
        s = s + Maybe.or 0 (m |?> sub $ 1)
    s

def sum_refs {r} :: [Maybe<ref {r} Bag>] -> i64 = \\xs ->
    let mut s = 0
    for m in xs do
        s = s + Maybe.or 0 (m |?> $.count)
    s

def from_box :: ref Box -> i64 = \\b ->
    match b with
    | Box.Full m -> Maybe.or 0 (m |?> $ + 1)
    | Box.Empty -> 0

def sum_pairs :: [Maybe<(i64 * i64)>] -> i64 = \\xs ->
    let mut s = 0
    for m in xs do
        s = s + Maybe.or 0 (m |?> match $ with | (a, b) -> a + b)
    s

let bag = Bag { label: \"x\", count: 5 }
let bx = Box.Full (Maybe.Some 7)
sum_inc [Maybe.Some 1, Maybe.None] +
    sum_sub [Maybe.Some 4, Maybe.None] +
    sum_refs [Maybe.Some (ref bag), Maybe.None] +
    from_box (ref bx) +
    sum_pairs [Maybe.Some (2, 3), Maybe.None]
";
    let [shapes_native, shapes_wasm] = emits(shapes);
    for (is_wasm, ir) in [(false, &shapes_native), (true, &shapes_wasm)] {
        for (name, union_ty) in [
            ("sum_inc", "%\"tz.union.Maybe.Maybe[i64]\""),
            ("sum_sub", "%\"tz.union.Maybe.Maybe[i64]\""),
            ("from_box", "%\"tz.union.Maybe.Maybe[i64]\""),
            ("sum_pairs", "%\"tz.union.Maybe.Maybe[tuple[i64,i64]]\""),
        ] {
            let body = fn_body(ir, name);
            assert!(
                body.contains(&format!("load {union_ty}")),
                "{name}: expected value-at-entry load of {union_ty}:\n{body}"
            );
        }
        let refs_body = fn_body(ir, "sum_refs");
        let expected_refs_alloca = if is_wasm {
            "alloca %\"tz.union.Maybe.Maybe[ref[Main.Bag]]\""
        } else {
            "alloca ptr"
        };
        assert!(
            refs_body.contains(expected_refs_alloca),
            "sum_refs (wasm={is_wasm}): expected {expected_refs_alloca}:\n{refs_body}"
        );
    }

    // Non-Copy payload view locals stay on the borrow path (`$` is `ref Bag`, moving it is E1012).
    rejects(
        "record Bag { label: string }\n\
         def take :: own Bag -> i64 = \\b -> b.label.length\n\
         let maybes = [Maybe.Some (Bag { label: \"a\" }), Maybe.None]\n\
         let mut sum = 0\n\
         for m in maybes do { sum = sum + Maybe.or 0 (m |?> take) }\n\
         sum",
        "E1012",
    );
}

#[test]
fn gd88_arena_bracket_write_guards_base_during_key() {
    let assert_guard_err = |source: &str, needle: &str| {
        let err = analyze_with_edition(source, Edition::E2028).expect_err(source);
        assert_eq!(err.code, "E1014", "{source}\n{err:?}");
        assert_eq!(err.kind, Some("borrow_conflict"), "{source}\n{err:?}");
        let snippet = &source[err.span.start..err.span.end.min(source.len())];
        assert!(
            snippet.contains(needle) || needle.contains(snippet),
            "{source}\nexpected span at {needle:?}, got {snippet:?}"
        );
    };
    let header = "\
record Node { value: i64, name: string, items: [i64] }
record Holder { arena: Arena<Node>, tag: i64 }
def fresh :: i64 -> Arena<Node> = \\n ->
    let mut a: Arena<Node> = Arena.empty()
    let _ = Arena.insert (Node { value: n, name: \"a\", items: [1i64] }) (ref mut a)
    a
def poke :: ref mut Arena<Node> -> Arena.Handle<Node> = \\a ->
    Arena.insert (Node { value: 7, name: \"b\", items: [2i64] }) a
def one :: unit -> i64 = \\() -> 1
";

    // Exact reproducers 1 and 2.
    let r1 = format!(
        "{header}let mut g = fresh 1\n\
         g[Arena.insert (Node {{ value: 7, name: \"x\", items: [1i64] }}) (ref mut g)].value = 5\n\
         Arena.len (ref g)"
    );
    assert_guard_err(&r1, "ref mut g");

    let r2 = format!(
        "{header}let mut xs = [fresh 1, fresh 2]\n\
         let h = Arena.insert (Node {{ value: 3, name: \"x\", items: [1i64] }}) (ref mut xs[1])\n\
         xs[1][{{ xs = [fresh 7]; h }}].value = 5\n\
         xs.length"
    );
    assert_guard_err(&r2, "xs = [fresh 7]");

    // 40 combinations: 5 bases x 4 write forms x 2 mutating key forms.
    let bases = [
        (
            "let mut g = fresh 1\nlet h = poke (ref mut g)\nlet mut n = 0i64\n",
            "g",
            "ref mut g",
            "g = fresh 4",
            "g",
        ),
        (
            "let mut r = Holder { arena: fresh 1, tag: 0 }\nlet h = poke (ref mut r.arena)\nlet mut n = 0i64\n",
            "r.arena",
            "ref mut r.arena",
            "r.arena = fresh 4",
            "r.arena",
        ),
        (
            "let mut h0 = fresh 1\nlet h = poke (ref mut h0)\nlet p = ref mut h0\nlet mut n = 0i64\n",
            "p",
            "ref mut p",
            "h0 = fresh 4",
            "p",
        ),
        (
            "let mut xs = [fresh 1, fresh 2]\nlet h = poke (ref mut xs[1])\nlet mut n = 0i64\n",
            "xs[1]",
            "ref mut xs[1]",
            "xs = [fresh 4]",
            "xs",
        ),
        (
            "let mut xs = [fresh 1, fresh 2]\nlet h = poke (ref mut xs[1])\nlet mut n = 0i64\n",
            "xs[one ()]",
            "ref mut xs[1]",
            "xs = [fresh 4]",
            "xs",
        ),
    ];
    for (setup, base, excl_arg, assign_stmt, assign_needle) in bases {
        let keys = [
            (format!("poke ({excl_arg})"), excl_arg.to_owned()),
            (format!("{{ {assign_stmt}; h }}"), assign_needle.to_owned()),
        ];
        for (key, needle) in keys {
            // Skip `p` with `h0 = fresh 4` because `p` is already pinned by `ref mut h0`;
            // instead test assigning `r = ...` for `p` via a function returning `Arena<Node>` below.
            let (setup_use, key_use, needle_use) = if base == "p" && assign_stmt == "h0 = fresh 4" {
                (
                    "def inner :: ref mut Arena<Node> -> Arena.Handle<Node> -> i64 = \\p h ->\n    ".to_owned(),
                    "{ deref p = fresh 4; h }".to_owned(),
                    "deref p = fresh 4".to_owned(),
                )
            } else {
                (setup.to_owned(), key.clone(), needle.clone())
            };
            let wrap = |stmt: &str| {
                if base == "p" && assign_stmt == "h0 = fresh 4" {
                    format!("{header}{setup_use}let mut n = 0i64\n    {stmt}\n    n\n0")
                } else {
                    format!("{header}{setup_use}{stmt}\n0")
                }
            };
            if base == "p" && needle_use == "ref mut p" {
                let s = "def inner :: ref mut Arena<Node> -> Arena.Handle<Node> -> i64 = \\p h ->\n    let mut n = 0i64\n    ";
                for stmt in [
                    "p[poke (ref mut p)].value = 5".to_string(),
                    "p[poke (ref mut p)].value += 5".to_string(),
                    "p[poke (ref mut p)] = Node { value: 5, name: \"x\", items: [1i64] }"
                        .to_string(),
                    "(p[poke (ref mut p)].value, n) = (5, 6)".to_string(),
                ] {
                    assert_guard_err(&format!("{header}{s}{stmt}\n    n\n0"), "ref mut p");
                }
                continue;
            }
            for stmt in [
                format!("{base}[{key_use}].value = 5"),
                format!("{base}[{key_use}].value += 5"),
                format!("{base}[{key_use}] = Node {{ value: 5, name: \"x\", items: [1i64] }}"),
                format!("({base}[{key_use}].value, n) = (5, 6)"),
            ] {
                assert_guard_err(&wrap(&stmt), &needle_use);
            }
        }
    }

    // Remaining defective write forms from the ticket table, plus Step 3 sibling array element.
    for (stmt, needle) in [
        ("g[poke (ref mut g)].name += \"s\"", "ref mut g"),
        (
            "let p = ref mut g[poke (ref mut g)].value\nderef p = 5",
            "ref mut g",
        ),
        ("g[poke (ref mut g)].items[0] = 5", "ref mut g"),
        (
            "Array.write 0 5 (ref mut g[poke (ref mut g)].items)",
            "ref mut g",
        ),
        ("g[{ let q = g; g = q; h }].value = 5", "let q = g"),
        (
            "g[if Arena.len (ref g) > 100 then poke (ref mut g) else h].value = 5",
            "ref mut g",
        ),
    ] {
        let src = format!("{header}let mut g = fresh 1\nlet h = poke (ref mut g)\n{stmt}\n0");
        assert_guard_err(&src, needle);
    }

    // Step 3: key exclusively borrows another element of the same array.
    let sibling = format!(
        "{header}let mut xs = [fresh 1, fresh 2]\n\
         let h = poke (ref mut xs[1])\n\
         xs[1][{{ let _ = poke (ref mut xs[0]); h }}].value = 5\n\
         0"
    );
    assert_guard_err(&sibling, "ref mut xs[0]");

    // Accepted forms: postfix `@[g]`, direct `Arena.at_mut`, and mutating a sibling record field.
    emits_2028(&format!(
        "{header}let mut g = fresh 1\n\
         (poke (ref mut g))@[g].value = 5\n\
         (deref (Arena.at_mut (poke (ref mut g)) (ref mut g))).value = 7\n\
         let mut r = Holder {{ arena: g, tag: 0 }}\n\
         let h = poke (ref mut r.arena)\n\
         r.arena[{{ r.tag += 1; h }}].value = 20\n\
         let mut p = ref mut r\n\
         p.arena[{{ p.tag += 1; h }}].value += 1\n\
         r.arena[h].value + r.tag"
    ));
}
