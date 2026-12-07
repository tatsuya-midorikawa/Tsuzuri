use tsuzuri::syntax::Edition;
use tsuzuri::{analyze, analyze_with_edition, llvm};

fn emit(source: &str, wasm: bool) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
    assert_eq!(
        ir,
        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
    );
    ir
}

/// `emit` in the 2028 convention, in which a field of a borrowed record is written and lent like
/// a local.
fn emit_2028(source: &str, wasm: bool) -> String {
    let module = analyze_with_edition(source, Edition::E2028)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
    assert_eq!(
        ir,
        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
    );
    ir
}

fn function<'a>(ir: &'a str, name: &str) -> &'a str {
    let symbol = format!("@tz.fn.Main.{name}(");
    let start = ir.find(&symbol).unwrap_or_else(|| panic!("{symbol}\n{ir}"));
    let start = ir[..start].rfind("define internal ").unwrap();
    &ir[start..start + ir[start..].find("\n}\n").unwrap() + 3]
}

fn header<'a>(ir: &'a str, name: &str) -> &'a str {
    function(ir, name).lines().next().unwrap()
}

/// The text of the metadata node `!{id}`.
fn node<'a>(ir: &'a str, id: &str) -> &'a str {
    let definition = format!("\n!{id} = ");
    let start = ir.find(&definition).unwrap_or_else(|| panic!("!{id}")) + definition.len();
    ir[start..].lines().next().unwrap()
}

/// The names of the scopes in the list `!{id}` (`argument 2`, `argument 2 field 1`, PR16).
fn scope_list(ir: &str, id: &str) -> Vec<String> {
    node(ir, id)
        .trim_start_matches("!{")
        .trim_end_matches('}')
        .split(", ")
        .map(|scope| {
            let scope = node(ir, scope.trim_start_matches('!'));
            scope.rsplit('"').nth(1).unwrap().to_owned()
        })
        .collect()
}

/// The scopes that `name` declares, in order.
fn scope_names(ir: &str, name: &str) -> Vec<String> {
    function(ir, name)
        .split("noalias.scope.decl(metadata !")
        .skip(1)
        .flat_map(|rest| scope_list(ir, rest.split(')').next().unwrap()))
        .collect()
}

/// The scope of an annotated access or call and the scopes that it does not alias.
fn scopes_of(ir: &str, line: &str) -> (Vec<String>, Vec<String>) {
    let list = |key: &str| {
        line.split(key).nth(1).map_or_else(Vec::new, |rest| {
            scope_list(
                ir,
                rest.split(|c: char| !c.is_ascii_digit()).next().unwrap(),
            )
        })
    };
    (list("!alias.scope !"), list("!noalias !"))
}

#[test]
fn pointer_attributes_and_portable_layout_bounds() {
    let source = r#"
record Pair<'a> { flag: bool, value: 'a }
record Empty { }
record Cleanup { value: i64 }
instance Drop<Cleanup> { fn drop value = () }
union Chain = End | Link of (i64 * Chain)
union Color = Red | Green | Blue
union Shape = Circle of f64 | Rect of f64 * f64 | Blank
union Huge = Big of i128 | Little of i8 | Missing
union Lane8 = Eight of f32x8 | Byte of i8 | Absent8
def shared :: ref i64 -> i64 = \value -> deref value
def change :: ref mut i64 -> i64 -> unit = \value next -> deref value = next
def pair :: ref Pair<i128> -> i128 = \value -> value.value
def nested :: ref (ref i64) -> i64 = \value -> deref (deref value)
def zero :: ref [i64; 0] -> i64 = \value -> value.length
def empty :: ref Empty -> i64 = \value -> 0
def wide :: ref f64x4 -> i64 = \value -> 0
def cleanup :: ref Cleanup -> i64 = \value -> value.value
def chain :: ref Chain -> i64 = \value -> 0
def color :: ref Color -> i64 = \value -> 0
def shape :: ref Shape -> i64 = \value -> 0
def maybe_text :: ref Maybe<string> -> i64 = \value -> 0
def huge :: ref Huge -> i64 = \value -> 0
def lanes :: ref Lane8 -> i64 = \value -> 0
def dyn_pointer :: ref dyn Display -> i64 = \value -> 0
def function_pointer :: ref (i64 -> i64) -> i64 = \value -> 0
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        assert!(header(&ir, "shared").contains(
            "ptr noalias nocapture noundef nonnull readonly align 8 dereferenceable(8) %arg0"
        ));
        assert!(
            header(&ir, "change")
                .contains("ptr noalias nocapture noundef nonnull align 8 dereferenceable(8) %arg0")
        );
        assert!(header(&ir, "pair").contains("align 8 dereferenceable(24)"));
        assert!(!header(&ir, "nested").contains("noalias"));
        assert!(header(&ir, "nested").contains("align 4 dereferenceable(4)"));
        assert!(header(&ir, "zero").contains("(ptr %arg0)"));
        assert!(header(&ir, "empty").contains("(ptr %arg0)"));
        assert!(header(&ir, "wide").contains("align 8 dereferenceable(32)"));
        assert!(header(&ir, "cleanup").contains("align 8 dereferenceable(16)"));
        assert!(header(&ir, "chain").contains("align 4 dereferenceable(4)"));
        // A union is a tag of its own width and a payload area at the largest payload alignment
        // (PM01); an `i128` payload only guarantees the 8-byte alignment of older LLVM. An option of
        // a string has no tag: it is the 16-byte string.
        assert!(header(&ir, "color").contains("align 1 dereferenceable(1)"));
        assert!(header(&ir, "shape").contains("align 8 dereferenceable(24)"));
        assert!(header(&ir, "maybe_text").contains("align 8 dereferenceable(16)"));
        assert!(header(&ir, "huge").contains("align 8 dereferenceable(24)"));
        assert!(header(&ir, "lanes").contains("align 8 dereferenceable(40)"));
        assert!(header(&ir, "dyn_pointer").contains("align 4 dereferenceable(8)"));
        assert!(header(&ir, "function_pointer").contains("align 4 dereferenceable(8)"));
    }
}

