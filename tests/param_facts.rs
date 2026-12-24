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
record SliceBox {r} { buf: ref mut {r} [(i64 -> i64)..] }
def identity :: ref i64 -> ref i64 = \value -> value
def view {r} :: ref {r} i64 -> View {r} = \value -> View { value: value }
def store {r s} :: ref {r} i64 -> ref mut {s} View {r} -> unit =
    \value target -> deref target = View { value: value }
def callback :: (ref i64 -> i64) -> ref i64 -> i64 = \f value -> f value
def slice_ref :: ref i64 -> ref mut [ref i64..] -> unit =
    \value slots -> Array.write 0 value slots
def slice_fn :: ref i64 -> ref mut [(i64 -> i64)..] -> unit =
    \value table -> Array.write 0 (\x -> x + deref value) table
def maybe_slice :: ref i64 -> Maybe<ref mut [ref i64..]> -> unit =
    \value slots ->
        match slots with
        | Some target -> Array.write 0 value target
        | None -> ()
def record_slice {r} :: ref i64 -> SliceBox {r} -> unit =
    \value box -> Array.write 0 (\x -> x + deref value) box.buf
def slice_plain :: ref i64 -> ref mut [i64..] -> unit =
    \value xs -> Array.write 0 (deref value) xs
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        for name in [
            "identity",
            "view",
            "store",
            "callback",
            "slice_ref",
            "slice_fn",
            "maybe_slice",
            "record_slice",
        ] {
            assert!(!header(&ir, name).contains("nocapture"), "{name}");
        }
        assert!(
            header(&ir, "slice_plain").contains(
                "ptr noalias nocapture noundef nonnull readonly align 8 dereferenceable(8)"
            ),
            "{}",
            header(&ir, "slice_plain")
        );
        assert!(!function(&ir, "callback").contains("!alias.scope"));
        assert!(!function(&ir, "slice_fn").contains("!alias.scope"));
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
        assert!(header(&ir, "add").starts_with("define internal fastcc noundef i64"));
        assert!(header(&ir, "add").contains("i64 noundef %arg0"));
        assert!(header(&ir, "add").contains("memory(none)"));
        assert!(header(&ir, "read").contains("memory(argmem: read)"));
        assert!(header(&ir, "write").contains("memory(argmem: write)"));
        assert!(header(&ir, "exchange").contains("memory(argmem: readwrite)"));
        assert!(!header(&ir, "divide").starts_with("define internal fastcc noundef"));
        assert!(!header(&ir, "host").contains("memory("));
        assert!(!header(&ir, "allocated").contains("memory("));
        assert!(function(&ir, "allocated").contains("call nonnull ptr @tz.alloc"));
        assert!(!header(&ir, "union_result").starts_with("define internal fastcc noundef"));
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
        let mut lambdas = 0;
        let mut onces = 0;
        for header in ir.lines().filter(|line| {
            line.starts_with("define internal ")
                && (line.contains("@tz.fn.$lambda.") || line.contains("@tz.fn.$once."))
        }) {
            if header.contains("@tz.fn.$lambda.") {
                lambdas += 1;
                // PR69 Phase 3 (D7): capturing lambdas now receive parameter and memory facts.
                assert!(header.contains("readonly"), "{header}");
                assert!(header.contains("noundef"), "{header}");
            } else {
                onces += 1;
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
        }
        assert!(lambdas >= 1);
        assert!(onces >= 1);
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
                    "= getelementptr inbounds %tz.record.Main.State, ptr %arg2, i32 0, i32 ",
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
            caller.contains("call fastcc i64 @tz.fn.Main.big_rec(ptr %"),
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
    // Forwarding caller-owned promoted parameter keeps `readonly nocapture` and `musttail`.
    let even_fwd_header = ir
        .lines()
        .find(|line| line.starts_with("define ") && line.contains("@tz.fn.Main.even_fwd("))
        .unwrap();
    assert!(
        even_fwd_header.contains("readonly nocapture"),
        "{even_fwd_header}"
    );
    assert!(
        function(&ir, "even_fwd")
            .contains("musttail call fastcc i64 @tz.fn.Main.odd_fwd(ptr %arg0,"),
        "{}",
        function(&ir, "even_fwd")
    );
    // GA59: updating a large `Copy` record in mutual recursion drops `readonly nocapture`,
    // stores the new value into `ptr %arg0`, and emits `musttail`.
    for (name, callee) in [("even_local", "odd_local"), ("odd_local", "even_local")] {
        let def_marker = format!("@tz.fn.Main.{name}(");
        let start = ir
            .lines()
            .scan(0usize, |offset, line| {
                let start = *offset;
                *offset += line.len() + 1;
                Some((start, line))
            })
            .find(|(_, line)| line.starts_with("define ") && line.contains(&def_marker))
            .map(|(start, _)| start)
            .unwrap();
        let body = &ir[start..start + ir[start..].find("\n}\n").unwrap() + 3];
        let header = body.lines().next().unwrap();
        assert!(header.contains("ptr noalias noundef nonnull"), "{header}");
        assert!(!header.contains("readonly"), "{header}");
        assert!(
            body.contains("store %tz.record.Main.Big ") && body.contains(", ptr %arg0"),
            "{body}"
        );
        assert!(
            body.contains(&format!(
                "musttail call fastcc i64 @tz.fn.Main.{callee}(ptr %arg0,"
            )),
            "{body}"
        );
    }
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
            "define hidden fastcc i64 @tz.fn.Helper.score(ptr readonly nocapture noundef nonnull align 8 dereferenceable(48) %arg0, ptr readonly nocapture noundef nonnull align 8 dereferenceable(128) %arg1)"
        ),
        "{}",
        helper_unit.text
    );
    assert!(
        main_unit.text.contains(
            "declare hidden fastcc i64 @tz.fn.Helper.score(ptr readonly nocapture noundef nonnull align 8 dereferenceable(48), ptr readonly nocapture noundef nonnull align 8 dereferenceable(128))"
        ),
        "{}",
        main_unit.text
    );
}

