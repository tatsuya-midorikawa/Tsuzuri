use tsuzuri::{analyze, llvm};

fn rejects(source: &str, code: &str) -> String {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error.into_data().message
}

fn emits(source: &str) -> [String; 2] {
    let module = analyze(source).unwrap_or_else(|error| {
        let data = error.into_data();
        panic!(
            "{source}\n{}: {} at {:?}",
            data.code,
            data.message,
            &source[data.span.start..]
        );
    });
    [false, true].map(|wasm| {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "{source}: IR is deterministic"
        );
        assert!(
            llvm::duplicate_declarations(&ir).is_empty(),
            "{source}: declarations"
        );
        ir
    })
}

#[test]
fn user_defined_index_and_index_mut_work_with_temporary_and_borrowed_keys() {
    emits(
        "record Grid { data: [i64] }\n\
         instance Index<Grid, i64, i64> {\n\
             fn index k self = self.data[deref k]\n\
         }\n\
         instance Index<Grid, string, i64> {\n\
             fn index k self = self.data[k.length]\n\
         }\n\
         let g = Grid { data: [10, 20, 30, 40] }\n\
         let key = \"ab\"\n\
         g[1] + g[key] + g[\"abc\"] + key.length",
    );

    // Phase 2: IndexMut with user container (temporary + reusable non-Copy keys) and `Tensor.Mut` / `MatrixView.Mut`.
    emits(
        "let mut buf = [1, 2, 3, 4]\n\
         let mut tm = Tensor.borrow_mut [2, 2] (ref mut buf)\n\
         tm[[1, 0]] = 9\n\
         let t = Tensor.update (\\m -> m[[0, 1]] = 7) (Tensor.zeros [2, 2])\n\
         let mut mbuf = [1, 2, 3, 4]\n\
         let mut mm = MatrixView.of_array_mut 2 2 (ref mut mbuf)\n\
         mm[(0, 1)] = 5\n\
         t[[0, 1]] + buf[2] + mbuf[1]",
    );

    // Custom container IndexMut runtime dispatch & key borrowing (-O0 and -O3).
    let custom_mut = "\
record Grid { data: [i64] }
instance Index<Grid, string, i64> {
    fn index k self = self.data[k.length]
}
instance IndexMut<Grid, string, i64> {
    fn index_mut k v self =
        let mut arr = Array.copy (ref self.data)
        Array.write k.length v (ref mut arr)
        self.data = arr
}
def main :: unit -> i32 = \\() ->
    let mut g = Grid { data: [10, 20, 30, 40] }
    let key = \"a\"
    g[key] = 42
    g[\"abc\"] = 99
    let a = g[key]
    let b = g[\"abc\"]
    let c = g[\"\"]
    let d = g[\"ab\"]
    do! IO.puts ($\"{a}:{b}:{c}:{d}:{key.length}\")
    0
";
    let dir = std::env::temp_dir().join(format!("tsuzuri-nc04-custom-mut-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(&main_tz, custom_mut).unwrap();
    for opt in ["-O0", "-O3"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["run", "--no-cache", opt])
            .arg(&main_tz)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "custom IndexMut {opt}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "42:99:10:30:1",
            "custom IndexMut {opt}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);

    // Conflicting access to container while borrowed (shared or exclusive) is rejected with E1014.
    let grid_defs = "\
record Grid { data: [i64] }
instance Index<Grid, string, i64> {
    fn index k self = self.data[k.length]
}
instance IndexMut<Grid, string, i64> {
    fn index_mut k v self =
        let mut arr = Array.copy (ref self.data)
        Array.write k.length v (ref mut arr)
        deref self = Grid { data: arr }
}
";
    rejects(
        &format!(
            "{grid_defs}\
             let mut g = Grid {{ data: [1, 2, 3] }}\n\
             let r = ref g\n\
             g[\"a\"] = 5\n\
             r.data[0]"
        ),
        "E1014",
    );
    rejects(
        &format!(
            "{grid_defs}\
             let mut g = Grid {{ data: [1, 2, 3] }}\n\
             let r = ref mut g\n\
             let _ = g[\"a\"]\n\
             deref r = Grid {{ data: [4, 5, 6] }}\n\
             0"
        ),
        "E1014",
    );
}

#[test]
fn std_collections_support_index_with_temporary_keys_and_borrowed_views() {
    // Tensor coordinate + Slice view indexing (temporary [Slice.Axis] key does not trigger E1013).
    emits(
        "let t = Tensor.init [4, 4] (\\i -> i)\n\
         let sub = ref t[[Slice.step 1 4 2, Slice.rev()]]\n\
         let elem = t[[2, 3]]\n\
         let v_elem = sub[[0, 1]]\n\
         elem + v_elem",
    );

    // Matrix, MatrixView, Map, HashMap indexing (non-Copy string keys are borrowed, not moved).
    emits(
        "let m = Matrix.of_array 2 3 [1, 2, 3, 4, 5, 6]\n\
         let mv = ref m[(Slice.range 0 2, Slice.every 2)]\n\
         let mp = Map.empty() |> Map.insert \"tea\" 3 |> Map.insert \"cake\" 5\n\
         let hm = HashMap.empty() |> HashMap.insert \"tea\" 7\n\
         let k = \"tea\"\n\
         m[(1, 2)] + mv[(0, 1)] + mp[k] + hm[k] + mp[\"cake\"] + k.length",
    );
}

#[test]
fn index_view_inherits_container_lifetime_and_rejects_key_escape() {
    // Returning a borrowed View from an Index call cannot outlive the container.
    let message = rejects(
        "def leak { r } :: ref { r } Tensor<i64> -> Tensor.View<i64> { r }\n\
         fn leak _outer =\n    \
         let local = Tensor.init [3, 3] (\\i -> i)\n    \
         ref local[[Slice.all(), Slice.rev()]]\n\
         0",
        "E1013",
    );
    assert!(message.contains("does not live long enough"), "{message}");

    // Moving the container while an indexed view is still live is E1014.
    let message = rejects(
        "let t = Tensor.init [3, 3] (\\i -> i)\n\
         let sub = ref t[[Slice.all(), Slice.rev()]]\n\
         let moved = t\n\
         sub[[0, 0]] + (Tensor.as_array (ref moved)).length",
        "E1014",
    );
    assert!(
        message.starts_with("access conflicts with a live borrow"),
        "{message}"
    );

    // An Index instance that tries to escape a borrow of the KEY instead of the container is E1013.
    rejects(
        "record Box { v: i64 }\n\
         instance Index<Box, string, ref string> {\n\
             fn index k _self = k\n\
         }\n\
         0",
        "E1013",
    );
}

#[test]
fn index_rejects_overlaps_builtin_overrides_missing_instances_and_class_name_collisions() {
    // Overlapping (Self, Key) pair is E1016.
    rejects(
        "record R { x: i64 }\n\
         instance Index<R, i64, i64> { fn index _k self = self.x }\n\
         instance Index<R, i64, bool> { fn index _k _self = true }\n\
         0",
        "E1016",
    );

    // Overriding a built-in indexable type is E1016.
    rejects(
        "instance Index<[i64], string, i64> { fn index _k _self = 0 }\n0",
        "E1016",
    );

    // Unsupported key on a multi-instance Index type gives E1005; single-instance hints E1003.
    rejects("let t = Tensor.of_array [2] [1, 2]\nt[\"bad\"]", "E1005");
    rejects("let m = Matrix.of_array 2 2 [1, 2, 3, 4]\nm[0]", "E1003");

    // Non-indexable type without Index instances gives E1005 (IndexNonIndexable).
    rejects("let x = 42\nx[0]", "E1005");

    // Reserved builtin class names `Index` and `IndexMut` cannot be redeclared as records.
    rejects("record Index { x: i64 }\n0", "E1001");
    rejects("record IndexMut { x: i64 }\n0", "E1001");
}

#[test]
fn index_view_on_a_temporary_base_is_rejected() {
    let check_temp_e1013 = |source: &str, expected_base_prefix: &str| {
        let error = analyze(source).expect_err(source).into_data();
        assert_eq!(error.code, "E1013", "{source}\n{}", error.message);
        assert_eq!(error.kind, Some("borrow_of_temporary"), "{source}");
        assert!(
            error.message.starts_with("borrow requires a local place"),
            "{source}\n{}",
            error.message
        );
        let help = error.help.as_deref().unwrap_or("");
        assert!(
            help.contains("bind the value with 'let' first"),
            "{source}\nhelp={help}"
        );
        assert!(
            source[error.span.start..].starts_with(expected_base_prefix)
                || source[error.span.start..].starts_with(&format!("({expected_base_prefix}")),
            "{source}\nspan starts at: {:?}",
            &source[error.span.start..]
        );
    };

    // Reproducer 1: temporary Tensor sliced into a View.
    check_temp_e1013(
        "def mk :: i64 -> Tensor<i64>\n\
         fn mk n = Tensor.init [4] (\\i -> i + n)\n\
         let v = ref (mk 100)[[Slice.range 1 3]]\n\
         Tensor.count (ref v)",
        "mk 100",
    );

    // Reproducer 3-a: first step of a chain on a temporary Tensor.
    check_temp_e1013(
        "def mk :: i64 -> Tensor<i64>\n\
         fn mk n = Tensor.init [2, 1] (\\i -> i + n)\n\
         let x = (ref (mk 100)[[Slice.range 0 2]])[[1, 0]]\n\
         x",
        "mk 100",
    );

    // Reproducer 3-b: temporary Matrix sliced into a MatrixView.
    check_temp_e1013(
        "def mk :: i64 -> Matrix<i64>\n\
         fn mk n = Matrix.init 3 3 (\\r c -> r * 3 + c + n)\n\
         let mv = ref (mk 100)[(Slice.range 1 3, Slice.all())]\n\
         mv[(0, 0)]",
        "mk 100",
    );

    // Reproducer 3-c: user Index returning `ref string` on a temporary.
    check_temp_e1013(
        "record Grid { names: [string] }\n\
         instance Index<Grid, i64, ref string> {\n\
             fn index k self = ref self.names[deref k]\n\
         }\n\
         def mk :: i64 -> Grid\n\
         fn mk n = Grid { names: Array.init 3 (\\i -> $\"name-{i + n}\") }\n\
         let s = ref (mk 100)[1]\n\
         s.length",
        "mk 100",
    );

    // Reproducer 3-d: region-bearing user record borrowing its own field on a temporary.
    check_temp_e1013(
        "record R { r } { own_data: [i64], b: ref { r } [i64] }\n\
         instance Index<R, i64, R> {\n\
             fn index _k x = R { own_data: [], b: ref x.own_data[0..] }\n\
         }\n\
         def mk { r } :: i64 -> ref { r } [i64] -> R { r }\n\
         fn mk n e = R { own_data: Array.init 6 (\\i -> i + n), b: e }\n\
         let e = [1, 2, 3]\n\
         let z = ref (mk 100 (ref e))[0]\n\
         z.b[0]",
        "mk 100",
    );

    // Reproducer 3-g: region-less Output carrying a reference (`(ref string * i64)`).
    check_temp_e1013(
        "record Grid { names: [string] }\n\
         instance Index<Grid, i64, (ref string * i64)> {\n\
             fn index k self = (ref self.names[deref k], deref k)\n\
         }\n\
         def mk :: i64 -> Grid\n\
         fn mk n = Grid { names: Array.init 3 (\\i -> $\"name-{i + n}\") }\n\
         let p = ref (mk 100)[1]\n\
         match p with | (s, i) -> s.length + i",
        "mk 100",
    );

    // Reproducer 3-h: region-less Output carrying a closure (`unit -> i64`).
    check_temp_e1013(
        "record Grid { names: [string] }\n\
         instance Index<Grid, i64, (unit -> i64)> {\n\
             fn index k self =\n\
                 let i = deref k\n\
                 let f = \\() -> String.len self.names[i]\n\
                 f\n\
         }\n\
         def mk :: i64 -> Grid\n\
         fn mk n = Grid { names: Array.init 3 (\\i -> $\"name-{i + n}\") }\n\
         let f = ref (mk 100)[1]\n\
         f ()",
        "mk 100",
    );
}

#[test]
fn index_view_keeps_a_loan_of_its_base_place() {
    // Reproducer 2: Tensor.Mut indexed with a user key into a View keeps a shared loan of `m`.
    rejects(
        "record Key { k: i64 }\n\
         instance Index<Tensor.Mut<i64>, Key, Tensor.View<i64>> {\n\
             fn index _k self = Tensor.freeze self\n\
         }\n\
         let mut data = [1, 2, 3, 4]\n\
         let mut m = Tensor.borrow_mut [4] (ref mut data)\n\
         let v = ref m[Key { k: 0 }]\n\
         Tensor.write [0] 99 (ref mut m)\n\
         Tensor.count (ref v)",
        "E1014",
    );

    // Reproducer 3-e: replacing a local region-bearing base while its view is live is E1014.
    rejects(
        "record R { r } { own_data: [i64], b: ref { r } [i64] }\n\
         instance Index<R, i64, R> {\n\
             fn index _k x = R { own_data: [], b: ref x.own_data[0..] }\n\
         }\n\
         def mk { r } :: i64 -> ref { r } [i64] -> R { r }\n\
         fn mk n e = R { own_data: Array.init 6 (\\i -> i + n), b: e }\n\
         let e = [1, 2, 3]\n\
         let mut base = mk 100 (ref e)\n\
         let z = ref base[0]\n\
         base = mk 900 (ref e)\n\
         z.b[0] + base.own_data[0]",
        "E1014",
    );

    // Reproducer 3-f: overlapping view and `ref mut m` in a single call is E1014.
    rejects(
        "record Key { k: i64 }\n\
         instance Index<Tensor.Mut<i64>, Key, Tensor.View<i64>> {\n\
             fn index _k self = Tensor.freeze self\n\
         }\n\
         def overlap_copy :: Tensor.View<i64> -> ref mut Tensor.Mut<i64> -> unit\n\
         fn overlap_copy src dst =\n\
             let part = Tensor.narrow 0 0 4 (ref src)\n\
             let mut tail = Tensor.narrow_mut 0 1 4 dst\n\
             Tensor.copy_from (ref part) (ref mut tail)\n\
         let mut data = [1, 2, 3, 4, 5]\n\
         let mut m = Tensor.borrow_mut [5] (ref mut data)\n\
         overlap_copy (ref m[Key { k: 0 }]) (ref mut m)\n\
         data[0]",
        "E1014",
    );

    // D2: moving a local View while a sub-view taken from it is still live is E1014.
    rejects(
        "let t = Tensor.init [4] (\\i -> i)\n\
         let v = Tensor.view (ref t)\n\
         let s = ref v[[Slice.at 0]]\n\
         let moved = v\n\
         Tensor.count (ref s) + Tensor.count (ref moved)",
        "E1014",
    );
}

#[test]
fn std_view_chains_on_temporary_views_stay_accepted() {
    // Chained Tensor.View and MatrixView slices on temporary views, value reads on temporaries,
    // and reference parameters.
    emits(
        "def mk :: i64 -> Tensor<i64>\n\
         fn mk n = Tensor.init [4] (\\i -> i + n)\n\
         def mm :: i64 -> Matrix<i64>\n\
         fn mm n = Matrix.init 2 2 (\\r c -> r * 2 + c + n)\n\
         def from_ref { r } :: ref { r } Tensor<i64> -> Tensor.View<i64> { r }\n\
         fn from_ref r = ref r[[Slice.at 0]]\n\
         let t = Tensor.init [4, 3] (\\i -> i + 100)\n\
         let row = ref t[[Slice.range 1 3]][[Slice.at 1]]\n\
         let elem = (ref t[[Slice.range 1 3]])[[1, 2]]\n\
         let m = Matrix.init 3 3 (\\r c -> r * 3 + c + 100)\n\
         let mv = ref m[(Slice.range 1 3, Slice.all())][(Slice.all(), Slice.at 2)]\n\
         let r_view = from_ref (ref t)\n\
         row[[0]] + elem + mv[(0, 0)] + (mk 100)[[2]] + (mm 100)[(1, 1)] + r_view[[0]]",
    );

    // Chained slices inside generic functions (`infer_copy_all` + monomorphized check).
    emits(
        "def first_row { r } :: ref Tensor.View<'a> { r } -> Tensor.View<'a> { r }\n\
         fn first_row v = ref v[[Slice.range 0 1]][[Slice.at 0]]\n\
         def corner :: Copy<'a> => ref Tensor<'a> -> 'a\n\
         fn corner t = (ref t[[Slice.range 1 3]])[[0, 0]]\n\
         let t = Tensor.init [4, 3] (\\i -> i + 100)\n\
         let v = Tensor.view (ref t)\n\
         let row = first_row (ref v)\n\
         $\"{Tensor.to_array (Tensor.own (ref row))} {corner (ref t)}\"",
    );
}

#[test]
fn index_instances_on_std_types_need_a_key_of_this_program() {
    let rejects_orphan = |source: &str| {
        let error = analyze(source).expect_err(source).into_data();
        assert_eq!(error.code, "E1016", "{source}\n{}", error.message);
        assert_eq!(error.kind, Some("orphan_instance"), "{source}");
        assert!(
            error
                .message
                .ends_with("needs a type declared in this program as its self or key type"),
            "{source}\n{}",
            error.message
        );
        assert!(
            source[error.span.start..].starts_with("Index"),
            "{source}\nspan={:?}",
            &source[error.span.start..]
        );
    };

    rejects_orphan(
        "instance Index<Tensor.Mut<i64>, [Slice.Axis], Tensor.View<i64>> {\n\
             fn index _axes self = Tensor.freeze self\n\
         }\n0",
    );
    rejects_orphan(
        "instance IndexMut<Tensor<i64>, i64, i64> {\n\
             fn index_mut _k _v _self = ()\n\
         }\n0",
    );
    rejects_orphan(
        "instance Index<(i64 * i64), i64, i64> {\n\
             fn index _k _self = 0\n\
         }\n0",
    );

    // User Key type on std Tensor is accepted.
    emits(
        "record Key { i: i64 }\n\
         instance Copy<'a> => Index<Tensor<'a>, Key, 'a> {\n\
             fn index k self =\n\
                 let v = Tensor.view self\n\
                 deref (Tensor.at [k.i] (ref v))\n\
         }\n\
         let t = Tensor.of_array [3] [10, 20, 30]\n\
         t[Key { i: 1 }]",
    );

    // Built-in indexable override keeps `builtin_instance_override`.
    let builtin_err = analyze("instance Index<[i64], string, i64> { fn index _k _self = 0 }\n0")
        .unwrap_err()
        .into_data();
    assert_eq!(builtin_err.code, "E1016");
    assert_eq!(builtin_err.kind, Some("builtin_instance_override"));

    // Overlap between user instance and `std/Map.tz` reports at the user's `Index` span with
    // `declared_here` pointing to `std/Map.tz`.
    let map_src = "record K { v: i64 }\n\
                   instance Index<Map<K, i64>, K, i64> {\n\
                       fn index _k _self = 0\n\
                   }\n0";
    let overlap_err = analyze(map_src).unwrap_err().into_data();
    assert_eq!(overlap_err.code, "E1016");
    assert_eq!(overlap_err.kind, Some("overlapping_instance"));
    assert!(
        map_src
            .get(overlap_err.span.start..)
            .is_some_and(|tail| tail.starts_with("Index<Map<K, i64>")),
        "expected user span, got {:?}",
        overlap_err.span
    );
    assert!(
        overlap_err
            .related
            .iter()
            .any(|rel| rel.role == tsuzuri::diagnostic::RelatedRole::DeclaredHere),
        "expected DeclaredHere related note: {:?}",
        overlap_err.related
    );
}

fn run_main(tag: &str, source: &str) -> String {
    let dir = std::env::temp_dir().join(format!("tsuzuri-a38-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(&main_tz, source).unwrap();
    let mut first = None;
    for opt in ["-O0", "-O3"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["run", "--no-cache", opt])
            .arg(&main_tz)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{tag} {opt}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        if let Some(prev) = &first {
            assert_eq!(&text, prev, "{tag}: -O0 vs -O3 mismatch");
        } else {
            first = Some(text);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    first.unwrap()
}

#[test]
fn index_evaluates_the_base_before_the_key() {
    let prog = "\
record Foo { v: i64 }
instance Index<Foo, i64, i64> {
    fn index k self = self.v + deref k
}
def say :: string -> i64 -> i64 = \\label val ->
    do! IO.puts ($\"{label}\")
    val
def mk :: unit -> Foo = \\() ->
    do! IO.puts \"base\"
    Foo { v: 100 }
def arr :: unit -> [i64] = \\() ->
    do! IO.puts \"arr\"
    [10, 20, 30]
def pick { r } :: ref mut { r } Foo -> ref mut { r } Foo = \\foo ->
    do! IO.puts \"pick\"
    foo
def say_range :: i64 -> i64 -> Slice.Axis = \\a b ->
    do! IO.puts \"slice1\"
    Slice.range a b
def say_slice :: i64 -> Slice.Axis = \\i ->
    do! IO.puts \"slice2\"
    Slice.at i
def main :: unit -> i32 = \\() ->
    let a = (mk ())[say \"key\" 1]
    let mut foo = Foo { v: 200 }
    let b = (pick (ref mut foo))[say \"pkey\" 2]
    let t = Tensor.init [3, 2] (\\i -> i + 10)
    let sub = ref t[[say_range 0 2]][[say_slice 1]]
    let c = (arr ())[say \"akey\" 1]
    do! IO.puts ($\"{a}:{b}:{sub[[0]]}:{c}\")
    0
";
    let out = run_main("eval-read", prog);
    assert_eq!(
        out.trim(),
        "base\nkey\npick\npkey\nslice1\nslice2\narr\nakey\n101:202:12:20"
    );
}

/// A56: `key@[container]` evaluates the key before the container, in every lookup path
/// (an `Index` instance, a built-in array, an `Arena`), and an assignment evaluates its right
/// side, then the key, then the container.
#[test]
fn postfix_at_evaluates_the_key_before_the_container() {
    let prog = "\
record Foo { v: i64 }
instance Index<Foo, i64, i64> {
    fn index k self = self.v + deref k
}
instance IndexMut<Foo, i64, i64> {
    fn index_mut k x self =
        do! IO.puts \"body\"
        deref self = Foo { v: (deref k) * 100 + x }
}
record Node { value: i64, next: Maybe<Arena.Handle<Node>> }
def say :: string -> i64 -> i64 = \\label val ->
    do! IO.puts ($\"{label}\")
    val
def mk :: unit -> Foo = \\() ->
    do! IO.puts \"base\"
    Foo { v: 100 }
def arr :: unit -> [i64] = \\() ->
    do! IO.puts \"arr\"
    [10, 20, 30]
def pick { r } :: ref mut { r } Foo -> ref mut { r } Foo = \\foo ->
    do! IO.puts \"pick\"
    foo
def seen { r } :: string -> ref { r } Arena<Node> -> ref { r } Arena<Node> = \\label g ->
    do! IO.puts ($\"{label}\")
    g
def handle :: string -> Arena.Handle<Node> -> Arena.Handle<Node> = \\label h ->
    do! IO.puts ($\"{label}\")
    h
def main :: unit -> i32 = \\() ->
    let a = (say \"key\" 1)@[mk ()]
    let mut foo = Foo { v: 200 }
    let b = (say \"pkey\" 2)@[pick (ref mut foo)]
    let c = (say \"akey\" 1)@[arr ()]
    (say \"wkey\" 1)@[pick (ref mut foo)] = say \"rhs\" 7
    let v1 = foo.v
    (say \"ckey\" 3)@[pick (ref mut foo)] += say \"crhs\" 4
    let v2 = foo.v
    let mut i = 0
    i@[foo] = { i = 2; 7 }
    let v3 = foo.v
    let mut g: Arena<Node> = Arena.empty()
    let h = Arena.insert (Node { value: 5, next: Maybe.None }) (ref mut g)
    let d = ((handle \"hkey\" h)@[seen \"arena\" (ref g)]).value
    let none: Maybe<Arena.Handle<Node>> = Maybe.None
    let e = Maybe.or 6 (none?@[seen \"skipped\" (ref g)]?.value)
    let f = Maybe.or 6 ((Maybe.Some (handle \"okey\" h))?@[seen \"oarena\" (ref g)]?.value)
    let k = Maybe.or 6 ((handle \"pkey2\" h)?@[seen \"parena\" (ref g)]?.value)
    (handle \"gkey\" h)@[g].value = say \"grhs\" 8
    do! IO.puts ($\"{a}:{b}:{c}:{v1}:{v2}:{v3}:{d}:{e}:{f}:{k}:{h@[g].value}\")
    0
";
    let out = run_main("eval-postfix-at", prog);
    assert_eq!(
        out.trim(),
        "key\nbase\npkey\npick\nakey\narr\nrhs\nwkey\npick\nbody\nckey\npick\ncrhs\nbody\nbody\n\
         hkey\narena\nokey\noarena\npkey2\nparena\ngrhs\ngkey\n101:202:20:107:414:207:5:6:5:5:8"
    );
}

/// A56: a key that changes or redirects its container is evaluated before the container is
/// read, in every lookup path; a write evaluates its right side, then its key; and a removed
/// handle ends a `?@[` chain.
#[test]
fn postfix_at_reads_the_container_after_a_key_that_changes_it() {
    let prog = "\
record Foo { v: i64 }
instance Index<Foo, i64, i64> {
    fn index k self = self.v + deref k
}
instance IndexMut<Foo, i64, i64> {
    fn index_mut k x self = deref self = Foo { v: self.v + (deref k) * 100 + x }
}
record Node { value: i64, next: Maybe<Arena.Handle<Node>> }
def bump :: ref mut Foo -> i64 = \\foo ->
    deref foo = Foo { v: 1000 }
    5
def grow :: ref mut [i64] -> i64 = \\xs ->
    deref xs = [7, 8, 9]
    2
def note :: i64 -> ref mut i64 -> i64 = \\digit trace ->
    deref trace = deref trace * 10 + digit
    0
def main :: unit -> i32 = \\() ->
    let xs = [1, 2, 3]
    let ys = [4, 5, 6]
    let mut r = ref xs
    let redirected = { r = ref ys; 0 }@[deref r]
    let mut zs = [1, 2, 3]
    let grown = (grow (ref mut zs))@[zs]
    let mut foo = Foo { v: 1 }
    let read = (bump (ref mut foo))@[foo]
    foo = Foo { v: 1 }
    (bump (ref mut foo))@[foo] = 7
    let written = foo.v
    (bump (ref mut foo))@[foo] += 2
    let compound = foo.v
    let tens = [10, 20, 30]
    let mut i = 0
    let optional = Maybe.or 0 (i?@[{ i = 2; ref tens }])
    let mut j = 0
    let plain = j@[{ j = 1; tens }]
    let mut ws = [1, 2, 3]
    let mut trace = 0
    (note 1 (ref mut trace))@[ws] = 5 + note 2 (ref mut trace)
    let e = ref mut (note 3 (ref mut trace))@[ws]
    deref e = deref e + 1
    let mut g: Arena<Node> = Arena.empty()
    let c = Arena.insert (Node { value: 30, next: Maybe.None }) (ref mut g)
    let b = Arena.insert (Node { value: 20, next: Maybe.Some c }) (ref mut g)
    let a = Arena.insert (Node { value: 10, next: Maybe.Some b }) (ref mut g)
    let whole = Maybe.or 7 (a?@[g]?.next?@[g]?.next?@[g]?.value)
    let _gone = Arena.remove c (ref mut g)
    let cut = Maybe.or 7 (a?@[g]?.next?@[g]?.next?@[g]?.value)
    let gone = Maybe.or (-1) (c?@[g]?.value)
    do! IO.puts ($\"{redirected}:{grown}:{read}:{written}:{compound}:{optional}:{i}:{plain}:{j}:{trace}:{ws[0]}:{whole}:{cut}:{gone}\")
    0
";
    let out = run_main("eval-postfix-at-changes", prog);
    assert_eq!(out.trim(), "4:9:1005:1507:2507:10:2:10:1:213:6:30:7:-1");
}

#[test]
fn index_mut_evaluates_the_right_side_first() {
    let prog = "\
record Foo { v: i64 }
instance IndexMut<Foo, i64, i64> {
    fn index_mut k x self =
        do! IO.puts \"body\"
        deref self = Foo { v: (deref k) * 100 + x }
}
def say :: string -> i64 -> i64 = \\label val ->
    do! IO.puts ($\"{label}\")
    val
def pick { r } :: ref mut { r } Foo -> ref mut { r } Foo = \\foo ->
    do! IO.puts \"pick\"
    foo
def pick_array { r } :: ref mut { r } [i64] -> ref mut { r } [i64] = \\xs ->
    do! IO.puts \"pick_arr\"
    xs
def main :: unit -> i32 = \\() ->
    let mut foo = Foo { v: 0 }
    (pick (ref mut foo))[say \"key\" 1] = say \"rhs\" 7
    let v1 = foo.v
    let mut xs = [1, 2, 3]
    (deref (pick_array (ref mut xs)))[say \"akey\" 1] = say \"arhs\" 9
    foo[0] = say \"const_key_rhs\" 5
    let v2 = foo.v
    foo[say \"const_rhs_key\" 2] = 8
    let v3 = foo.v
    let mut i = 0
    foo[i] = { i = 2; 7 }
    let v4 = foo.v
    do! IO.puts ($\"{v1}:{xs[1]}:{v2}:{v3}:{v4}\")
    0
";
    let out = run_main("eval-write", prog);
    assert_eq!(
        out.trim(),
        "rhs\npick\nkey\nbody\narhs\npick_arr\nakey\nconst_key_rhs\nbody\nconst_rhs_key\nbody\nbody\n107:9:5:208:207"
    );

    // Moving local in RHS read by key becomes E1012 (`use_after_move`), matching built-in `xs[s.length] = s`.
    let check_e1012 = |source: &str, key_snip: &str| {
        let err = analyze(source).expect_err(source).into_data();
        assert_eq!(err.code, "E1012", "{source}\n{}", err.message);
        assert_eq!(err.kind, Some("use_after_move"), "{source}");
        assert!(
            source[err.span.start..].starts_with(key_snip),
            "{source}\nspan={:?}",
            &source[err.span.start..]
        );
        assert!(
            err.related
                .iter()
                .any(|r| r.role == tsuzuri::diagnostic::RelatedRole::MovedHere),
            "{source}\nrelated={:?}",
            err.related
        );
    };

    check_e1012(
        "record Boxed { items: [string] }\n\
         instance IndexMut<Boxed, i64, string> {\n\
             fn index_mut _k _v _self = ()\n\
         }\n\
         let mut b = Boxed { items: [] }\n\
         let s = \"abc\"\n\
         b[s.length] = s\n\
         0",
        "s.length",
    );

    check_e1012(
        "record Pair { n: i64, tag: string }\n\
         record PairBox { v: i64 }\n\
         instance IndexMut<PairBox, i64, Pair> {\n\
             fn index_mut _k _v _self = ()\n\
         }\n\
         let mut b = PairBox { v: 0 }\n\
         let x = Pair { n: 1, tag: \"hi\" }\n\
         b[x.n] = x\n\
         0",
        "x.n]",
    );

    check_e1012(
        "record Pair { n: i64, tag: string }\n\
         record PairBox { v: i64 }\n\
         instance IndexMut<PairBox, (i64 * i64), Pair> {\n\
             fn index_mut _k _v _self = ()\n\
         }\n\
         let mut b = PairBox { v: 0 }\n\
         let x = Pair { n: 1, tag: \"hi\" }\n\
         b[(x.n, 0)] = x\n\
         0",
        "x.n, 0",
    );

    // Key tuple moving `x` while RHS reads `x.n` is now accepted because RHS runs first!
    emits(
        "record Pair { n: i64, tag: string }\n\
         record IBox { v: i64 }\n\
         instance IndexMut<IBox, (Pair * i64), i64> {\n\
             fn index_mut _k x self = deref self = IBox { v: x }\n\
         }\n\
         let mut b = IBox { v: 0 }\n\
         let x = Pair { n: 42, tag: \"ok\" }\n\
         b[(x, 0)] = x.n\n\
         b.v",
    );
}

#[test]
fn index_key_reassigning_a_mutable_base_reference() {
    let prog = "\
record Foo { v: i64 }
instance Index<Foo, i64, i64> {
    fn index k self = self.v + deref k
}
instance IndexMut<Foo, i64, i64> {
    fn index_mut k x self = deref self = Foo { v: (deref k) * 10 + x }
}
def main :: unit -> i32 = \\() ->
    let a = Foo { v: 1 }
    let b = Foo { v: 7 }
    let mut r = ref a
    let read_val = (deref r)[{ r = ref b; 0 }]
    let mut m = Foo { v: 2 }
    let mut rm = ref mut m
    (deref rm)[rm.v - 1] = 5
    do! IO.puts ($\"{read_val}:{r.v}:{m.v}\")
    0
";
    let out = run_main("d9-mut-ref", prog);
    assert_eq!(out.trim(), "1:7:15");

    // D9: reassigning `r` inside the key of `IndexMut` is E1014 (`borrow_conflict`).
    let err = analyze(
        "record Foo { v: i64 }\n\
         instance IndexMut<Foo, i64, i64> {\n\
             fn index_mut _k x self = deref self = Foo { v: x }\n\
         }\n\
         let mut foo = Foo { v: 1 }\n\
         let mut other = Foo { v: 9 }\n\
         let mut r = ref mut foo\n\
         (deref r)[{ r = ref mut other; 0 }] = 5\n\
         foo.v + other.v",
    )
    .unwrap_err()
    .into_data();
    assert_eq!(err.code, "E1014");
    assert_eq!(err.kind, Some("borrow_conflict"));
}

#[test]
fn index_key_cannot_write_its_base() {
    let check_e1014 = |source: &str, key_access: &str| {
        let err = analyze(source).expect_err(source).into_data();
        assert_eq!(err.code, "E1014", "{source}\n{}", err.message);
        assert_eq!(err.kind, Some("borrow_conflict"), "{source}");
        assert!(
            source[err.span.start..].starts_with(key_access),
            "{source}\nspan={:?}",
            &source[err.span.start..]
        );
        assert!(
            err.related
                .iter()
                .any(|r| r.role == tsuzuri::diagnostic::RelatedRole::BorrowedHere),
            "{source}\nrelated={:?}",
            err.related
        );
    };

    // 1. Read key assigns to base.
    check_e1014(
        "record Foo { v: i64 }\n\
         instance Index<Foo, i64, i64> {\n\
             fn index k self = self.v + deref k\n\
         }\n\
         let mut foo = Foo { v: 1 }\n\
         foo[{ foo = Foo { v: 5 }; 0 }]",
        "foo = Foo",
    );

    // 2. Read key exclusively borrows base.
    check_e1014(
        r#"record Foo { v: i64 }
instance Index<Foo, i64, i64> {
    fn index k self = self.v + deref k
}
def bump :: ref mut Foo -> i64 = \f ->
    deref f = Foo { v: 50 }
    0
let mut foo = Foo { v: 1 }
foo[bump (ref mut foo)]"#,
        "(ref mut foo)",
    );

    // 3. Read key moves non-Copy base.
    check_e1014(
        "record Foo { s: string }\n\
         instance Index<Foo, i64, i64> {\n\
             fn index k self = self.s.length + deref k\n\
         }\n\
         def consume :: own Foo -> i64 = \\f -> f.s.length\n\
         let foo = Foo { s: \"abc\" }\n\
         foo[consume foo]",
        "foo]",
    );

    // 4. Write target key assigns to base.
    check_e1014(
        "record Foo { v: i64 }\n\
         instance IndexMut<Foo, i64, i64> {\n\
             fn index_mut _k x self = deref self = Foo { v: x }\n\
         }\n\
         let mut foo = Foo { v: 1 }\n\
         foo[{ foo = Foo { v: 5 }; 0 }] = 7\n\
         foo.v",
        "foo = Foo",
    );

    // 5. Target is `ref mut Foo` value (`let r = ref mut foo`) and key assigns `*r` (write & read).
    check_e1014(
        "record Foo { v: i64 }\n\
         instance IndexMut<Foo, i64, i64> {\n\
             fn index_mut _k x self = deref self = Foo { v: self.v * 100 + x }\n\
         }\n\
         let mut foo = Foo { v: 1 }\n\
         let r = ref mut foo\n\
         r[{ deref r = Foo { v: 5 }; 0 }] = 7\n\
         foo.v",
        "deref r = Foo",
    );

    check_e1014(
        "record Foo { v: i64 }\n\
         instance Index<Foo, i64, i64> {\n\
             fn index k self = self.v + deref k\n\
         }\n\
         let mut foo = Foo { v: 1 }\n\
         let r = ref mut foo\n\
         r[{ deref r = Foo { v: 5 }; 0 }]",
        "deref r = Foo",
    );
}

#[test]
fn index_key_may_read_its_base() {
    emits(
        "record Foo { v: i64 }\n\
         instance Index<Foo, i64, i64> {\n\
             fn index k self = self.v + deref k\n\
         }\n\
         instance IndexMut<Foo, i64, i64> {\n\
             fn index_mut k x self = deref self = Foo { v: (deref k) + x }\n\
         }\n\
         let mut foo = Foo { v: 1 }\n\
         let a = foo[foo.v]\n\
         foo[foo.v - 1] = 3\n\
         let t = Tensor.init [4] (\\i -> i + 10)\n\
         let last = t[[Tensor.count (Tensor.view (ref t)) - 1]]\n\
         a + foo.v + last",
    );

    // Direct place borrow of `foo.v` in `foo[foo.v] = 3` still lives through the call and conflicts
    // with the exclusive borrow of `foo`.
    rejects(
        "record Foo { v: i64 }\n\
         instance IndexMut<Foo, i64, i64> {\n\
             fn index_mut _k x self = deref self = Foo { v: x }\n\
         }\n\
         let mut foo = Foo { v: 1 }\n\
         foo[foo.v] = 3\n\
         foo.v",
        "E1014",
    );
}

#[test]
fn index_temporary_base_is_dropped_on_early_exit_in_key() {
    emits(
        r#"record Foo { tag: string }
instance Index<Foo, i64, i64> {
    fn index k self = self.tag.length + deref k
}
def mk :: i64 -> Foo
fn mk n = Foo { tag: $"item-{n}" }
def probe :: i64 -> i64 -> i64
fn probe n k =
    let huge = 9223372036854775807
    match (try (mk n)[@checked (k + huge)] with | e -> e) with
    | Result.Ok v -> v
    | Result.Error _ -> -1
probe 5 1"#,
    );
}

#[test]
fn index_simple_base_keeps_the_ir() {
    use tsuzuri::check::TypedExprKind;
    fn has_generated_index_local(expr: &tsuzuri::check::TypedExpr) -> bool {
        match &expr.kind {
            TypedExprKind::Block { bindings, result } => {
                bindings.iter().any(|(local, val)| {
                    local.name.starts_with("$index.") || has_generated_index_local(val)
                }) || has_generated_index_local(result)
            }
            TypedExprKind::Call(callee, args) => {
                has_generated_index_local(callee) || args.iter().any(has_generated_index_local)
            }
            TypedExprKind::Binary(_, a, b)
            | TypedExprKind::Assign(a, b)
            | TypedExprKind::Index(a, b) => {
                has_generated_index_local(a) || has_generated_index_local(b)
            }
            TypedExprKind::Unary(_, a)
            | TypedExprKind::Field(a, _)
            | TypedExprKind::Borrow(a, _)
            | TypedExprKind::BorrowOperand(a)
            | TypedExprKind::Dereference(a) => has_generated_index_local(a),
            _ => false,
        }
    }

    let source = "\
record Foo { v: i64 }
record Holder { f: Foo }
instance Index<Foo, i64, i64> {
    fn index k self = self.v + deref k
}
instance IndexMut<Foo, i64, string> {
    fn index_mut _k _s _self = ()
}
def mk :: i64 -> Foo
fn mk n = Foo { v: n }
def check_simple :: Foo -> Holder -> ref Foo -> i64 -> string -> i64
fn check_simple a h r i s =
    let mut m = Foo { v: 1 }
    m[i] = s
    m[0] = $\"x-{i}\"
    a[i] + h.f[i] + r[i] + (mk i)[0]
check_simple (Foo { v: 1 }) (Holder { f: Foo { v: 2 } }) (ref (Foo { v: 3 })) 0 \"hi\"
";
    let module = analyze(source).unwrap();
    let func = module
        .functions
        .iter()
        .find(|f| f.name.ends_with("check_simple"))
        .unwrap();
    assert!(
        !has_generated_index_local(&func.body),
        "expected zero $index.* locals in check_simple, got body: {:?}",
        func.body
    );
}

#[test]
fn index_view_requires_ref_and_absorbs_ref() {
    // Accepted forms: `ref t[[...]]`, implicit borrow in call args, chained `ref t[[...]][[...]]`,
    // `(ref t[[...]])[[3]]`, user region-bearing Output `ref h[0]`, and built-in `ref xs[1]` / slices.
    emits(
        r#"record R { r } { b: ref { r } [i64] }
record Holder { items: [i64] }
instance Index<Holder, i64, R> {
    fn index i self = R { b: ref self.items[(deref i)..] }
}
let t = Tensor.init [3, 4] (\i -> i * 10)
let v: Tensor.View<i64> = ref t[[Slice.all()]]
let rows = ref t[[Slice.range 1 3]]
let n1 = Tensor.count (ref t[[Slice.range 1 3]])
let n2 = Tensor.count (ref rows)
let m = Matrix.of_array 2 3 [1, 2, 3, 4, 5, 6]
let mv: MatrixView<i64> = ref m[(Slice.range 0 2, Slice.every 2)]
let ch: Tensor.View<i64> = ref t[[Slice.range 0 2]][[Slice.at 1]]
let elem = (ref t[[Slice.at 2]])[[3]]
let h = Holder { items: [10, 20, 30] }
let hr = ref h[1]
let mut xs = [1, 2, 3, 4]
let xr: ref i64 = ref xs[1]
let xs_s: ref [i64] = ref xs[1..3]
let xs_sum = (deref xr) + xs_s.length
let xs_m: ref mut [i64..] = ref mut xs[0..2]
Array.write 0 9 xs_m
Tensor.count (ref v) + n1 + n2 + MatrixView.rows mv + Tensor.count (ref ch) + elem + hr.b[0] + xs_sum"#,
    );

    // Edition 2026 symbolic `&t[[Slice.all()]]` is also absorbed into `Tensor.View`.
    let e2026 = tsuzuri::analyze_with_edition(
        "let t = Tensor.init [2, 3] (\\i -> i)\n\
         let v: Tensor.View<i64> = &t[[Slice.all()]]\n\
         Tensor.count (&v)",
        tsuzuri::syntax::Edition::E2026,
    )
    .expect("Edition 2026 &t[[...]]");
    assert!(tsuzuri::llvm::emit_target(&e2026, tsuzuri::llvm::Entry::Library, false).is_ok());

    // Tensor<ref i64> element read (declared Output is `'a`, not carrying loans) does NOT require `ref`.
    emits(
        r#"let x = 42
let t = Tensor.of_array [1] [ref x]
let r: ref i64 = t[0]
deref r"#,
    );

    // E1042 (`index_view_requires_ref`): uncovered view-returning Index calls.
    let check_req_ref = |source: &str| {
        let err = analyze(source).expect_err(source).into_data();
        assert_eq!(err.code, "E1042", "{source}\n{}", err.message);
        assert_eq!(err.kind, Some("index_view_requires_ref"), "{source}");
        assert_eq!(err.fixes.len(), 1, "{source}");
        assert_eq!(
            err.fixes[0].applicability,
            tsuzuri::diagnostic::Applicability::Certain,
            "{source}"
        );
    };

    check_req_ref(
        "let t = Tensor.init [2, 2] (\\i -> i)\nlet v = t[[Slice.all()]]\nTensor.count (ref v)",
    );
    check_req_ref(
        "let m = Matrix.of_array 2 2 [1, 2, 3, 4]\nlet mv = m[(Slice.all(), Slice.all())]\nMatrixView.rows mv",
    );
    check_req_ref(
        "let t = Tensor.init [2, 2] (\\i -> i)\nlet axes = [Slice.all()]\nlet v = t[axes]\nTensor.count (ref v)",
    );
    check_req_ref("let t = Tensor.init [2, 2] (\\i -> i)\nTensor.count t[[Slice.all()]]");
    check_req_ref("let t = Tensor.init [3, 2] (\\i -> i)\nt[[Slice.range 1 3]][[1, 0]]");
    check_req_ref(
        "def pass { r } :: Tensor.View<i64> { r } -> Tensor.View<i64> { r } = \\v -> v\n\
         let t = Tensor.init [2, 2] (\\i -> i)\n\
         let v = ref (pass t[[Slice.all()]])\n\
         0",
    );
    check_req_ref(
        "record R { r } { b: ref { r } [i64] }\n\
         record Holder { items: [i64] }\n\
         instance Index<Holder, i64, R> {\n\
             fn index i self = R { b: ref self.items[(deref i)..] }\n\
         }\n\
         let h = Holder { items: [1, 2] }\n\
         let r = h[0]\n\
         r.b[0]",
    );

    // E1042 (`index_view_not_writable`): `ref mut` on a shared-borrow Index window.
    let mut_err = analyze(
        "let mut t = Tensor.init [2, 2] (\\i -> i)\n\
         let v = ref mut t[[Slice.all()]]\n\
         0",
    )
    .unwrap_err()
    .into_data();
    assert_eq!(mut_err.code, "E1042");
    assert_eq!(mut_err.kind, Some("index_view_not_writable"));
    assert_eq!(mut_err.fixes.len(), 1);
    assert_eq!(
        mut_err.fixes[0].applicability,
        tsuzuri::diagnostic::Applicability::Likely
    );

    // E1003 (`index_ref_on_value`): `ref` on a value-returning Index.
    let check_ref_on_val = |source: &str, expect_window_help: bool| {
        let err = analyze(source).expect_err(source).into_data();
        assert_eq!(err.code, "E1003", "{source}\n{}", err.message);
        assert_eq!(err.kind, Some("index_ref_on_value"), "{source}");
        if expect_window_help {
            assert!(
                err.help
                    .as_deref()
                    .unwrap_or("")
                    .contains("(ref t[[...]])[[...]]"),
                "{source}\nhelp={:?}",
                err.help
            );
        }
    };

    check_ref_on_val(
        "def f :: ref i64 -> i64 = \\x -> deref x\n\
         let t = Tensor.init [2, 3] (\\i -> i)\n\
         f (ref t[[1, 2]])",
        false,
    );
    check_ref_on_val(
        "let t = Tensor.of_array [3] [10, 20, 30]\n\
         let mask = Tensor.of_array [3] [true, false, true]\n\
         let sub = ref t[mask]\n\
         0",
        false,
    );
    check_ref_on_val(
        "let mp = Map.empty() |> Map.insert \"tea\" 3\n\
         let r = ref mp[\"tea\"]\n\
         0",
        false,
    );
    check_ref_on_val(
        "let t = Tensor.init [3, 4] (\\i -> i)\n\
         let x = ref t[[Slice.at 2]][[3]]\n\
         x",
        true,
    );
}

#[test]
fn index_ambiguous_candidates_report_e1043() {
    for order in [false, true] {
        let inst_a = "instance Index<Foo, i8, string> { fn index _k _self = \"i8\" }";
        let inst_b = "instance Index<Foo, i16, string> { fn index _k _self = \"i16\" }";
        let (first, second) = if order {
            (inst_b, inst_a)
        } else {
            (inst_a, inst_b)
        };
        let src =
            format!("record Foo {{ v: i64 }}\n{first}\n{second}\nlet f = Foo {{ v: 1 }}\nf[1]");
        let err = analyze(&src).unwrap_err().into_data();
        assert_eq!(err.code, "E1043", "{src}");
        assert_eq!(err.kind, Some("ambiguous_instance_candidates"));
        assert_eq!(err.related.len(), 2, "{src}\n{:?}", err.related);

        // Concrete suffix disambiguates cleanly regardless of declaration order.
        let ok_src =
            format!("record Foo {{ v: i64 }}\n{first}\n{second}\nlet f = Foo {{ v: 1 }}\nf[1i16]");
        emits(&ok_src);
    }

    // Open lambda parameter `\k -> t[k]` reports E1043; annotated `\(k: [i64]) -> t[k]` succeeds.
    let open_err = analyze(
        "let t = Tensor.init [2, 2] (\\i -> i)\n\
         let f = \\k -> t[k]\n\
         f [1, 1]",
    )
    .unwrap_err()
    .into_data();
    assert_eq!(open_err.code, "E1043");
    assert_eq!(open_err.kind, Some("ambiguous_instance_candidates"));

    emits(
        "let t = Tensor.init [2, 2] (\\i -> i)\n\
         let f = \\(k: [i64]) -> t[k]\n\
         f [1, 1]",
    );

    // IndexMut ambiguous candidates also report E1043.
    let mut_err = analyze(
        "record Foo { v: i64 }\n\
         instance IndexMut<Foo, i8, i64> { fn index_mut _k x self = deref self = Foo { v: x } }\n\
         instance IndexMut<Foo, i16, i64> { fn index_mut _k x self = deref self = Foo { v: x } }\n\
         let mut f = Foo { v: 0 }\n\
         f[1] = 7\n\
         f.v",
    )
    .unwrap_err()
    .into_data();
    assert_eq!(mut_err.code, "E1043");
    assert_eq!(mut_err.kind, Some("ambiguous_instance_candidates"));
}

#[test]
fn index_view_requires_ref_fix_is_certain_and_check_clean() {
    let dir = std::env::temp_dir().join(format!("tsuzuri-nc16-fix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(
        &main_tz,
        r#"def main :: unit -> i32 = \() ->
    let t = Tensor.init [3, 4] (\i -> i * 10)
    let rows = t[[Slice.range 1 3]]
    let n = Tensor.count t[[Slice.all()]]
    (Tensor.count rows + n - 20) as i32
"#,
    )
    .unwrap();
    let json_out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["check", "--json"])
        .arg(&main_tz)
        .output()
        .unwrap();
    assert!(!json_out.status.success());
    let json_str = format!(
        "{}{}",
        String::from_utf8_lossy(&json_out.stdout),
        String::from_utf8_lossy(&json_out.stderr)
    );
    assert!(json_str.contains("\"code\":\"E1042\""), "{json_str}");
    assert!(
        json_str.contains("\"kind\":\"index_view_requires_ref\""),
        "{json_str}"
    );
    assert!(
        json_str.contains("\"applicability\":\"certain\""),
        "{json_str}"
    );

    let fix_out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("fix")
        .arg(&main_tz)
        .output()
        .unwrap();
    assert!(
        fix_out.status.success(),
        "tsuzuri fix failed:\n{}\n{}",
        String::from_utf8_lossy(&fix_out.stdout),
        String::from_utf8_lossy(&fix_out.stderr)
    );
    let check_out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("check")
        .arg(&main_tz)
        .output()
        .unwrap();
    assert!(
        check_out.status.success(),
        "tsuzuri check after fix failed:\n{}\n{}",
        String::from_utf8_lossy(&check_out.stdout),
        String::from_utf8_lossy(&check_out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nc20_index_borrow_mut_windows_chains_and_indexed_compound_assign() {
    use tsuzuri::syntax::Edition;
    use tsuzuri::{analyze_with_edition, llvm};

    let check_err = |src: &str, edition: Edition, code: &str| {
        let err = analyze_with_edition(src, edition)
            .expect_err(src)
            .into_data();
        assert_eq!(err.code, code, "{src}\n{err:?}");
        err
    };

    // 1. `ref mut t[[Slice.Sel...]]` and 2028 `ref mut t[1..2, ..]` produce `Tensor.Mut`,
    //    field base in 2027 works while leaving sibling field readable, and `Mut` base is reusable after sub-window dies.
    let ok_2028 = "\
record Model { w: Tensor<f64>, b: Tensor<f64> }
def main :: unit -> i32 = \\() ->
    let mut t = Tensor.init [3, 4] (\\i -> i as f64)
    let mut w: Tensor.Mut<f64> = ref mut t[0..1, ..]
    Tensor.fill 9.0 (ref mut w)
    t[2, ..] *= 2.0
    t[2, 3] -= 1.0
    t[^0, 0] += 0.5
    t[^0, ..] += 1.0
    let mut inferred = Tensor.zeros [4]
    inferred[[0]] += 1.5
    let mut model = Model { w: Tensor.zeros [2, 2], b: Tensor.ones [2] }
    let mut mw = ref mut model.w[[Slice.Sel.Whole, Slice.Sel.Whole]]
    let sib = Tensor.sum (Tensor.view (ref model.b))
    Tensor.fill sib (ref mut mw)
    let mut raw = [1.0, 2.0, 3.0, 4.0]
    let mut m = Tensor.borrow_mut [2, 2] (ref mut raw)
    let mut sub = ref mut m[0..0, ..]
    Tensor.fill 7.0 (ref mut sub)
    (deref (ref mut m))[1, 1] += 5.0
    let mut w2 = ref mut t[1..2, ..]
    let mut w3 = ref mut w2[0, ..]
    Tensor.fill 3.0 (ref mut w3)
    w2[1, ..] += 1.0
    let mut cplx = Tensor.of_array [2] [Complex.of 1.0 2.0, Complex.of 3.0 4.0]
    cplx[0..1] += Complex.of 0.5 (-0.5)
    let mut ov = Tensor.init [5] (\\i -> i * 10)
    let snap_v = ref ov[..^1]
    let prev = Tensor.own (ref snap_v)
    ov[1..] += prev
    0i32
";
    let module = analyze_with_edition(ok_2028, Edition::E2028).expect("valid 2028 NC20 program");
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Console, wasm).unwrap();
        assert!(llvm::duplicate_declarations(&ir).is_empty());
    }

    // 2. Field base in edition 2026 rejected with E1014 (`mutate_immutable_value`), and using `model` while `mw` lives is E1014.
    let e26_field = check_err(
        "record Model { w: Tensor<f64>, b: Tensor<f64> }\nlet mut model = Model { w: Tensor.zeros [2, 2], b: Tensor.ones [2] }\nlet mut mw = ref mut model.w[[Slice.Sel.Whole]]\nTensor.fill 1.0 (ref mut mw)\n0",
        Edition::E2026,
        "E1014",
    );
    assert_eq!(e26_field.kind, Some("mutate_immutable_value"));

    let model_live = check_err(
        "record Model { w: Tensor<f64>, b: Tensor<f64> }\ndef main :: unit -> i32 = \\() ->\n    let mut model = Model { w: Tensor.zeros [2, 2], b: Tensor.ones [2] }\n    let mut mw = ref mut model.w[[Slice.Sel.Whole]]\n    let _v = Tensor.view (ref model.w)\n    Tensor.fill 1.0 (ref mut mw)\n    0i32\n",
        Edition::E2027,
        "E1014",
    );
    assert_eq!(model_live.kind, Some("borrow_conflict"));

    // 3. Temporary base, immutable local, shared ref, element path, Drop.drop root, live window conflict.
    check_err(
        "def mk :: i64 -> Tensor<f64> = \\n -> Tensor.zeros [n]\ndef main :: unit -> i32 = \\() ->\n    let _w = ref mut (mk 4)[1..2]\n    0i32\n",
        Edition::E2028,
        "E1013",
    );
    check_err(
        "def main :: unit -> i32 = \\() ->\n    let t: Tensor<f64> = Tensor.zeros [4, 4]\n    let _w = ref mut t[1..2, ..]\n    0i32\n",
        Edition::E2028,
        "E1014",
    );
    check_err(
        "def f :: ref Tensor<f64> -> unit = \\t -> { let _w = ref mut t[1..2]; () }\n0",
        Edition::E2028,
        "E1014",
    );
    check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut ts: [|Tensor<f64>|] = [|Tensor.zeros [4]|]\n    let _w = ref mut ts[0][1..2]\n    0i32\n",
        Edition::E2028,
        "E1014",
    );
    analyze_with_edition(
        "def main :: unit -> i32 = \\() ->\n    let mut ts: [Tensor<f64>] = [Tensor.zeros [4]]\n    let _w = ref mut ts[0][1..2]\n    0i32\n",
        Edition::E2028,
    )
    .expect("A51 allows exclusive window on array element");
    check_err(
        "record Holder { t: Tensor<f64> }\ninstance Drop<Holder> {\n    fn drop self =\n        let _w = ref mut self.t[[Slice.Sel.Whole]]\n        ()\n}\n0",
        Edition::E2027,
        "E1012",
    );
    check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4]\n    let mut w = ref mut t[1..2]\n    let _n = Tensor.as_array (ref t)\n    Tensor.fill 1.0 (ref mut w)\n    0i32\n",
        Edition::E2028,
        "E1014",
    );

    // 4. Key reading base is allowed; key mutating base is E1014 (`borrow_conflict`).
    analyze_with_edition(
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    let mut w = ref mut t[0 ..< (Tensor.as_array (ref t)).length / 8, ..]\n    Tensor.fill 1.0 (ref mut w)\n    0i32\n",
        Edition::E2028,
    )
    .expect("key may read base");
    let key_mut = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    let _w = ref mut t[{ t = Tensor.zeros [4, 4]; 1 }..2, ..]\n    0i32\n",
        Edition::E2028,
        "E1014",
    );
    assert_eq!(key_mut.kind, Some("borrow_conflict"));

    // 5. Mask & `[Slice.Axis]` keys.
    let mask_ref = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4]\n    let mask = Tensor.of_array [4] [true, false, true, false]\n    let _w = ref mut t[mask]\n    0i32\n",
        Edition::E2028,
        "E1003",
    );
    assert_eq!(mask_ref.kind, Some("index_ref_on_value"));

    let axis_ref = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    let _w = ref mut t[[Slice.range 1 3]]\n    0i32\n",
        Edition::E2028,
        "E1042",
    );
    assert_eq!(axis_ref.kind, Some("index_view_not_writable"));
    assert_eq!(
        axis_ref.help.as_deref(),
        Some(
            "use Slice.Sel keys for a writable window, for example 'ref mut t[1..<3, ..]' in edition 2028"
        )
    );

    let mask_assign = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4]\n    let mask = Tensor.of_array [4] [true, false, true, false]\n    t[mask] += 1.0\n    0i32\n",
        Edition::E2028,
        "E1005",
    );
    assert_eq!(mask_assign.kind, Some("no_instance"));
    assert_eq!(
        mask_assign.help.as_deref(),
        Some("a mask or a list of positions selects copies; '+=' needs positions, ranges or '..'")
    );

    // 6. Chained writable windows (D14).
    let chain_ref_mut = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    let _w = ref mut t[1..3, ..][0, ..]\n    0i32\n",
        Edition::E2028,
        "E1013",
    );
    assert_eq!(chain_ref_mut.kind, Some("borrow_of_temporary"));
    assert_eq!(
        chain_ref_mut.help.as_deref(),
        Some(
            "bind the inner window first: 'let mut w = ref mut t[1..3, ..]', then 'ref mut w[0, ..]'"
        )
    );

    let chain_range_assign = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    t[1..3, ..][0, ..] += 1.0\n    0i32\n",
        Edition::E2028,
        "E0002",
    );
    assert_eq!(chain_range_assign.kind, Some("slice_must_be_borrowed"));

    let chain_long_assign = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    let a = [Slice.Sel.Whole, Slice.Sel.Whole]\n    let b = [Slice.Sel.Whole, Slice.Sel.Whole]\n    t[a][b] += 1.0\n    0i32\n",
        Edition::E2027,
        "E1013",
    );
    assert_eq!(chain_long_assign.kind, Some("borrow_of_temporary"));
    assert_eq!(
        chain_long_assign.help.as_deref(),
        Some("bind the inner window first: 'let mut w = ref mut t[a]', then 'w[b] += ...'")
    );

    let chain_long_ref = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    let a = [Slice.Sel.Whole, Slice.Sel.Whole]\n    let b = [Slice.Sel.Whole, Slice.Sel.Whole]\n    let _w = ref mut t[a][b]\n    0i32\n",
        Edition::E2027,
        "E1013",
    );
    assert_eq!(
        chain_long_ref.help.as_deref(),
        Some("bind the inner window first: 'let mut w = ref mut t[a]', then 'ref mut w[b]'")
    );

    let builtin_elem_base = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut ts: [|Tensor<f64>|] = [|Tensor.zeros [4, 4]|]\n    ts[0][[1, 2]] += 1.0\n    0i32\n",
        Edition::E2027,
        "E1014",
    );
    assert_eq!(builtin_elem_base.kind, Some("mutate_immutable_value"));
    analyze_with_edition(
        "def main :: unit -> i32 = \\() ->\n    let mut ts: [Tensor<f64>] = [Tensor.zeros [4, 4]]\n    ts[0][[1, 2]] += 1.0\n    0i32\n",
        Edition::E2027,
    )
    .expect("A51 allows indexed compound assignment on array element");

    let chain_axis_inner = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    let b = [Slice.Sel.Whole]\n    t[[Slice.range 1 3]][b] += 1.0\n    0i32\n",
        Edition::E2027,
        "E1042",
    );
    assert_eq!(chain_axis_inner.kind, Some("index_view_not_writable"));
    assert_eq!(
        chain_axis_inner.help.as_deref(),
        Some(
            "use Slice.Sel keys for a writable window, for example 'ref mut t[1..<3, ..]' in edition 2028"
        )
    );

    let chain_val_inner = check_err(
        "\
record Row { xs: [i64] }
record Grid { rows: [Row] }
instance Index<Grid, i64, Row> { fn index i self = self.rows[deref i] }
instance Index<Row, i64, i64> { fn index j self = self.xs[deref j] }
instance IndexMut<Row, i64, i64> { fn index_mut j v self = self.xs[deref j] = v }
def main :: unit -> i32 = \\() ->
    let mut g = Grid { rows: [Row { xs: [1, 2] }] }
    g[0][1] += 5
    0i32
",
        Edition::E2027,
        "E1013",
    );
    assert_eq!(chain_val_inner.kind, Some("borrow_of_temporary"));
    assert_eq!(chain_val_inner.help, None);

    // 7. Element type checks (`Complex<f64>` element -> E1005 compound_assign_unsupported_target; `f64` `%=` -> E1005 Rem<f64>).
    let cplx_elem = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t = Tensor.of_array [2] [Complex.of 1.0 2.0, Complex.of 3.0 4.0]\n    t[[0]] += Complex.of 1.0 0.0\n    0i32\n",
        Edition::E2027,
        "E1005",
    );
    assert_eq!(cplx_elem.kind, Some("compound_assign_unsupported_target"));
    assert_eq!(
        cplx_elem.message,
        "'+=' on an element of type Complex<f64> is not available"
    );
    assert_eq!(cplx_elem.help.as_deref(), Some("write 't[k] = t[k] + e'"));

    let f64_rem_elem = check_err(
        "def main :: unit -> i32 = \\() ->\n    let mut t = Tensor.zeros [2]\n    t[[0]] %= 2.0\n    0i32\n",
        Edition::E2027,
        "E1005",
    );
    assert_eq!(f64_rem_elem.kind, Some("no_instance"));
    assert!(f64_rem_elem.message.contains("Rem<f64>"));

    // 8. Overlapping window (`a[1..] += ref a[..^1]` on both `Tensor` and `Tensor.Mut`), plus `$k` and `$e` guards!
    for overlap_src in [
        "def main :: unit -> i32 = \\() ->\n    let mut a = Tensor.init [5] (\\i -> i * 10)\n    a[1..] += ref a[..^1]\n    0i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut raw = [0, 10, 20, 30, 40]\n    let mut m = Tensor.borrow_mut [5] (ref mut raw)\n    m[1..] += ref m[..^1]\n    0i32\n",
    ] {
        let ov = check_err(overlap_src, Edition::E2028, "E1014");
        assert_eq!(ov.kind, Some("borrow_conflict"), "{overlap_src}");
        assert!(
            ov.help
                .as_deref()
                .is_some_and(|h| h.contains("Tensor.own") && h.contains("Tensor.clone")),
            "{overlap_src}: {ov:?}"
        );
    }

    for guard_src in [
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    let u: Tensor<f64> = Tensor.ones [3, 4]\n    t[1..3, ..] += { t = Tensor.zeros [1]; u }\n    0i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    let u: Tensor<f64> = Tensor.ones [3, 4]\n    t[1..3, ..] += { t = Tensor.zeros [1]; ref u }\n    0i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    let u: Tensor<f64> = Tensor.ones [4]\n    t[{ t = Tensor.zeros [4, 4]; 1 }, ..] += u\n    0i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    t[{ t = Tensor.zeros [4, 4]; 1 }, 2] += 1.0\n    0i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4, 4]\n    t[1, 2] += { t = Tensor.zeros [4, 4]; 1.0 }\n    0i32\n",
    ] {
        let g = check_err(guard_src, Edition::E2028, "E1014");
        assert_eq!(g.kind, Some("borrow_conflict"), "{guard_src}\n{g:?}");
    }

    // Step 0 in `IndexBorrowMut` traps at runtime.
    let dir = std::env::temp_dir().join(format!("tsuzuri-nc20-step0-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Tsuzuri.toml"),
        "[package]\nname = \"step0\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("Main.tz"),
        "def main :: unit -> i32 = \\() ->\n    let mut t: Tensor<f64> = Tensor.zeros [4]\n    let zero = 0\n    let _w = ref mut t[0..zero..2]\n    0i32\n",
    )
    .unwrap();
    let exe = dir.join(if cfg!(windows) { "step0.exe" } else { "step0" });
    let build = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["build", "-O0", "-o"])
        .arg(&exe)
        .arg(&dir)
        .output()
        .unwrap();
    assert!(build.status.success());
    let out = std::process::Command::new(&exe).output().unwrap();
    assert!(!out.status.success(), "step 0 must trap");
    let _ = std::fs::remove_dir_all(&dir);
}

/// G86: a container that is an element of a built-in container behind a `let mut` reference is
/// read before a key that redirects the reference, in every path that writes through it
/// (`IndexMut` compound and plain assignment, `Arena`, a Tensor window, element and borrow),
/// and so is an `Arena` that the reference refers to itself (`(deref ra)[key]`,
/// `rg.nodes[key]`). The expected values are worked out by hand from "base, then key": each
/// write lands in the container that the reference had before the key (`Foo` stores
/// `key * 1000 + value`).
#[test]
fn index_mut_base_is_read_before_a_key_that_redirects_its_reference() {
    let prog = r#"record Foo { v: i64 }
instance Index<Foo, i64, i64> {
    fn index k self = self.v + deref k
}
instance IndexMut<Foo, i64, i64> {
    fn index_mut k x self = deref self = Foo { v: (deref k) * 1000 + x }
}
record Node { value: i64 }
record Graph { nodes: Arena<Node> }
def id :: i64 -> i64 = \n -> n
def main :: unit -> i32 = \() ->
    let n = id 0
    let mut fs = [Foo { v: 1 }, Foo { v: 2 }]
    let mut gs = [Foo { v: 4 }, Foo { v: 5 }]
    let mut r = ref mut fs
    (deref r)[0][{ r = ref mut gs; 0 }] += 50
    (deref r)[{ r = ref mut fs; 1 }][n] += 7
    (deref r)[{ r = ref mut gs; 1 }][n] = 9
    (deref r)[n][{ r = ref mut fs; 3 }] = 8
    do! IO.puts ($"{fs[0].v} {fs[1].v} {gs[0].v} {gs[1].v}")
    let mut a: Arena<Node> = Arena.empty()
    let mut b: Arena<Node> = Arena.empty()
    let ha = Arena.insert (Node { value: 1 }) (ref mut a)
    let hb = Arena.insert (Node { value: 4 }) (ref mut b)
    let mut ga = [Graph { nodes: a }]
    let mut gb = [Graph { nodes: b }]
    let mut rg = ref mut ga
    (deref rg)[{ rg = ref mut gb; 0 }].nodes[ha].value += 50
    (deref rg)[0].nodes[{ rg = ref mut ga; hb }].value += 70
    do! IO.puts ($"{ga[0].nodes[ha].value} {gb[0].nodes[hb].value}")
    let mut ta = [Tensor.init [2, 2] (\i -> i + 1)]
    let mut tb = [Tensor.init [2, 2] (\i -> i + 11)]
    let mut rt = ref mut ta
    (deref rt)[0][{ rt = ref mut tb; 0 }, ..] += 100
    (deref rt)[0][{ rt = ref mut ta; 1 }, 1] += 1000
    let mut w = ref mut (deref rt)[0][[Slice.Sel.Item (Slice.Pos.Front ({ rt = ref mut tb; 1 })), Slice.Sel.Whole]]
    w += 5
    let sa = Tensor.sum (Tensor.view (ref ta[0]))
    let sb = Tensor.sum (Tensor.view (ref tb[0]))
    do! IO.puts ($"{ta[0][0, 0]} {ta[0][1, 0]} {ta[0][1, 1]} {tb[0][0, 0]} {tb[0][1, 1]} {sa} {sb}")
    0
"#;
    let out = run_main("g86-redirect", prog);
    assert_eq!(out.trim(), "51 9 3008 12\n51 74\n101 8 9 11 1014 220 1050");

    let arena = r#"record Node { value: i64 }
record Graph { nodes: Arena<Node> }
def main :: unit -> i32 = \() ->
    let mut a: Arena<Node> = Arena.empty()
    let mut b: Arena<Node> = Arena.empty()
    let ha = Arena.insert (Node { value: 1 }) (ref mut a)
    let hb = Arena.insert (Node { value: 4 }) (ref mut b)
    let mut ra = ref mut a
    (deref ra)[{ ra = ref mut b; ha }].value += 50
    (deref ra)[{ ra = ref mut a; hb }].value = 9
    do! IO.puts ($"{a[ha].value} {b[hb].value}")
    let mut ga = Graph { nodes: a }
    let mut gb = Graph { nodes: b }
    let mut rg = ref mut ga
    rg.nodes[{ rg = ref mut gb; ha }].value += 70
    do! IO.puts ($"{ga.nodes[ha].value} {gb.nodes[hb].value}")
    0
"#;
    let out = run_main("g86-arena", arena);
    assert_eq!(out.trim(), "51 9\n121 9");

    // The handle of `b` is looked up in `a`, the arena of before the key: the lookup traps
    // (a handle belongs to its arena) and `b` is not updated.
    let dir = std::env::temp_dir().join(format!("tsuzuri-g86-arena-trap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(
        &main_tz,
        r#"record Node { value: i64 }
def main :: unit -> i32 = \() ->
    let mut a: Arena<Node> = Arena.empty()
    let mut b: Arena<Node> = Arena.empty()
    let ha = Arena.insert (Node { value: 1 }) (ref mut a)
    let hb = Arena.insert (Node { value: 4 }) (ref mut b)
    let mut ra = ref mut a
    do! IO.puts "before"
    (deref ra)[{ ra = ref mut b; hb }].value += 50
    do! IO.puts ($"after {a[ha].value} {b[hb].value}")
    0
"#,
    )
    .unwrap();
    for opt in ["-O0", "-O3"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["run", "--no-cache", opt])
            .arg(&main_tz)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{opt}: the lookup must trap");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
            "before\n",
            "{opt}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// G86: the pin of an index target is safe because its local carries the loan of the old
/// target until the write. A key that replaces the old owner after it redirects the reference,
/// and a replacement of the owner while a pinned window or element borrow is alive, are
/// `E1014`; a conflict with the pin itself names the key.
#[test]
fn gd72_reborrows_exclusive_references_in_index_mut_and_compound_assign() {
    let base_src = r#"
record Grid { cells: [i64] }
instance IndexMut<Grid, i64, i64> {
    fn index_mut key value self = self.cells[deref key] = value
}
instance Index<Grid, i64, i64> {
    fn index key self = self.cells[deref key]
}
instance AddAssign<Grid, i64> {
    fn add_assign rhs self = self.cells[0] = self.cells[0] + deref rhs
}
record Held {r} { grid: ref mut {r} Grid, tag: i64 }

def writes :: ref mut Grid -> ref mut Grid = \g ->
    g[0] = 9
    g[1] += 3
    1@[g] = g[0] + g[1]
    for i in 0 ..< 2 do g[i] += 1
    deref g += 5
    g

def same :: ref mut Held -> ref mut Held = \h -> h

def held :: ref mut Held -> unit = \h ->
    h.grid[0] = 4
    h.grid[1] += 2
    deref h.grid += 1
    let q = same h
    deref q.grid += 1

def rows :: ref mut Tensor<i64> -> i64 = \t ->
    t[0, 0] = 1
    t[0, ..] += 10
    let mut top = ref mut t[0, ..]
    top[1] = 20
    let mut low = ref mut t[1, ..]
    low[0] = 30
    deref t += 1
    t[0, 0] + t[0, 1] + t[1, 0] + t[1, 1]
"#;
    let main_src = format!(
        "{base_src}
def main :: unit -> i32 = \\() ->
    let mut grid = Grid {{ cells: [1i64, 2] }}
    let kept = writes (ref mut grid)
    kept[1] += 1
    do! IO.puts $\"{{grid.cells[0]}} {{grid.cells[1]}}\"
    let mut h = Held {{ grid: ref mut grid, tag: 1 }}
    held (ref mut h)
    do! IO.puts $\"{{grid.cells[0]}} {{grid.cells[1]}}\"
    let mut slot = Some (ref mut grid)
    match ref mut slot with
    | Some g -> {{ 0@[g] = 6; (ref mut g)[0] += 1; g[1] += 1; (g[1], _) = (g[1] * 2, 0i64) }}
    | None -> ()
    do! IO.puts $\"{{grid.cells[0]}} {{grid.cells[1]}}\"
    let mut t = Tensor.of_array [2, 2] [0i64, 0, 0, 0]
    do! IO.puts $\"{{rows (ref mut t)}}\"
    let mut cell = Some (ref mut t)
    match ref mut cell with
    | Some u -> {{ u[0, 0] = 5; u[1, ..] += 2 }}
    | None -> ()
    do! IO.puts $\"{{t[0, 0]}} {{t[1, 0]}} {{t[1, 1]}}\"
    0
"
    );
    let out = run_main("gd72", &main_src);
    assert_eq!(out, "15 16\n6 18\n7 38\n65\n5 33 3\n");

    // Rejections (must use `Edition::LATEST` so element assignment reaches borrow checking).
    for (extra, expected_code) in [
        (
            "def alive :: ref mut Grid -> i64 = \\g ->\n    let v = ref g.cells\n    g[0] = 9\n    v[0]\n",
            "E1014",
        ),
        (
            "def reborrowed :: ref mut Grid -> unit = \\g ->\n    let v = ref mut g\n    g[0] += 9\n    v[0] = 1\n",
            "E1014",
        ),
        (
            "def moved :: ref mut Grid -> unit = \\g ->\n    let v = g\n    g[0] = 9\n    v[0] = 1\n",
            "E1012",
        ),
        (
            "def shared :: ref Grid -> unit = \\g -> g[0] = 9\n",
            "E1014",
        ),
        (
            "def shared_inside :: ref mut Maybe<ref Grid> -> unit = \\slot ->\n    match slot with\n    | Some g -> g[0] = 9\n    | None -> ()\n",
            "E1014",
        ),
        (
            "def two_rows :: ref mut Tensor<i64> -> unit = \\t ->\n    let mut a = ref mut t[0, ..]\n    let mut b = ref mut t[1, ..]\n    a[0] = 1\n    b[0] = 2\n",
            "E1014",
        ),
        (
            "def held_call :: ref mut Held -> unit = \\h ->\n    deref (same h).grid += 1\n",
            "E1014",
        ),
    ] {
        let src = format!("{base_src}\n{extra}\n0\n");
        let err =
            tsuzuri::analyze_with_edition(&src, tsuzuri::syntax::Edition::LATEST).expect_err(extra);
        assert_eq!(err.code, expected_code, "{extra}\n{}", err.message);
    }
}

#[test]
fn pinned_index_mut_base_keeps_the_loan_of_its_old_target() {
    let foo = "record Foo { v: i64 }
instance Index<Foo, i64, i64> {
    fn index k self = self.v + deref k
}
instance IndexMut<Foo, i64, i64> {
    fn index_mut k x self = deref self = Foo { v: (deref k) * 1000 + x }
}
";
    let nodes = "record Node { value: i64 }
record Graph { nodes: Arena<Node> }
let mut a: Arena<Node> = Arena.empty()
let mut b: Arena<Node> = Arena.empty()
let ha = Arena.insert (Node { value: 1 }) (ref mut a)
let hb = Arena.insert (Node { value: 4 }) (ref mut b)
";
    for source in [
        // An `IndexMut` element: the key replaces the old array.
        format!(
            "{foo}let mut fs = [Foo {{ v: 1 }}]
let mut gs = [Foo {{ v: 4 }}]
let mut r = ref mut fs
(deref r)[0][{{ r = ref mut gs; fs = [Foo {{ v: 9 }}]; 0 }}] += 50
gs[0].v"
        ),
        // A Tensor window that is still used: the old array is replaced.
        "let mut ta = [Tensor.init [2, 2] (\\i -> i + 1)]
let mut tb = [Tensor.init [2, 2] (\\i -> i + 11)]
let mut rt = ref mut ta
let mut w = ref mut (deref rt)[0][[Slice.Sel.Item (Slice.Pos.Front ({ rt = ref mut tb; 1 })), Slice.Sel.Whole]]
ta = [Tensor.init [2, 2] (\\i -> i)]
w += 5
tb[0][1, 0]"
            .to_owned(),
        // An `Arena` element borrow that is still used: the old array is replaced.
        format!(
            "{nodes}let mut ga = [Graph {{ nodes: a }}]
let mut gb = [Graph {{ nodes: b }}]
let mut rg = ref mut ga
let e = ref mut (deref rg)[{{ rg = ref mut gb; 0 }}].nodes[ha]
ga = []
e.value += 50
gb[0].nodes[hb].value"
        ),
        // An `Arena` behind the reference itself: the key replaces the old arena.
        format!(
            "{nodes}let mut ra = ref mut a
(deref ra)[{{ ra = ref mut b; a = Arena.empty(); ha }}].value += 50
b[hb].value"
        ),
    ] {
        let error = tsuzuri::analyze_with_edition(&source, tsuzuri::syntax::Edition::E2028)
            .expect_err(&source)
            .into_data();
        assert_eq!(error.code, "E1014", "{source}\n{}", error.message);
        assert_eq!(error.kind, Some("borrow_conflict"), "{source}");
    }

    // The key keeps the reference (a record update moves it into the new value of its
    // holder), which the pin does not allow: the help names the key.
    let moved = tsuzuri::analyze_with_edition(
        &format!(
            "{foo}record Cell {{r}} {{ items: ref mut {{r}} [Foo], tag: i64 }}
let mut cs = [Foo {{ v: 1 }}]
let mut cell = Cell {{ items: ref mut cs, tag: 0 }}
(deref cell.items)[0][{{ cell = {{ cell with tag = cell.tag + 1 }}; 0 }}] += 50
cell.tag"
        ),
        tsuzuri::syntax::Edition::E2028,
    )
    .unwrap_err()
    .into_data();
    assert_eq!(moved.code, "E1014");
    assert_eq!(
        moved.help.as_deref(),
        Some(
            "the index target is fixed before its key, which assigns the reference that the target is read through or a value that holds it; compute the key into a 'let' first"
        )
    );
}

#[test]
fn ga97_index_key_borrows_reject_temporaries_and_track_named_keys() {
    for (source, expected_code) in [
        // B Main.tz: temporary i64 key borrowed by closure result.
        (
            "record Router { base: i64 }\ninstance Index<Router, i64, (i64 -> i64)> {\n    fn index key self = { let base = self.base; \\x -> deref key + base + x }\n}\ndef run :: i64 -> i64 = \\n ->\n    let router = Router { base: 1000 }\n    let handle = ref router[n * 2]\n    handle 1\nrun 21",
            "E1013",
        ),
        // B postfix syntax `ref (n * 2)@[router]`.
        (
            "record Router { base: i64 }\ninstance Index<Router, i64, (i64 -> i64)> {\n    fn index key self = { let base = self.base; \\x -> deref key + base + x }\n}\ndef run :: i64 -> i64 = \\n ->\n    let router = Router { base: 1000 }\n    let handle = ref (n * 2)@[router]\n    handle 1\nrun 21",
            "E1013",
        ),
        // B string key and literal key escaping function.
        (
            "def first :: ref string -> i64 = \\t -> if t.length == 0 then 0 else t[0] as i64\nrecord Router { base: i64 }\ninstance Index<Router, string, (unit -> i64)> {\n    fn index key _self = { \\() -> first key }\n}\ndef finder :: ref Router -> (unit -> i64) = \\router -> ref router[\"none\"]\n0",
            "E1013",
        ),
        // B Maybe<ref string> returning key directly.
        (
            "record Router { base: i64 }\ninstance Index<Router, string, Maybe<ref string>> {\n    fn index key _self = Maybe.Some key\n}\ndef run :: i64 -> i64 = \\n ->\n    let router = Router { base: 0 }\n    match ref router[String.repeat n (ref \"b\")] with\n    | Maybe.Some s -> s.length\n    | Maybe.None -> 0\nrun 10",
            "E1013",
        ),
        // B named Probe key (carries_loans) outliving its binding.
        (
            "def first :: ref string -> i64 = \\t -> if t.length == 0 then 0 else t[0] as i64\nrecord Router { base: i64 }\nrecord Probe { run: unit -> i64, name: string }\ndef over :: ref Probe -> (unit -> i64) = \\key -> (\\() -> first (ref key.name))\ninstance Index<Router, Probe, (unit -> i64)> { fn index key _self = over key }\ndef named_key :: i64 -> i64 = \\n ->\n    let router = Router { base: 0 }\n    let find = { let key = Probe { run: \\() -> 0, name: String.repeat n (ref \"b\") }; ref router[key] }\n    find ()\nnamed_key 40",
            "E1013",
        ),
        // B moving named Probe key while index result is still live -> E1014.
        (
            "def first :: ref string -> i64 = \\t -> if t.length == 0 then 0 else t[0] as i64\nrecord Router { base: i64 }\nrecord Probe { run: unit -> i64, name: string }\ndef over :: ref Probe -> (unit -> i64) = \\key -> (\\() -> first (ref key.name))\ninstance Index<Router, Probe, (unit -> i64)> { fn index key _self = over key }\ndef consume :: own Probe -> i64 = \\p -> p.name.length\ndef moved_key :: i64 -> i64 = \\n ->\n    let router = Router { base: 0 }\n    let key = Probe { run: \\() -> 0, name: String.repeat n (ref \"b\") }\n    let find = ref router[key]\n    let _m = consume key\n    find ()\nmoved_key 40",
            "E1014",
        ),
        // B temporary Probe key -> E1013.
        (
            "def first :: ref string -> i64 = \\t -> if t.length == 0 then 0 else t[0] as i64\nrecord Router { base: i64 }\nrecord Probe { run: unit -> i64, name: string }\ndef over :: ref Probe -> (unit -> i64) = \\key -> (\\() -> first (ref key.name))\ninstance Index<Router, Probe, (unit -> i64)> { fn index key _self = over key }\nlet router = Router { base: 0 }\n(ref router[Probe { run: \\() -> 0, name: String.repeat 10 (ref \"b\") }]) ()",
            "E1013",
        ),
        // B postfix named key escaping its scope -> E1013.
        (
            "def first :: ref string -> i64 = \\t -> if t.length == 0 then 0 else t[0] as i64\nrecord Router { base: i64 }\nrecord Probe { run: unit -> i64, name: string }\ndef over :: ref Probe -> (unit -> i64) = \\key -> (\\() -> first (ref key.name))\ninstance Index<Router, Probe, (unit -> i64)> { fn index key _self = over key }\nlet router = Router { base: 0 }\nlet find = { let key = Probe { run: \\() -> 0, name: String.repeat 10 (ref \"b\") }; ref key@[router] }\nfind ()",
            "E1013",
        ),
        // B temporary Arc key holding a closure cell returned as share -> E1013.
        (
            "record Router { base: i64 }\ninstance Index<Router, Arc<Mutex<[unit -> i64]>>, Arc<Mutex<[unit -> i64]>>> {\n    fn index key _self = Arc.share key\n}\nlet router = Router { base: 0 }\nlet _s = ref router[Arc.new (Mutex.create [\\() -> 0])]\n0",
            "E1013",
        ),
    ] {
        rejects(source, expected_code);
    }

    // Accepted controls: `keys` and `stored`.
    let accepted = "\
def first :: ref string -> i64 = \\t -> if t.length == 0 then 0 else t[0] as i64
record Router { base: i64, name: string }
record Probe { run: unit -> i64, name: string }
def over :: ref string -> (unit -> i64) = \\text -> (\\() -> first text)
instance Index<Router, string, (unit -> i64)> { fn index _key self = over (ref self.name) }
instance Index<Router, bool, ref string> { fn index _key self = ref self.name }
instance Index<Router, Probe, (unit -> i64)> { fn index key _self = key.run }
instance Index<Router, i64, (i64 -> i64)> {
    fn index key self = { let base = self.base; \\x -> deref key + base + x }
}
instance Index<Router, (i64 * i64), Maybe<ref string>> { fn index _key self = Maybe.Some (ref self.name) }
export def keys :: i64 -> i64 = \\n ->
    let router = Router { base: 1000, name: String.repeat n (ref \"b\") }
    let by_text = ref router[str n]
    let by_flag = ref router[n > 0]
    let by_contents = ref router[Probe { run: \\() -> n, name: str n }]
    let by_name = { let key = Probe { run: \\() -> n, name: str n }; ref router[key] }
    let number = n * 2
    let by_number = ref router[number]
    by_text () + first by_flag + by_contents () + by_name () + by_number 1
export def stored :: i64 -> i64 = \\n ->
    let router = Router { base: 0, name: String.repeat n (ref \"b\") }
    match ref router[(n, n)] with
    | Maybe.Some text -> first text
    | Maybe.None -> 0
keys 40 + stored 40
";
    tsuzuri::analyze(accepted).expect("GA97 accepted index controls must analyze");
}

#[test]
fn gb02_index_operand_keeps_borrow_stored_in_container_cell() {
    let table_def = "\
record Table { sizes: [i64], seen: Mutex<[(unit -> i64)]> }
instance Index<Table, string, i64> {
    fn index key self = {
        Mutex.with_lock (ref self.seen) (\\slot -> Array.write 0 (\\() -> key[0] as i64) slot);
        self.sizes[key.length % 3]
    }
}
";
    let rejected = format!(
        "{table_def}\
export def index :: i64 -> i64 = \\n ->
    let table = Table {{ sizes: [5, 6, 7], seen: Mutex.create [\\() -> 0] }}
    let size = {{ let key = String.repeat n (ref \"b\"); table[key] }}
    Mutex.with_lock (ref table.seen) (\\slot -> slot[0] ()) + 0 * size
index 40"
    );
    rejects(&rejected, "E1013");

    let accepted = format!(
        "{table_def}\
export def key :: i64 -> i64 = \\n ->
    let name = String.repeat n (ref \"b\")
    let table = Table {{ sizes: [5, 6, 7], seen: Mutex.create [\\() -> 0] }}
    let size = table[name]
    Mutex.with_lock (ref table.seen) (\\slot -> slot[0] ()) + size
key 40"
    );
    tsuzuri::analyze(&accepted).expect("GB02 accepted index key control must analyze");
}

#[test]
fn gb16_optional_index_of_temporary_values() {
    let main_src = "\
def digits :: i64 -> [i64] = \\n -> [n / 100, n / 10 % 10, n % 10]
def main :: unit -> i32 = \\() ->
    do! IO.puts (Maybe.or (-1) ((digits 345)?[1]))
    do! IO.puts (Maybe.or (-1) ((digits 345)?[9]))
    0
";
    let dir = std::env::temp_dir().join(format!(
        "tsuzuri_gb16_main_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Main.tz"), main_src).unwrap();
    for args in [
        &["run", "--no-cache", "-O0"][..],
        &["run", "--no-cache", "-O3"][..],
        &["run", "--no-cache", "-O0", "--backend", "fast"][..],
    ] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(args)
            .arg(&dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "main {args:?}:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
            "4\n-1\n",
            "main {args:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);

    // All 13 temporary forms + constant / local / Maybe controls at k = 1 and k = 9.
    let matrix_src = "\
const NUMS: [i64; 3] = [5i64, 6, 7]
record Boxed { xs: [i64] }
def numbers :: i64 -> [i64] = \\n -> [n, n + 1, n + 2]
def mk_box :: i64 -> Boxed = \\n -> Boxed { xs: numbers n }
def check_opt :: Maybe<i64> -> i64 = \\m -> Maybe.or (-1) m
def check_ref :: Maybe<ref string> -> i64 = \\m -> match m with | Maybe.Some s -> s.length | Maybe.None -> -1
def run_all :: i64 -> unit = \\k ->
    let s = \"ab\"
    let all = numbers 3
    Debug.print (check_opt ([7, 8]?[k]))
    Debug.print (check_opt ([|7, 8|]?[k]))
    Debug.print (check_opt ((Vec.of_array [7, 8])?[k]))
    Debug.print (check_opt ((3 |> numbers)?[k]))
    Debug.print (check_opt ((if k > 0 then numbers 3 else numbers 4)?[k]))
    Debug.print (check_opt ((mk_box 3).xs?[k]))
    Debug.print (check_opt (k?@[numbers 3]))
    Debug.print (check_opt ((numbers 3)?[Maybe.Some k]))
    Debug.print (check_opt ((ref (numbers 3))?[k]))
    Debug.print (check_opt ((Rc.new (numbers 3))?[k]))
    Debug.print (check_opt ((Arc.new (numbers 3))?[k]))
    Debug.print (check_opt ((Rc.new (mk_box 3)).xs?[k]))
    Debug.print (check_ref ([ref s, ref s]?[k]))
    Debug.print (check_opt (NUMS?[k]))
    Debug.print (check_opt (all?[k]))
    Debug.print (check_opt ((Maybe.Some (numbers 3))?[k]))
run_all 1
run_all 9
";
    let dir2 = std::env::temp_dir().join(format!(
        "tsuzuri_gb16_matrix_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir2).unwrap();
    std::fs::write(dir2.join("Main.tz"), matrix_src).unwrap();
    let expected = "8\n8\n8\n4\n4\n4\n4\n4\n4\n4\n4\n4\n2\n6\n4\n4\n-1\n-1\n-1\n-1\n-1\n-1\n-1\n-1\n-1\n-1\n-1\n-1\n-1\n-1\n-1\n-1\n";
    for opt in ["-O0", "-O3"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["run", "--no-cache", opt])
            .arg(&dir2)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "matrix {opt}:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
            expected,
            "matrix {opt}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir2);

    // Non-Copy element and Map lookup on temporary still fail with E1013.
    rejects(
        "def words :: i64 -> [string] = \\n -> [$\"{n}\", \"x\"]\nlet k = 0\n(words 3)?[k]\n",
        "E1013",
    );
    rejects(
        "let k = 1i64\n(Map.insert 1i64 5i64 (Map.empty()))?[k]\n",
        "E1013",
    );
}