#[test]
fn returned_and_stored_loans_and_callbacks_do_not_get_nocapture() {
    let source = r#"
record View {r} { value: ref {r} i64 }
def identity :: ref i64 -> ref i64 = \value -> value
def view {r} :: ref {r} i64 -> View {r} = \value -> View { value: value }
def store {r s} :: ref {r} i64 -> ref mut {s} View {r} -> unit =
    \value target -> deref target = View { value: value }
def callback :: (ref i64 -> i64) -> ref i64 -> i64 = \f value -> f value
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        for name in ["identity", "view", "store", "callback"] {
            assert!(!header(&ir, name).contains("nocapture"), "{name}");
        }
        assert!(!function(&ir, "callback").contains("!alias.scope"));
        assert!(!header(&ir, "store").contains("memory("));
        // A pointer-containing value is not unique merely because its descriptor slot is unique.
        assert!(
            header(&ir, "store").contains("ptr noundef nonnull align 4 dereferenceable(4) %arg1")
        );
    }
}

#[test]
fn interior_mutable_and_hidden_state_are_not_readonly_or_shared_noalias() {
    let source = r#"
record Nested { cells: [Atomic<i64>] }
def atomic :: ref Atomic<i64> -> i64 = \value -> Atomic.load value
def nested :: ref Nested -> i64 = \value -> Atomic.load (ref value.cells[0])
def mutex :: ref Mutex<i64> -> i64 = \value -> Mutex.with_lock value (\inner -> deref inner)
def counted :: ref Arc<i64> -> i64 = \value -> Arc.strong_count value
def closure :: ref (i64 -> i64) -> i64 = \value -> (deref value) 1
def channel :: ref DataChannel.Sender<i64> -> i64 = \value -> { let sent = DataChannel.send value 1; 1 }
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        for name in ["atomic", "nested", "mutex", "counted", "closure", "channel"] {
            let header = header(&ir, name);
            assert!(header.contains("noundef nonnull"), "{header}");
            assert!(!header.contains("readonly"), "{header}");
            assert!(!header.contains("noalias"), "{header}");
            assert!(!header.contains("memory("), "{header}");
            assert!(!function(&ir, name).contains("!tbaa"), "{name}");
        }
    }
}

#[test]
fn descriptor_abi_scopes_and_scalar_tbaa_are_proven_together() {
    let source = r#"
def update :: ref mut [i64..] -> ref [i64] -> i64 -> unit =
    \output input index -> Array.write index input[index] output
def same :: ref [i64] -> ref [i64] -> i64 = \left right -> left[0] + right[0]
def bytes :: ref mut [ubyte..] -> ref [ubyte] -> unit =
    \output input -> Array.write 0 input[0] output
def different :: ref mut i64 -> ref f64 -> unit = \output input -> deref output = (deref input) as i64
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        assert!(
            header(&ir, "update").contains("(%tz.array %arg0, %tz.array %arg1, i64 noundef %arg2)")
        );
        let update = function(&ir, "update");
        assert!(update.contains("!alias.scope"));
        assert!(update.contains("!noalias"));
        assert!(update.contains("!tbaa"));
        assert!(update.contains("@llvm.experimental.noalias.scope.decl"));
        assert!(update.lines().any(|line| line.contains("call ")
            && line.contains("Array.write")
            && line.contains("!alias.scope")
            && line.contains("!noalias")));
        assert!(!update.contains("!nonnull"));
        assert!(!header(&ir, "update").contains("memory("));
        assert!(!function(&ir, "same").contains("!noalias"));
        assert!(!function(&ir, "same").contains("!alias.scope"));
        assert!(function(&ir, "same").contains("!tbaa"));
        assert!(!function(&ir, "bytes").contains("!tbaa"));
        assert!(function(&ir, "bytes").contains("!noalias"));
        assert!(ir.contains("!\"i64\""));
        assert!(ir.contains("!\"double\""));
        assert!(!ir.contains("!\"i64u\""));
    }
}