#[test]
fn frozen_shared_refs_and_static_constants_emit_scoped_noalias_and_invariant_load() {
    let source = r#"
record Point { x: i64, y: i64 }
record Engine { table: [i64], tags: [ubyte], offset: i64 }
record Nested { inner: Engine, scale: i64 }
record StaticCfg { weights: [i64], bias: i64 }
record Empty { }
record Celled { cell: Atomic<i64>, table: [i64] }
record Viewed {r} { ptr: ref {r} i64, table: [i64] }
record Limits { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }
union Out = A of i64 | B of f64

const WEIGHTS: [i64] = [3, 5, 7, 11]
const CFG: StaticCfg = StaticCfg { weights: [10, 20, 30, 40], bias: 7 }

extern def host_sink :: i64 -> unit

def scan_push :: ref Engine -> ref mut Vec<i64> -> i64 -> i64 -> i64
fn scan_push eng out k n =
    let mut acc = 0i64
    for i in 0i64 ..< n do
        let v = eng.table[k] + (eng.tags[0] as i64) + eng.offset
        Vec.push_mut (v + i) out
        acc = acc + eng.table[k] + (eng.tags[0] as i64)
    acc

def cold_helper :: ref Engine -> ref mut Vec<i64> -> i64 -> unit
fn cold_helper eng out x = Vec.push_mut (eng.table[0] + x + eng.offset) out

def scan_helper :: ref Engine -> ref mut Vec<i64> -> i64 -> i64 -> i64
fn scan_helper eng out k n =
    let mut acc = 0i64
    for i in 0i64 ..< n do
        let v = eng.table[k] + eng.offset
        cold_helper eng out v
        acc = acc + eng.table[k] + eng.offset
    acc

def scan_nested :: ref Nested -> ref mut Vec<i64> -> i64 -> i64
fn scan_nested nest out n =
    let mut acc = 0i64
    for i in 0i64 ..< n do
        let v = nest.inner.table[0] * nest.scale
        Vec.push_mut (v + i) out
        acc = acc + nest.inner.table[0]
    acc

def scan_slice_vec_str :: ref [i64] -> ref [Point] -> ref Vec<i64> -> ref string -> ref utf8string -> Limits -> i64 -> i64
fn scan_slice_vec_str sl pts v s u lim n =
    let mut acc = 0i64
    for i in 0i64 ..< n do
        let x = sl[0] + pts[0].x + v[0] + s.length + ((Utf8String.as_bytes u)[0] as i64) + lim.a
        host_sink (x + i)
        acc = acc + sl[0] + pts[0].y + v[0] + s.length + ((Utf8String.as_bytes u)[0] as i64) + lim.f
    acc

def write_union_from_frozen :: ref Engine -> ref mut Out -> i64 -> unit
fn write_union_from_frozen eng out n =
    for i in 0i64 ..< n do
        deref out = Out.A (eng.table[0] + eng.offset + i)

def read_static :: i64 -> i64 -> i64
fn read_static k n =
    let mut acc = 0i64
    for i in 0i64 ..< n do
        let w = WEIGHTS[k] + (ref CFG).weights[k] + (ref CFG).bias
        host_sink (w + i)
        acc = acc + WEIGHTS[k] + (ref CFG).weights[k]
    acc

// Negative cases: mutable-only, non-frozen, loan-carrying, zero-sized, pure leaf.
def mut_scalar :: ref mut i64 -> i64 -> unit
fn mut_scalar slot x = host_sink (deref slot + x)

def mut_only :: ref mut Engine -> i64 -> unit
fn mut_only eng x = host_sink (eng.table[0] + x)

def non_frozen_atomic :: ref Celled -> i64 -> unit
fn non_frozen_atomic c x = host_sink (Atomic.load (ref c.cell) + c.table[0] + x)

def loan_carrying {r} :: ref Viewed {r} -> i64 -> unit
fn loan_carrying v x = host_sink (deref v.ptr + v.table[0] + x)

def empty_ref :: ref Empty -> i64 -> unit
fn empty_ref _e x = host_sink x

def zero_fixed :: ref [i64; 0] -> i64 -> unit
fn zero_fixed z x = host_sink (z.length + x)

def pure_leaf :: ref Engine -> i64 -> i64
fn pure_leaf eng k = eng.table[k] + eng.offset

def rec tail_even :: Limits -> i64 -> i64
fn rec tail_even cfg n =
    if n == 0 then cfg.a
    else { host_sink cfg.f; tail_odd cfg (n - 1) }

def rec tail_odd :: Limits -> i64 -> i64
fn rec tail_odd cfg n =
    if n == 0 then cfg.f
    else { host_sink cfg.a; tail_even cfg (n - 1) }
"#;
    for wasm in [false, true] {
        let ir = emit_2028(source, wasm);

        // 1. Frozen `ref Engine` across `Vec.push_mut`: record + two array fields get scopes,
        // `Vec.push_mut` carries `!noalias` for all three, and NO `!invariant.load` is emitted.
        assert_eq!(
            scope_names(&ir, "scan_push"),
            ["argument 0", "argument 0 field 0", "argument 0 field 1"]
        );
        let push_fn = function(&ir, "scan_push");
        assert!(!push_fn.contains("!invariant.load"), "{push_fn}");
        let push_call = push_fn
            .lines()
            .find(|line| line.contains("call ") && line.contains("Vec.push_mut"))
            .unwrap();
        let (_, push_noalias) = scopes_of(&ir, push_call);
        assert_eq!(
            push_noalias,
            ["argument 0", "argument 0 field 0", "argument 0 field 1"]
        );

        // 2. Passing frozen `ref Engine` to a helper retains field scopes (unlike `ref mut`).
        assert_eq!(
            scope_names(&ir, "scan_helper"),
            ["argument 0", "argument 0 field 0"]
        );
        let helper_call = function(&ir, "scan_helper")
            .lines()
            .find(|line| line.contains("call ") && line.contains("cold_helper"))
            .unwrap();
        let (_, helper_noalias) = scopes_of(&ir, helper_call);
        assert_eq!(helper_noalias, ["argument 0", "argument 0 field 0"]);

        // 3. Nested frozen record field buffer (`nest.inner.table`) gets a nested buffer scope.
        assert_eq!(
            scope_names(&ir, "scan_nested"),
            ["argument 0", "argument 0 nested buffer"]
        );

        // 4. Frozen slices (scalar & non-scalar), `ref Vec`, `ref string`, `ref utf8string` via
        // `Utf8String.as_bytes`, and PR20 promoted `Limits` all get frozen scopes across calls.
        let multi_scopes = scope_names(&ir, "scan_slice_vec_str");
        assert_eq!(
            multi_scopes,
            [
                "argument 0",
                "argument 1",
                "argument 2",
                "argument 3",
                "argument 5",
                "argument 2 buffer",
                "argument 4 buffer",
            ]
        );
        let sink_call = function(&ir, "scan_slice_vec_str")
            .lines()
            .find(|line| line.contains("call ") && line.contains("host_sink"))
            .unwrap();
        let (_, sink_noalias) = scopes_of(&ir, sink_call);
        assert_eq!(sink_noalias, multi_scopes);
        assert!(
            !function(&ir, "scan_slice_vec_str").contains("!invariant.load"),
            "{}",
            function(&ir, "scan_slice_vec_str")
        );

        // 5. Store to non-root `ref mut Out` union carries `!noalias` against frozen `Engine`.
        let union_fn = function(&ir, "write_union_from_frozen");
        assert_eq!(
            scope_names(&ir, "write_union_from_frozen"),
            ["argument 0", "argument 0 field 0"]
        );
        assert!(
            union_fn
                .lines()
                .any(|line| line.contains("store ") && line.contains("!noalias !")),
            "{union_fn}"
        );

        // 6. `@tz.static.*` constant array & record loads receive `!invariant.load !N` (`!N = !{}`).
        let static_fn = function(&ir, "read_static");
        assert!(
            static_fn.matches("!invariant.load !").count() >= 5,
            "{static_fn}"
        );
        assert!(!static_fn.contains("noalias.scope.decl"), "{static_fn}");
        let inv_id = static_fn
            .split("!invariant.load !")
            .nth(1)
            .unwrap()
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap();
        assert_eq!(node(&ir, inv_id), "!{}");

        // 7. Negative cases emit NO frozen scopes and NO `!invariant.load`.
        for name in [
            "mut_scalar",
            "non_frozen_atomic",
            "loan_carrying",
            "empty_ref",
            "zero_fixed",
            "pure_leaf",
        ] {
            let body = function(&ir, name);
            assert!(!body.contains("noalias.scope.decl"), "{name}:\n{body}");
            assert!(!body.contains("!invariant.load"), "{name}:\n{body}");
        }
        // `mut_only` keeps PR16 exclusive record/field scopes, but NEVER tags `host_sink` with
        // `!noalias` because `ref mut Engine` is mutable, not frozen.
        let mut_only_fn = function(&ir, "mut_only");
        let mut_sink = mut_only_fn
            .lines()
            .find(|line| line.contains("call ") && line.contains("host_sink"))
            .unwrap();
        assert!(!mut_sink.contains("!noalias"), "{mut_only_fn}");
        assert!(!mut_only_fn.contains("!invariant.load"), "{mut_only_fn}");

        // 8. `musttail call` never receives `!noalias` while earlier calls in the same function do.
        let tail_fn = function(&ir, "tail_even");
        let tail_sink = tail_fn
            .lines()
            .find(|line| line.contains("call ") && line.contains("host_sink"))
            .unwrap();
        assert!(tail_sink.contains("!noalias !"), "{tail_fn}");
        if !wasm {
            let musttail = tail_fn
                .lines()
                .find(|line| line.contains("musttail call "))
                .unwrap();
            assert!(!musttail.contains("!noalias"), "{tail_fn}");
        }
    }
}