#[test]
fn function_memory_effects_and_defined_scalars_fail_closed() {
    let source = r#"
extern def observe :: i64 -> i64
def add :: i64 -> i64 -> i64 = \a b -> a + b
def read :: ref i64 -> i64 = \value -> deref value
def write :: ref mut i64 -> i64 -> unit = \value next -> deref value = next
def exchange :: ref mut i64 -> i64 -> i64 =
    \value next -> { let old = deref value; deref value = next; old }
def divide :: i64 -> i64 -> i64 = \a b -> a / b
def host :: i64 -> i64 = \value -> observe value
def allocated :: i64 -> [i64] = \count -> new [i64](count, \index -> index)
def union_result :: bool -> Maybe<i64> = \flag -> if flag then Maybe.Some 1 else Maybe.None
def rec self :: i64 -> i64 -> i64 = \n total ->
    if n == 0 then total else self (n - 1) (total + n)
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        assert!(header(&ir, "add").starts_with("define internal noundef i64"));
        assert!(header(&ir, "add").contains("i64 noundef %arg0"));
        assert!(header(&ir, "add").contains("memory(none)"));
        assert!(header(&ir, "read").contains("memory(argmem: read)"));
        assert!(header(&ir, "write").contains("memory(argmem: write)"));
        assert!(header(&ir, "exchange").contains("memory(argmem: readwrite)"));
        assert!(!header(&ir, "divide").starts_with("define internal noundef"));
        assert!(!header(&ir, "host").contains("memory("));
        assert!(!header(&ir, "allocated").contains("memory("));
        assert!(function(&ir, "allocated").contains("call nonnull ptr @tz.alloc"));
        assert!(!header(&ir, "union_result").starts_with("define internal noundef"));
        assert!(!header(&ir, "self").contains("memory("));
        assert!(function(&ir, "self").contains("phi i64"));
        assert!(!function(&ir, "self").contains("!alias.scope"));
    }
}

#[test]
fn traps_and_unproven_termination_are_not_memory_free() {
    let source = r#"
def step :: i64 -> unit = \amount -> for _ in 1 .. amount .. 2 do ()
def assertion :: bool -> unit = \condition -> assert condition
def never :: unit -> unit = \unused -> unreachable ()
def checked :: i64 -> unit = \value -> { let result = @checked (value + 1); () }
def looping :: unit -> unit = \unused -> while true do ()
def conditional :: bool -> unit = \condition -> if condition then assert false else ()
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        for name in [
            "step",
            "assertion",
            "never",
            "checked",
            "looping",
            "conditional",
        ] {
            assert!(
                !header(&ir, name).contains("memory("),
                "{}",
                header(&ir, name)
            );
        }
        assert!(function(&ir, "step").contains("@llvm.trap"));
        assert!(function(&ir, "checked").contains("@llvm.trap"));
        assert!(function(&ir, "looping").contains("br label"));
    }
}

#[test]
fn public_wrappers_do_not_acquire_internal_facts() {
    let source = r#"
export def sum :: ref [i64] -> i64 = \values -> if values.length == 0 then 0 else values[0]
export def next :: i64 -> i64 = \value -> value + 1
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        for name in ["sum", "next"] {
            let wrapper = ir
                .lines()
                .find(|line| line.starts_with("define ") && line.contains(&format!("@tz_{name}(")))
                .unwrap();
            for fact in [
                "noalias",
                "nocapture",
                "nonnull",
                "noundef",
                "readonly",
                "memory(",
            ] {
                assert!(!wrapper.contains(fact), "{wrapper}");
            }
        }
    }
}

#[test]
fn overlapping_union_payloads_and_scalar_spill_reloads() {
    let source = r#"
union Mixed = Word of i64 | Real of f64
def mixed :: ref Mixed -> i64 = \value -> match value with
    | Mixed.Word number -> number
    | Mixed.Real number -> number as i64
def scalar :: ref i64 -> i64 = \value -> deref value
def kept :: ref i64 -> i64 = \value ->
    let mut slot = value
    deref slot
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        assert!(!function(&ir, "mixed").contains("!tbaa"));
        assert!(!function(&ir, "mixed").contains("!alias.scope"));
        // The parameter is a value (PB16): the read goes through it, with no reload.
        assert!(!function(&ir, "scalar").contains("load ptr"));
        assert!(function(&ir, "scalar").contains("!tbaa"));
        // A reference that is spilled to a private slot keeps its facts when it is reloaded.
        assert!(function(&ir, "kept").contains("!nonnull"));
        assert!(function(&ir, "kept").contains("!tbaa"));
    }
}

#[test]
fn captured_workers_and_tzroutine_bodies_keep_their_existing_contracts() {
    let module = analyze(
        "def make :: ref i64 -> bool -> (unit -> i64) = \\value flag -> \
         if flag then \\unused -> deref value else \\unused -> deref value\n\
             def work :: i64 -> unit = \\value -> tzroutine { let _next = value + 1 }\n",
    )
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        let mut excluded = 0;
        for header in ir.lines().filter(|line| {
            line.starts_with("define internal ")
                && (line.contains("@tz.fn.$lambda.") || line.contains("@tz.fn.$once."))
        }) {
            excluded += 1;
            for fact in [
                "noalias",
                "nocapture",
                "nonnull",
                "noundef",
                "readonly",
                "memory(",
            ] {
                assert!(!header.contains(fact), "{header}");
            }
        }
        assert!(excluded >= 2);
        assert!(ir.contains("@tz.fn.$lambda."));
        assert!(ir.contains("@tz.fn.$once."));
    }
}

#[test]
fn record_slots_and_kept_array_fields_get_disjoint_scopes() {
    // PR16: the kernel of the ticket. The storage of the borrowed record and the buffer of each of
    // its arrays that only element writes change are regions of their own, disjoint from each
    // other and from the slices.
    let source = r#"
record State { tab: [i16u], freqs1: [i32u], freqs2: [i32u] }

def compress :: ref [ubyte] -> ref mut [ubyte..] -> ref mut State -> i64
fn compress input out st =
    let mut written = 0i64
    for index in 0i64 ..= (input.length - 1) do
        let byte = input[index]
        let slot = (byte as i64) & 255
        let previous = st.tab[slot]
        Array.write slot (previous + 1i16u) st.tab
        st.freqs1[slot] = st.freqs1[slot] + 1i32u
        st.freqs2[(previous as i64) & 255] = st.freqs2[(previous as i64) & 255] + 1i32u
        Array.write written (byte ^ 0x5Ai8u) out
        written = written + 1
    written

def shared :: ref mut [ubyte..] -> ref State -> unit
fn shared out st = Array.write 0 (st.tab[0] as ubyte) out
"#;
    for wasm in [false, true] {
        let ir = emit_2028(source, wasm);
        let names = scope_names(&ir, "compress");
        assert_eq!(
            names,
            [
                "argument 0",
                "argument 1",
                "argument 2",
                "argument 2 field 0",
                "argument 2 field 1",
                "argument 2 field 2"
            ]
        );
        assert!(header(&ir, "compress").contains("ptr noalias nocapture noundef nonnull"));
        let compress = function(&ir, "compress");
        let slots: Vec<_> = compress
            .lines()
            .filter(|line| {
                line.contains(
                    "= getelementptr inbounds %tz.record.Main.State, ptr %p2, i32 0, i32 ",
                )
            })
            .map(|line| line.trim().split(' ').next().unwrap())
            .collect();
        let (mut descriptors, mut elements, mut calls) = (0, 0, 0);
        for line in compress.lines() {
            let (own, others) = scopes_of(&ir, line);
            if own.is_empty() {
                continue;
            }
            // `input` is the only shared root, so every access excludes all the other regions.
            assert_eq!(own.len(), 1, "{line}");
            let mut expected: Vec<_> = names.iter().filter(|name| **name != own[0]).collect();
            expected.sort();
            let mut others: Vec<_> = others.iter().collect();
            others.sort();
            assert_eq!(others, expected, "{line}");
            if slots
                .iter()
                .any(|slot| line.contains(&format!("load %tz.array, ptr {slot}")))
            {
                assert_eq!(own, ["argument 2"], "{line}");
                assert!(!line.contains("!tbaa"), "{line}");
                descriptors += 1;
            }
            if own[0].contains(" field ") && (line.contains("load i") || line.contains("store i")) {
                assert!(line.contains("!tbaa"), "{line}");
                elements += 1;
            }
            if line.contains("Array.write") {
                calls += 1;
            }
        }
        // Each descriptor read and each element access of the three fields, and both writes.
        assert_eq!(
            descriptors,
            compress
                .lines()
                .filter(|line| slots
                    .iter()
                    .any(|slot| line.contains(&format!("load %tz.array, ptr {slot}"))))
                .count()
        );
        assert!(descriptors >= 3 && elements >= 5, "{compress}");
        assert_eq!(calls, 2, "{compress}");
        // A shared record and its arrays exclude only the exclusive slice.
        assert_eq!(
            scope_names(&ir, "shared"),
            ["argument 0", "argument 1", "argument 1 field 0"]
        );
        for line in function(&ir, "shared").lines() {
            let (own, others) = scopes_of(&ir, line);
            if own.iter().any(|name| name.starts_with("argument 1")) {
                assert_eq!(others, ["argument 0"], "{line}");
            }
        }
    }
}