#[test]
fn frozen_ref_and_static_optimizations_are_sound_across_inlining_and_mutations() {
    use tsuzuri::driver::{Backend, Target, TestOptions, run_tests};

    let source = r#"
record State { table: [i64], tags: [ubyte], offset: i64 }
record Nested { inner: State, scale: i64 }
record StaticCfg { weights: [i64], bias: i64 }
record Big { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }

const WEIGHTS: [i64] = [3, 5, 7, 11]
const CFG: StaticCfg = StaticCfg { weights: [10, 20, 30, 40], bias: 7 }

def scan_with_push :: ref State -> ref mut Vec<i64> -> i64
fn scan_with_push st out =
    let mut acc = 0i64
    for i in 0i64 ..< 16 do
        let v = st.table[0] + (st.tags[0] as i64) + st.offset
        Vec.push_mut (v + i) out
        acc = acc + st.table[0] + (st.tags[0] as i64) + st.offset
    acc

def scan_nested :: ref Nested -> ref mut Vec<i64> -> i64
fn scan_nested n out =
    let mut acc = 0i64
    for i in 0i64 ..< 8 do
        let v = n.inner.table[0] * n.scale + n.inner.offset
        Vec.push_mut (v + i) out
        acc = acc + n.inner.table[0] * n.scale
    acc

def scan_slice_and_vec :: ref [i64] -> ref Vec<i64> -> ref mut Vec<i64> -> i64
fn scan_slice_and_vec sl v out =
    let mut acc = 0i64
    for i in 0i64 ..< 8 do
        let x = sl[0] + v[0]
        Vec.push_mut (x + i) out
        acc = acc + sl[0] + v[0]
    acc

def scan_subslice :: ref [i64] -> ref mut [i64..] -> ref mut Vec<i64> -> i64
fn scan_subslice left right out =
    let mut acc = 0i64
    for i in 0i64 ..< 4 do
        let lv = left[0] + left[1]
        let prev = right[0]
        Array.write 0 (prev + lv) right
        Vec.push_mut (lv + i) out
        acc = acc + left[0] + left[1]
    acc

def scan_strings :: ref string -> ref utf8string -> ref mut Vec<i64> -> i64
fn scan_strings s u out =
    let mut acc = 0i64
    for i in 0i64 ..< 4 do
        let x = s.length + ((Utf8String.as_bytes u)[0] as i64)
        Vec.push_mut (x + i) out
        acc = acc + s.length + ((Utf8String.as_bytes u)[0] as i64)
    acc

def scan_static :: i64 -> ref mut Vec<i64> -> i64
fn scan_static k out =
    let mut acc = 0i64
    for i in 0i64 ..< 8 do
        let w = WEIGHTS[k] + (ref CFG).weights[k] + (ref CFG).bias
        Vec.push_mut (w + i) out
        acc = acc + WEIGHTS[k] + (ref CFG).weights[k]
    acc

def rec tail_even :: Big -> ref mut Vec<i64> -> i64 -> i64
fn rec tail_even cfg out n =
    if n == 0 then cfg.a
    else
        Vec.push_mut cfg.f out
        tail_odd cfg out (n - 1)

def rec tail_odd :: Big -> ref mut Vec<i64> -> i64 -> i64
fn rec tail_odd cfg out n =
    if n == 0 then cfg.f
    else
        Vec.push_mut cfg.a out
        tail_even cfg out (n - 1)

export def wasm_entry :: i64 -> i64
fn wasm_entry k =
    let mut st = State { table: [10, 20], tags: [3i8u, 4i8u], offset: 1 }
    let mut out: Vec<i64> = Vec.empty()
    let a = scan_with_push (ref st) (ref mut out)
    let b = scan_static (k & 3) (ref mut out)
    a + b + Vec.len (ref out)

test "PR25 inline mutation soundness, split_at_mut siblings, string append, and static constants" =
    // 1. Mutate record field and owned array buffers between two potentially inlined calls.
    let mut st = State { table: [10, 20], tags: [3i8u, 4i8u], offset: 1 }
    let mut out: Vec<i64> = Vec.empty()
    let a = scan_with_push (ref st) (ref mut out)
    st.offset = 2
    Array.write 0 99 (ref mut st.table)
    Array.write 0 7i8u (ref mut st.tags)
    let b = scan_with_push (ref st) (ref mut out)
    Test.is_true (a == 224)
    Test.is_true (b == 1728)
    Test.is_true (Vec.len (ref out) == 32)
    Test.is_true (out[0] == 14)
    Test.is_true (out[16] == 108)

    // 2. Nested frozen record mutated between calls.
    let mut nested = Nested { inner: State { table: [5, 6], tags: [1i8u], offset: 2 }, scale: 3 }
    let n1 = scan_nested (ref nested) (ref mut out)
    nested.scale = 10
    Array.write 0 11 (ref mut nested.inner.table)
    let n2 = scan_nested (ref nested) (ref mut out)
    Test.is_true (n1 == 120)
    Test.is_true (n2 == 880)

    // 3. Slice and Vec mutated between calls.
    let mut arr = [4i64, 8]
    let mut src_v: Vec<i64> = Vec.empty()
    Vec.push_mut 6 (ref mut src_v)
    let sv1 = scan_slice_and_vec (ref arr) (ref src_v) (ref mut out)
    Array.write 0 50 (ref mut arr)
    src_v[0] = 70
    let sv2 = scan_slice_and_vec (ref arr) (ref src_v) (ref mut out)
    Test.is_true (sv1 == 80)
    Test.is_true (sv2 == 960)

    // 4. Frozen subslice alongside a mutable output slice and `Vec.push_mut`, mutated between calls.
    let mut src_sub = [1i64, 2, 3, 4]
    let mut dst_sub = [10i64, 20]
    let sub1 = scan_subslice (ref src_sub[1..<3]) (ref mut dst_sub) (ref mut out)
    Array.write 1 40 (ref mut src_sub)
    Array.write 2 60 (ref mut src_sub)
    let sub2 = scan_subslice (ref src_sub[1..<3]) (ref mut dst_sub) (ref mut out)
    Test.is_true (sub1 == 20 && sub2 == 400)
    Test.is_true (dst_sub[0] == 10 + 20 + 400 && dst_sub[1] == 20)

    // 5. String and utf8string mutated in place via append between two calls.
    let mut s = "ab" + "cd"
    let mut u = u8"xy"
    let s1 = scan_strings (ref s) (ref u) (ref mut out)
    s = s + "efgh"
    u = u8"Z" + u
    let s2 = scan_strings (ref s) (ref u) (ref mut out)
    Test.is_true (s1 == 4 * (4 + 120))
    Test.is_true (s2 == 4 * (8 + 90))

    // 6. Static constants and mutual tail recursion with promoted `Big`.
    Test.is_true (scan_static 1 (ref mut out) == 200)
    let mut cfg = Big { a: 3, b: 4, c: 5, d: 6, e: 7, f: 9 }
    let t1 = tail_even cfg (ref mut out) 6
    cfg = { cfg with a: 30, f: 90 }
    let t2 = tail_even cfg (ref mut out) 5
    Test.is_true (t1 == 3 && t2 == 90)
"#;
    let module = analyze_with_edition(source, Edition::E2028).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    backend: Backend::Llvm,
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
        #[cfg(all(
            feature = "fast-backend",
            not(all(target_os = "windows", target_arch = "aarch64"))
        ))]
        if target == Target::Native {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization: 0,
                    backend: Backend::Fast,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} fast: {}", error.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} fast: {:?}",
                report.results[0]
            );
        } else {
            let wasm_ir = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
            assert!(wasm_ir.contains("!invariant.load !"));
            assert!(wasm_ir.contains("noalias.scope.decl"));
            let object = tsuzuri::backend::compile_wasm(&wasm_ir, 1, false)
                .unwrap_or_else(|error| panic!("wasm fast: {}", error.message));
            assert!(object.len() > 256);
            assert_eq!(
                object,
                tsuzuri::backend::compile_wasm(&wasm_ir, 1, false).unwrap()
            );
        }
    }
}