#[test]
fn record_scopes_need_an_isolated_record_and_arrays_that_stay() {
    // PR16: no scope for a record that may share or borrow memory, and none for the buffer of an
    // array that the function may replace: by an assignment to the field, by lending the field or
    // the record to a callee that may assign it, or by a store anywhere else in the record.
    let source = r#"
record Counted { values: Rc<[i64]>, total: i64 }
record Atomically { values: Arc<[i64]>, total: i64 }
record Viewed {r} { values: ref {r} [i64], total: i64 }
record Called { step: i64 -> i64, values: [i64] }
record Celled { cell: Atomic<i64>, values: [i64] }
record Inner { level: i64, extra: [i64] }
record State { tab: [i16u], freqs: [i32u], count: i64, inner: Inner, fixed: [i64; 4] }
record Wide { f0: [i64], f1: [i64], f2: [i64], f3: [i64], f4: [i64], f5: [i64], f6: [i64], f7: [i64], f8: [i64], f9: [i64], f10: [i64], f11: [i64], f12: [i64], f13: [i64], f14: [i64], f15: [i64], f16: [i64], f17: [i64] }
def counted :: ref [ubyte] -> ref mut [ubyte..] -> ref mut Counted -> unit =
    \input out c -> Array.write 0 (input[0] + (c.total as ubyte)) out
def atomically :: ref [ubyte] -> ref mut [ubyte..] -> ref mut Atomically -> unit =
    \input out c -> Array.write 0 (input[0] + (c.total as ubyte)) out
def viewed {r} :: ref [ubyte] -> ref mut [ubyte..] -> ref mut Viewed {r} -> unit =
    \input out v -> Array.write 0 (input[0] + (v.values[0] as ubyte)) out
def called :: ref [ubyte] -> ref mut [ubyte..] -> ref mut Called -> unit =
    \input out c -> Array.write 0 (input[0] + (c.values[0] as ubyte)) out
def celled :: ref [ubyte] -> ref mut [ubyte..] -> ref Celled -> unit =
    \input out c -> Array.write 0 (input[0] + (c.values[0] as ubyte)) out
def fill :: ref mut [i16u] -> unit = \values -> deref values = new [i16u](8, \_i -> 7i16u)
def bump :: ref mut State -> unit = \st -> st.count = st.count + 1
def replaced :: ref mut [ubyte..] -> ref mut State -> unit = \out st -> {
    st.freqs[0] = st.freqs[0] + 1i32u;
    st.tab = new [i16u](4, \i -> i as i16u);
    Array.write 0 (st.tab[0] as ubyte) out
}
def lent_field :: ref mut [ubyte..] -> ref mut State -> unit = \out st -> {
    st.freqs[0] = st.freqs[0] + 1i32u;
    fill (ref mut st.tab);
    Array.write 0 (st.tab[0] as ubyte) out
}
def lent_record :: ref mut [ubyte..] -> ref mut State -> unit = \out st -> {
    st.freqs[0] = st.freqs[0] + 1i32u;
    bump (ref mut st);
    Array.write 0 (st.tab[0] as ubyte) out
}
def scalar_field :: ref mut [ubyte..] -> ref mut State -> unit = \out st -> {
    st.count = st.count + 1;
    st.freqs[0] = st.freqs[0] + 1i32u;
    Array.write 0 (st.tab[0] as ubyte) out
}
def nested_read :: ref mut [ubyte..] -> ref mut State -> unit = \out st -> {
    st.freqs[0] = st.freqs[0] + (st.inner.level as i32u) + (st.fixed[1] as i32u);
    Array.write 0 (st.tab[0] as ubyte) out
}
def nested_write :: ref mut [ubyte..] -> ref mut State -> unit = \out st -> {
    st.inner.level = 3;
    st.freqs[0] = st.freqs[0] + 1i32u;
    Array.write 0 (st.tab[0] as ubyte) out
}
def fixed_write :: ref mut [ubyte..] -> ref mut State -> unit = \out st -> {
    st.fixed[1] = 3;
    st.freqs[0] = st.freqs[0] + 1i32u;
    Array.write 0 (st.tab[0] as ubyte) out
}
def whole :: ref mut [ubyte..] -> ref mut State -> unit = \out st -> {
    Array.write 0 (st.tab[0] as ubyte) out;
    deref st = State { tab: [], freqs: [], count: 0, inner: Inner { level: 0, extra: [] }, fixed: [0, 0, 0, 0] }
}
def shared_only :: ref [ubyte] -> ref State -> i64 = \input st -> (input[0] as i64) + (st.freqs[0] as i64)
def wide :: ref mut [i64..] -> ref Wide -> unit = \out w ->
    Array.write 0 (w.f0[0] + w.f1[0] + w.f2[0] + w.f3[0] + w.f4[0] + w.f5[0] + w.f6[0] + w.f7[0] + w.f8[0] + w.f9[0] + w.f10[0] + w.f11[0] + w.f12[0] + w.f13[0] + w.f14[0] + w.f15[0] + w.f16[0] + w.f17[0]) out
"#;
    // `tab` is field 0 and `freqs` field 1 of `State`; the out slice is argument 0 or 1.
    let kept = [
        "argument 0",
        "argument 1",
        "argument 1 field 0",
        "argument 1 field 1",
    ];
    for wasm in [false, true] {
        let ir = emit_2028(source, wasm);
        assert!(ir.contains("%tz.record.Main.State = type { %tz.array, %tz.array, i64,"));
        for (name, expected) in [
            // Shared or hidden state anywhere in a parameter keeps the function without scopes.
            ("counted", &[][..]),
            ("atomically", &[]),
            ("called", &[]),
            ("celled", &[]),
            // A record that holds a borrow is no root; the slices keep theirs.
            ("viewed", &kept[..2]),
            (
                "replaced",
                &["argument 0", "argument 1", "argument 1 field 1"],
            ),
            (
                "lent_field",
                &["argument 0", "argument 1", "argument 1 field 1"],
            ),
            ("lent_record", &kept[..2]),
            ("scalar_field", &kept),
            ("nested_read", &kept),
            ("nested_write", &kept[..2]),
            ("fixed_write", &kept[..2]),
            ("whole", &kept[..2]),
            // Two shared roots need no scope.
            ("shared_only", &[]),
        ] {
            assert_eq!(scope_names(&ir, name), expected, "{name}");
        }
        for name in ["counted", "atomically", "called", "celled", "shared_only"] {
            assert!(!function(&ir, name).contains("!alias.scope"), "{name}");
        }
        // At most 16 arrays of one function get a scope: the first fields.
        let wide = scope_names(&ir, "wide");
        assert_eq!(wide.len(), 2 + 16, "{wide:?}");
        assert_eq!(wide[2], "argument 1 field 0");
        assert_eq!(wide[17], "argument 1 field 15");
    }
}

#[test]
fn large_frozen_copy_arguments_promote_to_readonly_nocapture_pointers() {
    let source = r#"
record R32 { a: i64, b: i64, c: i64, d: i64 }
record Limits { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }
record HasString { text: string, a: i64, b: i64, c: i64, d: i64 }
record HasAtomic { cell: Atomic<i64>, a: i64, b: i64, c: i64, d: i64 }
record HasLoan {r} { ptr: ref {r} i64, a: i64, b: i64, c: i64, d: i64 }

def small_rec :: R32 -> i64 = \x -> x.a + x.d
def small_tup :: (i64 * i64 * i64 * i64) -> i64 = \x -> match x with | (a, _, _, d) -> a + d
def small_arr :: [i64; 4] -> i64 = \x -> x[0] + x[3]

def big_rec :: Limits -> i64 = \x -> x.a + x.f
def big_tup :: (i64 * i64 * i64 * i64 * i64) -> i64 = \x -> match x with | (a, _, _, _, e) -> a + e
def big_arr :: [i64; 5] -> i64 = \x -> x[0] + x[4]
def big_bytes :: [ubyte; 33] -> ubyte = \x -> x[0] + x[32]

def noncopy_rec :: HasString -> i64 = \x -> x.a + x.text.length
def atomic_rec :: HasAtomic -> i64 = \x -> x.a + Atomic.load (ref x.cell)
def loan_rec {r} :: HasLoan {r} -> i64 = \x -> deref x.ptr + x.a

def call_big :: i64
fn call_big =
    let lim = Limits { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6 }
    big_rec lim
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        // <= 32B Copy aggregates stay by-value.
        assert!(
            !header(&ir, "small_rec").contains("ptr "),
            "{}",
            header(&ir, "small_rec")
        );
        assert!(
            !header(&ir, "small_tup").contains("ptr "),
            "{}",
            header(&ir, "small_tup")
        );
        assert!(
            !header(&ir, "small_arr").contains("ptr "),
            "{}",
            header(&ir, "small_arr")
        );

        // > 32B frozen Copy records, tuples, and fixed arrays promote to readonly nocapture ptr.
        assert!(
            header(&ir, "big_rec").contains(
                "ptr readonly nocapture noundef nonnull align 8 dereferenceable(48) %arg0"
            ),
            "{}",
            header(&ir, "big_rec")
        );
        assert!(
            header(&ir, "big_rec").contains("memory(argmem: read)"),
            "{}",
            header(&ir, "big_rec")
        );
        assert!(
            header(&ir, "big_tup").contains(
                "ptr readonly nocapture noundef nonnull align 8 dereferenceable(40) %arg0"
            ),
            "{}",
            header(&ir, "big_tup")
        );
        assert!(
            header(&ir, "big_arr").contains(
                "ptr readonly nocapture noundef nonnull align 8 dereferenceable(40) %arg0"
            ),
            "{}",
            header(&ir, "big_arr")
        );
        assert!(
            header(&ir, "big_bytes").contains(
                "ptr readonly nocapture noundef nonnull align 1 dereferenceable(33) %arg0"
            ),
            "{}",
            header(&ir, "big_bytes")
        );

        // Non-Copy, interior-mutable, and loan-carrying records are NOT promoted.
        assert!(
            !header(&ir, "noncopy_rec").contains("dereferenceable("),
            "{}",
            header(&ir, "noncopy_rec")
        );
        assert!(
            !header(&ir, "atomic_rec").contains("dereferenceable("),
            "{}",
            header(&ir, "atomic_rec")
        );
        assert!(
            !header(&ir, "loan_rec").contains("dereferenceable("),
            "{}",
            header(&ir, "loan_rec")
        );

        // Caller passes stack slot pointer directly with no whole-struct reload or copy.
        let caller = function(&ir, "call_big");
        assert!(
            caller.contains("call i64 @tz.fn.Main.big_rec(ptr %"),
            "{caller}"
        );
        assert!(
            !caller.contains("load %\"tz.record.Main.Limits\""),
            "caller should not reload the promoted record before calling:\n{caller}"
        );
        // Callee reads fields directly through `%p0` without an alloca copy.
        let callee = function(&ir, "big_rec");
        assert!(
            !callee.contains("alloca %\"tz.record.Main.Limits\""),
            "callee should not allocate a local copy for an immutable promoted param:\n{callee}"
        );
    }
}