#[test]
fn frozen_vec_as_slice_public_wrapper_gets_buffer_scope_in_pruned_executable() {
    let source = r#"
record Holder { items: Vec<i64> }

def scan_vec_view :: ref Vec<i64> -> ref mut Vec<i64> -> i64 -> i64
fn scan_vec_view src out n =
    let mut acc = 0i64
    for i in 0i64 ..< n do
        let sl = Vec.as_slice src
        let x = sl[0]
        Vec.push_mut (x + i) out
        acc = acc + sl[0]
    acc

def scan_field_vec_view :: ref Holder -> ref mut Vec<i64> -> i64 -> i64
fn scan_field_vec_view holder out n =
    let mut acc = 0i64
    for i in 0i64 ..< n do
        let sl = Vec.as_slice (ref holder.items)
        let x = sl[0]
        Vec.push_mut (x + i) out
        acc = acc + sl[0]
    acc

def main :: unit -> i32
fn main _unit =
    let src = Vec.of_array [7i64, 11i64]
    let holder = Holder { items: Vec.of_array [13i64, 17i64] }
    let mut out: Vec<i64> = Vec.empty()
    let a = scan_vec_view (ref src) (ref mut out) 4
    let b = scan_field_vec_view (ref holder) (ref mut out) 4
    (a + b) as i32
"#;
    let module = analyze_with_edition(source, Edition::E2028).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Console, wasm).unwrap();

        assert_eq!(
            scope_names(&ir, "scan_vec_view"),
            ["argument 0 buffer"],
            "{}",
            function(&ir, "scan_vec_view")
        );
        let push_direct = function(&ir, "scan_vec_view")
            .lines()
            .find(|line| line.contains("call ") && line.contains("Vec.push_mut"))
            .unwrap();
        let (_, noalias_direct) = scopes_of(&ir, push_direct);
        assert_eq!(noalias_direct, ["argument 0 buffer"]);
        let view_direct = function(&ir, "scan_vec_view")
            .lines()
            .find(|line| line.contains("call fastcc %tz.array @tz.fn.Vec.as_slice"))
            .unwrap();
        assert!(!view_direct.contains("!noalias"), "{view_direct}");

        assert_eq!(
            scope_names(&ir, "scan_field_vec_view"),
            ["argument 0 field 0"],
            "{}",
            function(&ir, "scan_field_vec_view")
        );
        let push_field = function(&ir, "scan_field_vec_view")
            .lines()
            .find(|line| line.contains("call ") && line.contains("Vec.push_mut"))
            .unwrap();
        let (_, noalias_field) = scopes_of(&ir, push_field);
        assert_eq!(noalias_field, ["argument 0 field 0"]);
    }
}