#[test]
fn promoted_byval_preserves_evaluation_order_aliasing_closures_and_tail_calls() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
record Big { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }

def make_big :: i64 -> Big
fn make_big base =
    Big { a: base, b: base + 1, c: base + 2, d: base + 3, e: base + 4, f: base + 5 }

def sum_big :: Big -> i64
fn sum_big x = x.a + x.b + x.c + x.d + x.e + x.f

def take_two :: Big -> i64 -> i64
fn take_two x extra = x.a * 100 + x.f + extra

def mutate_and_read :: Big -> ref mut Big -> i64
fn mutate_and_read snapshot target =
    deref target = make_big 900
    snapshot.a * 1000 + target.a

def add_two :: Big -> Big -> i64
fn add_two x y = x.a + y.f

def consume_arr :: [Big] -> i64
fn consume_arr xs = xs.length

def apply_fn :: (Big -> i64) -> Big -> i64
fn apply_fn f x = f x

def rec self_const :: Big -> i64 -> i64 -> i64
fn rec self_const cfg n acc =
    if n == 0 then acc + cfg.f
    else self_const cfg (n - 1) (acc + cfg.a)

def rec self_swap :: Big -> Big -> i64 -> i64
fn rec self_swap x y n =
    if n == 0 then x.a * 10 + y.a
    else self_swap y x (n - 1)

def rec self_update :: Big -> i64 -> i64
fn rec self_update cur n =
    if n == 0 then cur.a
    else self_update ({ cur with a: cur.a + 1 }) (n - 1)

def rec even_fwd :: Big -> i64 -> i64
fn rec even_fwd cfg n =
    if n == 0 then cfg.a
    else odd_fwd cfg (n - 1)

def rec odd_fwd :: Big -> i64 -> i64
fn rec odd_fwd cfg n =
    if n == 0 then cfg.f
    else even_fwd cfg (n - 1)