#[test]
fn trap_guard_branches_share_single_branch_weights_metadata() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path, RangeFlags};
    use tsuzuri::trap::TrapSource;

    let source = r#"
export def bounds_guard :: ref [i64] -> i64 -> i64
fn bounds_guard xs i = xs[i]

def write_guard :: ref mut [i64..] -> i64 -> i64 -> unit
fn write_guard xs i v = Array.write i v xs

export def div_guard :: i64 -> i64 -> i64
fn div_guard a b = a / b

export def alloc_guard :: i64 -> i64
fn alloc_guard n =
    let xs = new [i64](n, \i -> i + 1)
    xs.length

export def assert_guard :: i64 -> i64
fn assert_guard x =
    assert (x > 0)
    x

export def checked_overflow_guard :: i64 -> i64
fn checked_overflow_guard x =
    let clamped = if x >= 0 && x <= 100 then x else 0
    clamped + 1
"#;
    let module = analyze(source).unwrap();
    let expected_weights = "!{!\"branch_weights\", i32 1048575, i32 1}";

    let weights_id = |ir: &str| -> String {
        let defs: Vec<_> = ir
            .lines()
            .filter(|line| line.ends_with(expected_weights))
            .collect();
        assert_eq!(
            defs.len(),
            1,
            "expected exactly one shared trap branch_weights metadata node, got {defs:?}"
        );
        defs[0]
            .strip_prefix('!')
            .unwrap()
            .split_once(" = ")
            .unwrap()
            .0
            .to_owned()
    };

    for wasm in [false, true] {
        let ir = emit(source, wasm);
        let id = weights_id(&ir);
        let tag = format!(", !prof !{id}");

        // Every guard-bearing user function and builtin shares the exact same `!prof !{id}` node.
        for name in ["bounds_guard", "div_guard", "alloc_guard"] {
            let body = function(&ir, name);
            assert!(
                body.lines()
                    .any(|line| line.trim_start().starts_with("br i1 ") && line.contains(&tag)),
                "{name} (wasm={wasm}) missing {tag}:\n{body}"
            );
        }
        // `assert` builtin (`@tz.builtin.assert`) and `Array.write` typed builtin (`separate == true`)
        // share the same module-level metadata node with no dangling IDs.
        let assert_start = ir.find("define internal i8 @tz.builtin.assert(").unwrap();
        let assert_body =
            &ir[assert_start..assert_start + ir[assert_start..].find("\n}\n").unwrap() + 3];
        assert!(
            assert_body.contains(&format!("br i1 %x, label %ok, label %fail{tag}")),
            "wasm={wasm}\n{assert_body}"
        );
        let write_start = ir
            .find("define internal i8 @tz.builtin.Array.write.")
            .unwrap();
        let write_body =
            &ir[write_start..write_start + ir[write_start..].find("\n}\n").unwrap() + 3];
        assert!(
            write_body
                .lines()
                .any(|line| line.trim_start().starts_with("br i1 ") && line.contains(&tag)),
            "wasm={wasm}\n{write_body}"
        );

        // `TrapKind::Overflow` guards (emitted under `RangeFlags::Audit`) share the same node.
        let audit_options = EmitOptions {
            entry: Entry::Library,
            wasm,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let checked_ir =
            llvm::emit_with_range_flags(&module, audit_options, RangeFlags::Audit).unwrap();
        let checked_id = weights_id(&checked_ir);
        let checked_body = function(&checked_ir, "checked_overflow_guard");
        assert!(
            checked_body.lines().any(|line| {
                line.trim_start().starts_with("br i1 ")
                    && line.contains(&format!(", !prof !{checked_id}"))
            }),
            "wasm={wasm}\n{checked_body}"
        );
    }

    // `--trap-mode return` preserves `!prof !{id}` on guard branches and defines one shared node.
    let sources = [TrapSource {
        path: "Main.tz",
        text: source,
    }];
    let options = EmitOptions {
        entry: Entry::Library,
        wasm: false,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: Allocator::System,
        f16: F16Path::Soft,
    };
    let trap_ret = llvm::emit_trap_return(&module, options, &sources, None, false).unwrap();
    let ret_id = weights_id(&trap_ret.ir);
    assert!(
        function(&trap_ret.ir, "bounds_guard").contains(&format!(", !prof !{ret_id}")),
        "{}",
        function(&trap_ret.ir, "bounds_guard")
    );
    assert!(
        function(&trap_ret.ir, "div_guard").contains(&format!(", !prof !{ret_id}")),
        "{}",
        function(&trap_ret.ir, "div_guard")
    );

    // Debug builds (`-g`) attach both `!dbg` and `!prof` on guard branches cleanly.
    let debug_out = llvm::emit_with_debug_info(&module, options, &sources, false, false).unwrap();
    let dbg_id = weights_id(&debug_out.ir);
    let dbg_body = function(&debug_out.ir, "bounds_guard");
    assert!(
        dbg_body.lines().any(|line| {
            line.trim_start().starts_with("br i1 ")
                && line.contains(", !dbg !")
                && line.contains(&format!(", !prof !{dbg_id}"))
        }),
        "{dbg_body}"
    );

    // Parallel worker emission (>= 64 functions) resolves `DeferredOp::TrapBranchWeights`
    // into a single shared module-level metadata node with zero unresolved placeholders.
    let mut wide_source = String::new();
    for i in 0..72 {
        wide_source.push_str(&format!(
            "def g{i} :: ref [i64] -> i64 -> i64 -> i64\nfn g{i} xs k d = xs[k] + (k / d)\n"
        ));
    }
    let wide_ir = emit(&wide_source, false);
    assert!(!wide_ir.contains('\x1f'), "unresolved deferred placeholder");
    let wide_id = weights_id(&wide_ir);
    assert_eq!(
        wide_ir.matches(&format!(", !prof !{wide_id}")).count(),
        72 * 2,
        "expected exactly 2 guard !prof references per function across 72 functions"
    );
}

#[test]
fn trap_guard_branch_weights_compatible_with_split_dedup_trap_return_and_fast_backend() {
    use tsuzuri::driver::{Backend, Target, TestOptions, run_tests};

    // 1. PB07 split codegen units: guarded units copy & renumber `branch_weights`,
    // while pure guard-free units omit it.
    let split_sources = &[
        (
            "Guarded.tz",
            "def pick :: ref [i64] -> i64 -> i64\nfn pick xs i = xs[i]\n",
        ),
        ("Pure.tz", "def inc :: i64 -> i64\nfn inc x = x + 1\n"),
        (
            "Main.tz",
            "def run :: ref [i64] -> i64 -> i64\nfn run xs i = Pure.inc (Guarded.pick xs i)\n",
        ),
    ];
    let split_module = tsuzuri::analyze_modules(split_sources).unwrap();
    let split_ir = llvm::emit(&split_module, llvm::Entry::Library).unwrap();
    let units = llvm::split::split(&llvm::split::SplitInput {
        ir: &split_ir,
        modules: &["Guarded", "Pure", "Main"],
    })
    .unwrap();
    let guarded_unit = units.iter().find(|u| u.name == "m.Guarded").unwrap();
    let pure_unit = units.iter().find(|u| u.name == "m.Pure").unwrap();
    assert!(
        guarded_unit
            .text
            .contains("!{!\"branch_weights\", i32 1048575, i32 1}"),
        "{}",
        guarded_unit.text
    );
    assert!(
        guarded_unit.text.contains(", !prof !"),
        "{}",
        guarded_unit.text
    );
    assert!(
        !pure_unit.text.contains("branch_weights"),
        "guard-free unit should not carry unused branch_weights:\n{}",
        pure_unit.text
    );

    // 2. PB15/PB32 dedup: identical generated lambdas with trap guards still deduplicate.
    let dedup_source = r#"
def apply :: (ref [i64] -> i64 -> i64) -> ref [i64] -> i64 -> i64
fn apply f xs i = f xs i

export def run :: ref [i64] -> i64 -> i64
fn run xs i =
    let a = apply (\arr idx -> arr[idx] + 1) xs i
    let b = apply (\arr idx -> arr[idx] + 1) xs i
    a + b
"#;
    let dedup_module = analyze(dedup_source).unwrap();
    let dedup_ir = llvm::emit(&dedup_module, llvm::Entry::Library).unwrap();
    let deduped = llvm::split::deduplicate_generated_functions(&dedup_ir)
        .expect("identical guarded lambdas should deduplicate cleanly");
    assert_eq!(
        deduped
            .lines()
            .filter(|line| line.starts_with("define internal ") && line.contains("@tz.fn.$lambda."))
            .count(),
        1,
        "{deduped}"
    );
    assert!(
        deduped.contains("!{!\"branch_weights\", i32 1048575, i32 1}"),
        "{deduped}"
    );

    // 3. End-to-end runtime verification across Native/WASM (-O0, -O3) and fast backend.
    let runtime_source = r#"
def step :: ref [i64] -> ref [i64] -> i64 -> i64
fn step xs ds n =
    let mut acc = 0i64
    for i in 0i64 ..< n do
        let v = xs[i & 3]
        let d = ds[i & 3]
        assert (d != 0)
        acc = acc + (v / d)
    acc

export def wasm_step :: ref [i64] -> ref [i64] -> i64 -> i64
fn wasm_step xs ds n = step xs ds n

test "trap guard branch weights preserve runtime behavior" =
    let mut xs = [100i64, 200, 300, 400]
    let ds = [2i64, 4, 5, 8]
    Array.write 0 120 (ref mut xs)
    Test.is_true (step (ref xs) (ref ds) 8 == 440)
"#;
    let runtime_module = analyze_with_edition(runtime_source, Edition::E2028).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &runtime_module,
                &TestOptions {
                    target,
                    optimization,
                    backend: Backend::Llvm,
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
        #[cfg(all(
            feature = "fast-backend",
            not(all(target_os = "windows", target_arch = "aarch64"))
        ))]
        if target == Target::Native {
            let report = run_tests(
                &runtime_module,
                &TestOptions {
                    target,
                    optimization: 0,
                    backend: Backend::Fast,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("native fast: {}", error.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "native fast: {:?}",
                report.results[0]
            );
        } else {
            let wasm_ir = llvm::emit_target(&runtime_module, llvm::Entry::Library, true).unwrap();
            assert!(wasm_ir.contains("!{!\"branch_weights\", i32 1048575, i32 1}"));
            let object = tsuzuri::backend::compile_wasm(&wasm_ir, 1, false)
                .unwrap_or_else(|error| panic!("wasm fast: {}", error.message));
            assert!(object.len() > 256);
            assert_eq!(
                object,
                tsuzuri::backend::compile_wasm(&wasm_ir, 1, false).unwrap()
            );
        }
    }
}

#[test]
fn pr57_large_owned_param_and_sret_internal_abi_promotion() {
    let source = r#"
record BigState {
    a: Vec<i64>,
    b: Vec<i64>,
    c: Vec<i64>,
    d: Vec<i64>,
    e: Vec<i64>,
    pad: [i64; 64],
    tag: i64
}

record SmallState {
    a: Vec<i64>,
    tag: i64
}

def make_big :: i64 -> BigState
fn make_big n = BigState { a: Vec.empty(), b: Vec.empty(), c: Vec.empty(), d: Vec.empty(), e: Vec.empty(), pad: FixedArray.init (\i -> i), tag: n }

def forward_big :: i64 -> BigState
fn forward_big n = make_big n

def consume_big :: own BigState -> i64
fn consume_big s = s.tag + Vec.len (ref s.a)

def step_small :: own SmallState -> SmallState
fn step_small s =
    { s with tag = s.tag + 1 }
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        let make_hdr = header(&ir, "make_big");
        assert!(
            make_hdr.contains("define internal fastcc void @tz.fn.Main.make_big(ptr noalias nonnull sret(%tz.record.Main.BigState) align 8 %tz.sret, i64 noundef %arg0)"),
            "wasm={wasm}\n{make_hdr}"
        );
        let consume_hdr = header(&ir, "consume_big");
        assert!(
            consume_hdr.contains("define internal fastcc i64 @tz.fn.Main.consume_big(ptr noalias noundef nonnull align 8 dereferenceable("),
            "wasm={wasm}\n{consume_hdr}"
        );
        // Tail-call sret forwarding: `forward_big` forwards `%tz.sret` directly without a temp alloca.
        let fwd_body = function(&ir, "forward_big");
        assert!(
            fwd_body.contains("call fastcc void @tz.fn.Main.make_big(ptr sret(%tz.record.Main.BigState) align 8 %tz.sret,"),
            "wasm={wasm}\n{fwd_body}"
        );
        // Small `<= 64 B` aggregates stay register/value-passed and value-returned (PR17).
        let small_hdr = header(&ir, "step_small");
        assert!(
            small_hdr.contains("define internal fastcc %tz.record.Main.SmallState @tz.fn.Main.step_small(%tz.record.Main.SmallState %arg0)"),
            "wasm={wasm}\n{small_hdr}"
        );
    }
}