def rec even_local :: Big -> i64 -> i64
fn rec even_local cur n =
    if n == 0 then cur.a
    else
        let next = { cur with a: cur.a + 1 }
        odd_local next (n - 1)

def rec odd_local :: Big -> i64 -> i64
fn rec odd_local cur n =
    if n == 0 then cur.a
    else
        let next = { cur with a: cur.a + 2 }
        even_local next (n - 1)

test "evaluation order, aliasing, heap UAF guard, closures, and tail calls" =
    // 1. Later argument mutates `mut x` after argument 0 snapshots it.
    let mut x = make_big 1
    let r1 = take_two x ({ x = make_big 99; 7 })
    Test.is_true (r1 == 113 && x.a == 99)

    // 2. Passing `mut x` by value alongside `ref mut x` preserves snapshot isolation.
    let mut y = make_big 5
    let r2 = mutate_and_read y (ref mut y)
    Test.is_true (r2 == 5900 && y.a == 900)

    // 3. Reading `arr[0]` before a later argument consumes and frees `arr`.
    let arr = [make_big 3, make_big 4]
    let r3 = take_two arr[0] (consume_arr arr)
    Test.is_true (r3 == 310)

    // 4. Dual immutable alias (`add_two a a`) is sound.
    let a = make_big 10
    Test.is_true (add_two a a == 25)

    // 5. Partial application, closure adapter, and higher-order call.
    let partial = add_two a
    let b = make_big 20
    Test.is_true (partial b == 35)
    Test.is_true (apply_fn sum_big a == 75)
    let known = \r -> sum_big r + 1
    Test.is_true (known a == 76)

    // 6. Self tail recursion: unchanged config, swap, and update.
    Test.is_true (self_const a 100 0 == 1015)
    Test.is_true (self_swap a b 5 == 210)
    Test.is_true (self_swap a b 6 == 120)
    Test.is_true (self_update a 20 == 30)

    // 7. Mutual tail recursion: forwarding param (musttail) and local update (UAR-safe).
    Test.is_true (even_fwd a 100 == 10)
    Test.is_true (even_fwd a 101 == 15)
    Test.is_true (even_local a 10 == 25)
    Test.is_true (even_local a 11 == 26)
"#;
    let module = analyze(source).unwrap();
    let ir = emit(source, false);
    // Forwarding caller-owned promoted parameter keeps `musttail`.
    assert!(
        function(&ir, "even_fwd").contains("musttail call i64 @tz.fn.Main.odd_fwd(ptr %p0,"),
        "{}",
        function(&ir, "even_fwd")
    );
    // Passing a local `Big` record to a mutual partner must NOT emit `musttail` (prevents UAR).
    assert!(
        !function(&ir, "even_local").contains("musttail call"),
        "{}",
        function(&ir, "even_local")
    );
    assert!(
        !function(&ir, "odd_local").contains("musttail call"),
        "{}",
        function(&ir, "odd_local")
    );
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0]
            );
        }
    }
}

#[test]
fn promoted_byval_pb07_split_compilation_matches_across_units() {
    let sources = &[
        (
            "Helper.tz",
            "record Limits { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }\n\
             def score :: Limits -> [i64; 16] -> i64\n\
             fn score lim arr = lim.a + lim.f + arr[0] + arr[15]\n",
        ),
        (
            "Main.tz",
            "def run :: i64\n\
             fn run =\n\
                 let lim = Helper.Limits { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6 }\n\
                 let arr: [i64; 16] = FixedArray.init (\\i -> i * 2)\n\
                 Helper.score lim arr\n",
        ),
    ];
    let module = tsuzuri::analyze_modules(sources).unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    let units = llvm::split::split(&llvm::split::SplitInput {
        ir: &ir,
        modules: &["Helper", "Main"],
    })
    .unwrap();
    let helper_unit = units.iter().find(|u| u.name == "m.Helper").unwrap();
    let main_unit = units.iter().find(|u| u.name == "m.Main").unwrap();
    assert!(
        helper_unit.text.contains(
            "define hidden i64 @tz.fn.Helper.score(ptr readonly nocapture noundef nonnull align 8 dereferenceable(48) %arg0, ptr readonly nocapture noundef nonnull align 8 dereferenceable(128) %arg1)"
        ),
        "{}",
        helper_unit.text
    );
    assert!(
        main_unit.text.contains(
            "declare hidden i64 @tz.fn.Helper.score(ptr readonly nocapture noundef nonnull align 8 dereferenceable(48), ptr readonly nocapture noundef nonnull align 8 dereferenceable(128))"
        ),
        "{}",
        main_unit.text
    );
}