/// PR64: an owned value that needs a drop, has more than 64 bytes and has the type of a result of
/// the function comes back in the storage of its argument; any other part of the result and a
/// value of 64 bytes or less go as before.
#[test]
fn pr64_a_result_comes_back_in_the_storage_of_the_argument_of_its_type() {
    let source = r#"
record BigState { a: Vec<i64>, b: Vec<i64>, c: Vec<i64>, d: Vec<i64>, e: Vec<i64>, pad: [i64; 64], tag: i64 }
record EdgeState { a: Vec<i64>, b: Vec<i64>, tag: i64, mark: i64 }
record OverState { a: Vec<i64>, b: Vec<i64>, tag: i64, mark: i64, more: i64 }
record FlatState { pad: [i64; 20], tag: i64 }

def new_big :: i64 -> BigState
fn new_big n = BigState { a: Vec.empty(), b: Vec.empty(), c: Vec.empty(), d: Vec.empty(), e: Vec.empty(), pad: FixedArray.init (\i -> i), tag: n }

def same_big :: own BigState -> BigState
fn same_big s = s

def bump_big :: own BigState -> BigState
fn bump_big s = { s with tag = s.tag + 1; a = Vec.push_owned s.tag s.a }

def other_big :: own BigState -> BigState
fn other_big s = new_big (s.tag + 1)

def pair_big :: own BigState -> (i64 * BigState)
fn pair_big s = (s.tag, { s with tag = 0 })

def swap_big :: own BigState -> own BigState -> (BigState * BigState)
fn swap_big a b = (b, a)

def spare_big :: own BigState -> (BigState * BigState)
fn spare_big s = (s, new_big 1)

def edge_step :: own EdgeState -> EdgeState
fn edge_step s = { s with tag = s.tag + 1 }

def over_step :: own OverState -> OverState
fn over_step s = { s with tag = s.tag + 1 }

def flat_step :: own FlatState -> FlatState
fn flat_step s = { s with tag = s.tag + 1 }

def consume_big :: own BigState -> i64
fn consume_big s = s.tag + Vec.len (ref s.a)

def caller :: i64 -> i64
fn caller n =
    let s = new_big n
    let t = bump_big s
    let (k, u) = pair_big t
    k + consume_big u

def call_through :: (BigState -> BigState) -> own BigState -> BigState
fn call_through f s = f s

def via_value :: (BigState -> BigState) -> own BigState -> BigState
fn via_value g s = call_through g s

def as_value :: unit -> (BigState -> BigState)
fn as_value _u = bump_big
"#;
    let ptr = "ptr noalias noundef nonnull align 8 dereferenceable(";
    let instructions = |body: &str| -> Vec<String> {
        body.lines()
            .filter(|line| line.starts_with("  "))
            .map(|line| line.trim().to_owned())
            .collect()
    };
    let wholes = |body: &str| {
        body.matches("= load %tz.record.Main.BigState").count()
            + body.matches("store %tz.record.Main.BigState").count()
            + body.matches("@llvm.memcpy").count()
    };
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        let at = |name: &str, expected: &str| {
            let hdr = header(&ir, name);
            assert!(hdr.starts_with(expected), "wasm={wasm}\n{hdr}");
        };
        // One argument comes back: it is the only parameter, and there is no result.
        for name in ["same_big", "bump_big", "other_big"] {
            at(
                name,
                &format!(
                    "define internal fastcc void @tz.fn.Main.{name}({ptr}640) %arg0) nounwind"
                ),
            );
        }
        // The rest of the result is what the function returns.
        at(
            "pair_big",
            &format!("define internal fastcc i64 @tz.fn.Main.pair_big({ptr}640) %arg0) nounwind"),
        );
        at(
            "swap_big",
            &format!(
                "define internal fastcc void @tz.fn.Main.swap_big({ptr}640) %arg0, {ptr}640) %arg1) nounwind"
            ),
        );
        // A part of another large value goes to storage that the caller makes, which comes first.
        at(
            "spare_big",
            &format!(
                "define internal fastcc void @tz.fn.Main.spare_big({ptr}640) %tz.out1, {ptr}640) %arg0) nounwind"
            ),
        );
        // 64 bytes stay a value. So does a value that needs no drop, which is lent as before (PR20).
        at(
            "edge_step",
            "define internal fastcc %tz.record.Main.EdgeState @tz.fn.Main.edge_step(%tz.record.Main.EdgeState %arg0)",
        );
        at(
            "flat_step",
            "define internal fastcc %tz.record.Main.FlatState @tz.fn.Main.flat_step(ptr readonly nocapture",
        );
        at(
            "over_step",
            &format!("define internal fastcc void @tz.fn.Main.over_step({ptr}72) %arg0) nounwind"),
        );
        // Nothing is copied where the result is the argument, and an update writes only its fields.
        let same = function(&ir, "same_big");
        assert_eq!(instructions(same), ["ret void"], "wasm={wasm}\n{same}");
        let bump = function(&ir, "bump_big");
        assert_eq!(wholes(bump), 0, "wasm={wasm}\n{bump}");
        // Another value is made in a slot first: the value of the argument may still be read.
        let other = function(&ir, "other_big");
        let copy = other
            .lines()
            .find(|line| line.contains("@llvm.memcpy"))
            .unwrap_or_else(|| panic!("wasm={wasm}\n{other}"));
        assert!(
            copy.contains("(ptr %arg0, ptr %v0, ") && copy.contains(" 640, i1 false)"),
            "wasm={wasm}\n{other}"
        );
        // Two arguments that exchange their places are both read before one is written.
        let swap = function(&ir, "swap_big");
        let order: Vec<_> = swap
            .lines()
            .filter(|line| line.contains("%tz.record.Main.BigState"))
            .map(|line| line.contains(" = load "))
            .collect();
        assert_eq!(order, [true, true, false, false], "wasm={wasm}\n{swap}");
        let spare = function(&ir, "spare_big");
        assert_eq!(instructions(spare).len(), 2, "wasm={wasm}\n{spare}");
        assert!(
            spare.contains("sret(%tz.record.Main.BigState) align 8 %tz.out1,"),
            "{spare}"
        );
        // The caller has one slot for the value, which every call updates; nothing is copied.
        let caller = function(&ir, "caller");
        let slots: Vec<_> = caller
            .lines()
            .filter_map(|line| line.trim().split_once(" = alloca %tz.record.Main.BigState"))
            .map(|(slot, _)| slot)
            .collect();
        assert_eq!(slots.len(), 1, "{caller}");
        assert_eq!(wholes(caller), 0, "wasm={wasm}\n{caller}");
        for call in ["bump_big", "pair_big", "consume_big"] {
            let call = format!("@tz.fn.Main.{call}(ptr {})", slots[0]);
            assert!(caller.contains(&call), "wasm={wasm}\n{caller}");
        }
        // A function value keeps the convention of a value: its adapter puts the argument in a slot,
        // calls the function with the slot and reads the result from it. The call of a function
        // value gives the result back to the storage of its argument.
        let start = ir
            .find("define internal %tz.record.Main.BigState @tz.apply.Main.bump_big.0(")
            .unwrap();
        let adapter = &ir[start..start + ir[start..].find("\n}\n").unwrap()];
        assert!(
            adapter.contains("call fastcc void @tz.fn.Main.bump_big(ptr %v"),
            "{adapter}"
        );
        assert!(
            adapter.contains("\n  ret %tz.record.Main.BigState %v"),
            "{adapter}"
        );
        let through = function(&ir, "call_through");
        assert!(
            through.contains("\n  store %tz.record.Main.BigState %v"),
            "{through}"
        );
        assert!(through.contains(", ptr %arg1\n"), "{through}");
        let via = function(&ir, "via_value");
        assert!(
            via.contains("@tz.fn.Main.call_through(%tz.closure %v"),
            "{via}"
        );
        assert!(via.contains(", ptr %arg1)"), "{via}");
    }
}

#[test]
fn pr69_loop_and_capture_memory_facts() {
    let source = r#"
def rec sum_fwd :: ref [i64] -> own i64 -> own i64 -> i64
fn rec sum_fwd xs i acc =
    if i >= xs.length then acc else sum_fwd xs (i + 1) (acc + xs[i])

def rec sum_fwd_clobber :: ref [i64] -> ref mut i64 -> own i64 -> own i64 -> i64
fn rec sum_fwd_clobber xs out i acc =
    if i >= xs.length then acc
    else
        deref out = acc
        sum_fwd_clobber xs out (i + 1) (acc + xs[i])

def rec sum_reslice :: ref [i64] -> own i64 -> i64
fn rec sum_reslice xs acc =
    if xs.length == 0 then acc else sum_reslice (ref xs[1..<xs.length]) (acc + xs[0])

record BigCopy { a: i64, b: i64, c: i64, d: i64, e: i64 }
record BigOwned { a: Vec<i64>, b: Vec<i64>, c: Vec<i64> }

def make_capturing :: bool -> i64 -> ref i64 -> BigCopy -> (unit -> i64)
fn make_capturing flag s r big =
    if flag then \() -> s + deref r + big.a + big.b + big.c + big.d + big.e
    else \() -> s + deref r + big.a

def cap_owned_move :: bool -> own BigOwned -> (unit -> i64)
fn cap_owned_move flag big =
    if flag then \() -> Vec.len (ref big.a) + Vec.len (ref big.b) + Vec.len (ref big.c)
    else \() -> Vec.len (ref big.a)
"#;
    for wasm in [false, true] {
        let ir = emit_2028(source, wasm);
        // Unchanged `ref [i64]` across back-edge keeps `!tbaa`.
        let fwd = function(&ir, "sum_fwd");
        let (_, fwd_loop) = fwd.split_once("\nloop:\n").expect("sum_fwd loops");
        assert!(fwd_loop.contains("!tbaa"), "wasm={wasm}\n{fwd}");

        // With a clobbering write, `noalias.scope.decl` is hoisted into `entry:` before `loop:`.
        let clobber = function(&ir, "sum_fwd_clobber");
        let (entry, loop_body) = clobber
            .split_once("\nloop:\n")
            .expect("sum_fwd_clobber loops");
        assert!(
            entry.contains("@llvm.experimental.noalias.scope.decl"),
            "wasm={wasm}\n{clobber}"
        );
        assert!(
            !loop_body.contains("@llvm.experimental.noalias.scope.decl"),
            "wasm={wasm}\n{clobber}"
        );
        assert!(loop_body.contains("!tbaa"), "wasm={wasm}\n{clobber}");

        // Resliced `ref [i64]` changes across back-edge, so element loads get no TBAA/scope.
        let reslice = function(&ir, "sum_reslice");
        assert!(reslice.contains("\nloop:\n"), "wasm={wasm}\n{reslice}");
        assert!(!reslice.contains("!tbaa"), "wasm={wasm}\n{reslice}");
        assert!(!reslice.contains("!alias.scope"), "wasm={wasm}\n{reslice}");

        // Capturing lambda gets scalar `noundef`, shared-ref attributes, and 32B+ byval attrs.
        let cap_header = ir
            .lines()
            .find(|line| {
                line.starts_with("define internal ")
                    && line.contains("@tz.fn.$lambda.")
                    && line.contains("dereferenceable(40)")
            })
            .unwrap_or_else(|| panic!("missing capturing lambda header\n{ir}"));
        assert!(cap_header.contains("i64 noundef %arg0"), "{cap_header}");
        assert!(
            cap_header.contains("readonly align 8 dereferenceable(8) %arg1"),
            "{cap_header}"
        );
        assert!(
            cap_header
                .contains("readonly nocapture noundef nonnull align 8 dereferenceable(40) %arg2"),
            "{cap_header}"
        );

        // `OwnedMove` (>64B non-Copy) capture gets no attributes on its capture parameter.
        let owned_cap_header = ir
            .lines()
            .find(|line| {
                line.starts_with("define internal ")
                    && line.contains("@tz.fn.$lambda.")
                    && !line.contains("dereferenceable(40)")
            })
            .unwrap_or_else(|| panic!("missing cap_owned_move lambda header\n{ir}"));
        assert!(
            owned_cap_header.contains("(ptr %arg0, "),
            "{owned_cap_header}"
        );
    }
}
