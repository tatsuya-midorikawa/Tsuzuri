use tsuzuri::diagnostic::Diagnostic;
use tsuzuri::syntax::Edition;
use tsuzuri::{analyze_modules_with_edition, analyze_with_edition, llvm};

fn rejects_in(source: &str, edition: Edition, code: &str) -> Diagnostic {
    let error = analyze_with_edition(source, edition).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{error:?}");
    error
}

fn emits_in(source: &str, edition: Edition) -> [String; 2] {
    let module = analyze_with_edition(source, edition).unwrap_or_else(|error| {
        panic!("{source}\n{}: {}", error.code, error.message);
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

fn strip_debug_and_trap_spans(ir: &str) -> String {
    ir.lines()
        .filter(|line| !line.starts_with('!') && !line.contains("@tz.str."))
        .map(|line| match line.find(", !dbg ") {
            Some(pos) => &line[..pos],
            None => line,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn builtin_types_accept_all_operators_and_editions() {
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        emits_in(
            "\
const def c :: unit -> i64 = \\() -> { let mut total = 1; total += 4; total *= 3; total }
let mut a8: i8 = 10i8
a8 += 3i8
a8 -= 2i8
a8 *= 2i8
a8 /= 3i8
a8 %= 5i8
let mut a16: i16 = 100i16
a16 += 5i16
let mut a32: i32 = 50i32
a32 -= 7i32
let mut a64: i64 = 1
a64 += 2
a64 *= 5
let mut a128: i128 = 40i128
a128 /= 4i128
let mut u8v: i8u = 10i8u
u8v += 2i8u
let mut u16v: i16u = 20i16u
u16v *= 3i16u
let mut u32v: i32u = 30i32u
u32v -= 5i32u
let mut u64v: i64u = 99i64u
u64v %= 10i64u
let mut u128v: i128u = 50i128u
u128v /= 5i128u
let mut f32v: f32 = 1.5f32
f32v += 0.5f32
f32v -= 0.25f32
f32v *= 2.0f32
f32v /= 0.5f32
let mut f64v: f64 = 2.0
f64v += 3.0
f64v -= 1.0
f64v *= 1.5
f64v /= 2.0
let mut vi: i32x4 = Simd.splat 2i32
vi += Simd.splat 3i32
vi -= Simd.splat 1i32
vi *= Simd.splat 4i32
let mut vf: f64x2 = Simd.splat 6.0
vf += Simd.splat 2.0
vf -= Simd.splat 1.0
vf *= Simd.splat 3.0
vf /= Simd.splat 2.0
let mut s = \"ab\"
s += \"c\"
let mut u = u8\"xy\"
u += u8\"z\"
let mut r_target = 10
let r = ref mut r_target
deref r += 5
if true then a64 += 1 else ()
a64 + r_target + c () + s.length + u.length
",
            edition,
        );
    }

    // Edition 2027+ allows record fields and array/Vec/FixedArray elements.
    emits_in(
        "\
record Pair { x: i64, y: f64 }
def main :: unit -> i32 = \\() ->
    let mut p = Pair { x: 1, y: 1.5 }
    p.x += 4
    p.y += 2.5
    let mut xs = [10, 20, 30]
    xs[1] += 5
    if p.x == 5 && p.y == 4.0 && xs[1] == 25 then 0i32 else 1i32
",
        Edition::E2027,
    );

    // Edition 2026 rejects field compound assignment with E1012 + edition 2027 help,
    // while leaving `=` diagnostic unchanged.
    let err_compound = rejects_in(
        "record B { n: i64 }\ndef main :: unit -> i32 = \\() ->\n    let mut b = B { n: 1 }\n    b.n += 1\n    0i32\n",
        Edition::E2026,
        "E1012",
    )
    .into_data();
    assert_eq!(err_compound.kind, Some("assign_to_immutable_place"));
    assert_eq!(
        err_compound.help.as_deref(),
        Some("record fields can be updated with '+=' from edition 2027")
    );

    let err_plain = rejects_in(
        "record B { n: i64 }\ndef main :: unit -> i32 = \\() ->\n    let mut b = B { n: 1 }\n    b.n = b.n + 1\n    0i32\n",
        Edition::E2026,
        "E1012",
    )
    .into_data();
    assert_eq!(err_plain.help, None);
}

#[test]
fn simple_builtin_places_emit_identical_ir_to_expanded_assignment() {
    let pairs = [
        (
            "export def f :: own i64 -> i64 = \\n -> { let mut x = n; x += 7; x *= 3; x }\n",
            "export def f :: own i64 -> i64 = \\n -> { let mut x = n; x = x + 7; x = x * 3; x }\n",
        ),
        (
            "def bump :: ref mut i64 -> unit = \\r -> deref r += 9\nexport def f :: own i64 -> i64 = \\n -> { let mut x = n; bump (ref mut x); x }\n",
            "def bump :: ref mut i64 -> unit = \\r -> deref r = deref r + 9\nexport def f :: own i64 -> i64 = \\n -> { let mut x = n; bump (ref mut x); x }\n",
        ),
        (
            "export def f :: own i64 -> i64 = \\i -> { let mut xs = [1, 2, 3]; xs[i] += 5; xs[i] }\n",
            "export def f :: own i64 -> i64 = \\i -> { let mut xs = [1, 2, 3]; xs[i] = xs[i] + 5; xs[i] }\n",
        ),
        (
            "record Boxed { v: i64 }\nexport def f :: own i64 -> i64 = \\n -> { let mut b = Boxed { v: n }; b.v -= 2; b.v }\n",
            "record Boxed { v: i64 }\nexport def f :: own i64 -> i64 = \\n -> { let mut b = Boxed { v: n }; b.v = b.v - 2; b.v }\n",
        ),
    ];
    for (compound, expanded) in pairs {
        let ir_c = emits_in(compound, Edition::E2027);
        let ir_e = emits_in(expanded, Edition::E2027);
        for side in [0, 1] {
            assert_eq!(
                strip_debug_and_trap_spans(&ir_c[side]),
                strip_debug_and_trap_spans(&ir_e[side]),
                "IR mismatch (side={side}):\n{compound}"
            );
        }
    }
}

#[test]
fn evaluation_order_checked_overflow_and_rhs_guards_hold() {
    let dir = std::env::temp_dir().join(format!("tsuzuri-nc20-order-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(
        &main_tz,
        r#"def say :: i64 -> i64 = \n ->
    do! IO.writeln (to_string n)
    n

def pick { r } :: ref mut { r } i64 -> i64 -> ref mut { r } i64 = \r n ->
    do! IO.writeln ("place " + to_string n)
    r

def next :: ref mut i64 -> i64 = \k ->
    let cur = deref k
    deref k += 1
    cur

def checked_bump :: ref mut i8 -> Result<unit, Exception> = \r ->
    try
        @checked (deref r += 10i8)
    with
    | e is OverflowException -> e

def main :: unit -> i32 = \() ->
    let mut x = 1
    deref (pick (ref mut x) 1) += say 2
    do! IO.writeln (to_string x)
    let mut k = 1
    let mut xs = [10, 20, 30]
    xs[next (ref mut k)] += 5
    let mut self_dbl = 7
    self_dbl += self_dbl
    let mut s = "hi"
    s += $"({s})"
    let mut ov: i8 = 125i8
    let caught = match checked_bump (ref mut ov) with
        | Result.Error _ -> ov == 125i8
        | Result.Ok () -> false
    do! IO.writeln ($"{k}:{xs[1]}:{self_dbl}:{s}:{caught}")
    0i32
"#,
    )
    .unwrap();
    for opt in ["-O0", "-O3"] {
        let exe = dir.join(if cfg!(windows) {
            format!("out{opt}.exe")
        } else {
            format!("out{opt}")
        });
        let build = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", opt, "-o"])
            .arg(&exe)
            .arg(&main_tz)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{opt} build stderr:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let out = std::process::Command::new(&exe).output().unwrap();
        assert!(
            out.status.success(),
            "{opt} stderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        assert_eq!(stdout, "place 1\n2\n3\n2:25:14:hi(hi):true\n", "{opt}");
    }
    let _ = std::fs::remove_dir_all(&dir);

    // RHS guard rejections (`E1014` `borrow_conflict` + custom help + related span).
    for (src, expected_help) in [
        (
            "def bump :: ref mut i64 -> i64 = \\r -> { deref r = 10; 0 }\nlet mut x = 1\nx += bump (ref mut x)\nx",
            "the right side of '+=' cannot change 'x'; compute it into a 'let' first",
        ),
        (
            "let mut x = 1\nx += { x = 5; 1 }\nx",
            "the right side of '+=' cannot change 'x'; compute it into a 'let' first",
        ),
        (
            "let mut s = \"ab\"\ns += s\ns.length",
            "the right side of '+=' cannot change 's'; compute it into a 'let' first",
        ),
    ] {
        let diag = rejects_in(src, Edition::E2027, "E1014").into_data();
        assert_eq!(diag.kind, Some("borrow_conflict"), "{src}\n{diag:?}");
        assert_eq!(diag.help.as_deref(), Some(expected_help), "{src}");
        assert!(
            !diag.related.is_empty(),
            "{src}: expected BorrowedHere span"
        );
    }
    let arr_guard = rejects_in(
        "def main :: unit -> i32 = \\() ->\n    let mut xs = [1, 2, 3]\n    xs[2] += { xs = [9]; 5 }\n    0i32\n",
        Edition::E2027,
        "E1014",
    )
    .into_data();
    assert_eq!(arr_guard.kind, Some("borrow_conflict"));
    assert_eq!(
        arr_guard.help.as_deref(),
        Some("the right side of '+=' cannot change 'xs'; compute it into a 'let' first")
    );

    // Closures and computation continuations reject compound assignment to outer `let mut`.
    rejects_in(
        "let mut x = 0\nlet f = \\() -> x += 1\nf ()\nx",
        Edition::E2027,
        "E1014",
    );
    rejects_in(
        "let mut x = 0\nlet m = Maybe { let! a = Maybe.Some 1; x += a; return a }\n0",
        Edition::E2027,
        "E1014",
    );
}

#[test]
fn builtin_type_errors_and_target_restrictions_match_spec() {
    // Missing builtin operator matches expanded `p = p op e`.
    let rem_f64 = rejects_in("let mut x = 1.5\nx %= 0.5\n0", Edition::E2027, "E1005").into_data();
    assert_eq!(rem_f64.kind, Some("no_instance"));
    assert!(rem_f64.message.contains("Rem<f64>"), "{}", rem_f64.message);

    let sub_str =
        rejects_in("let mut s = \"ab\"\ns -= \"b\"\n0", Edition::E2027, "E1005").into_data();
    assert_eq!(sub_str.kind, Some("no_instance"));

    let bool_add =
        rejects_in("let mut b = false\nb += true\n0", Edition::E2027, "E1005").into_data();
    assert_eq!(bool_add.kind, Some("no_instance"));
    assert!(
        bool_add.message.contains("Add<bool>"),
        "{}",
        bool_add.message
    );

    let late_str = rejects_in(
        "let mut s = Default.default ()\ns -= \"x\"\n0",
        Edition::E2027,
        "E1005",
    )
    .into_data();
    assert_eq!(late_str.kind, Some("no_instance"));
    assert!(
        late_str.message.contains("Sub<string>"),
        "{}",
        late_str.message
    );

    // Reference target -> E1005 compound_assign_unsupported_target + deref help.
    let ref_target = rejects_in(
        "def f :: ref mut i64 -> unit = \\m -> m += 1\n0",
        Edition::E2027,
        "E1005",
    )
    .into_data();
    assert_eq!(ref_target.kind, Some("compound_assign_unsupported_target"));
    assert_eq!(
        ref_target.help.as_deref(),
        Some("write 'deref m += ...' to update what 'm' refers to")
    );

    // Generic type variable target -> E1005 compound_assign_unsupported_target.
    let gen_target = rejects_in(
        "def f :: Add<'a> => 'a -> 'a -> 'a = \\x y -> { let mut acc = x; acc += y; acc }\n0",
        Edition::E2026,
        "E1005",
    )
    .into_data();
    assert_eq!(gen_target.kind, Some("compound_assign_unsupported_target"));
    assert_eq!(
        gen_target.message,
        "'+=' needs a concrete target type; write 'x = x + y' for a generic 'a"
    );

    // Undecided target inferred later to non-builtin type -> E1005 compound_assign_unsupported_target.
    let late_non_builtin = rejects_in(
        "record Money { cents: i64 }\ninstance Default<Money> { fn default = Money { cents: 0 } }\ninstance AddAssign<Money, Money> { fn add_assign rhs target = target.cents += rhs.cents }\ndef main :: unit -> i32 = \\() ->\n    let mut x = Default.default ()\n    x += Money { cents: 5 }\n    0i32\n",
        Edition::E2027,
        "E1005",
    )
    .into_data();
    assert_eq!(
        late_non_builtin.kind,
        Some("compound_assign_unsupported_target")
    );
    assert_eq!(
        late_non_builtin.message,
        "'+=' must know the type of its target where it is checked; annotate 'x'"
    );

    // Negative literal index on built-in array emits W1014.
    let dir = std::env::temp_dir().join(format!("tsuzuri-nc20-w1014-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(
        &main_tz,
        "def main :: unit -> i32 = \\() ->\n    let mut xs = [1, 2, 3]\n    xs[-1] += 1\n    0i32\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("Tsuzuri.toml"),
        "[package]\nname = \"w\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("check")
        .arg(&dir)
        .output()
        .unwrap();
    assert!(out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("W1014"), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn add_assign_user_instances_orphan_overlap_and_place_rules() {
    // User record `AddAssign` across modules, field targets in 2027, and A40 `x += ref y`.
    let module = analyze_modules_with_edition(
        &[
            (
                "Types",
                "record Money { cents: i64 }\nextern type Counter\n",
            ),
            (
                "Ops",
                "\
instance AddAssign<Types.Money, Types.Money> {
    fn add_assign rhs target = target.cents += rhs.cents
}
instance AddAssign<Types.Money, Tensor<i64>> {
    fn add_assign rhs target = target.cents += Tensor.sum (Tensor.view rhs)
}
instance AddAssign<Types.Counter, i64> {
    fn add_assign _rhs _target = ()
}
",
            ),
            (
                "Main",
                "\
record Account { balance: Types.Money }
def main :: unit -> i32 = \\() ->
    let mut acct = Account { balance: Types.Money { cents: 100 } }
    let d = Types.Money { cents: 25 }
    acct.balance += d
    acct.balance += ref d
    acct.balance += Tensor.of_array [2] [3, 7]
    if acct.balance.cents == 160 then 0i32 else 1i32
",
            ),
        ],
        Edition::E2027,
    )
    .expect("cross-module AddAssign and field target in 2027");
    let _ = llvm::emit_target(&module, llvm::Entry::Console, false).unwrap();

    // Same field target in edition 2026 -> E1012 with edition 2027 help.
    let e2026_field = analyze_modules_with_edition(
        &[(
            "Main",
            "\
record Money { cents: i64 }
record Account { balance: Money }
instance AddAssign<Money, Money> {
    fn add_assign rhs target = deref target = Money { cents: target.cents + rhs.cents }
}
def main :: unit -> i32 = \\() ->
    let mut acct = Account { balance: Money { cents: 10 } }
    acct.balance += Money { cents: 5 }
    0i32
",
        )],
        Edition::E2026,
    )
    .unwrap_err()
    .into_data();
    assert_eq!(e2026_field.code, "E1012");
    assert_eq!(e2026_field.kind, Some("assign_to_immutable_place"));
    assert_eq!(
        e2026_field.help.as_deref(),
        Some("record fields can be updated with '+=' from edition 2027")
    );

    // Registration rules (D4):
    // 1. builtin_instance_override
    for bad in [
        "instance AddAssign<i64, i64> { fn add_assign _r _t = () }\n0",
        "record Money { cents: i64 }\ninstance AddAssign<(i64 * i64), Money> { fn add_assign _r _t = () }\n0",
        "instance AddAssign<'a, 'a> { fn add_assign _r _t = () }\n0",
        "record Money { cents: i64 }\ninstance IndexBorrowMut<Money, i64, Money> { fn index_borrow_mut _k s = Money { cents: s.cents } }\n0",
    ] {
        let d = rejects_in(bad, Edition::E2027, "E1016").into_data();
        assert_eq!(d.kind, Some("builtin_instance_override"), "{bad}\n{d:?}");
    }

    // 2. orphan_instance
    for (bad, expected_msg) in [
        (
            "instance AddAssign<Tensor<f64>, f64> { fn add_assign _r _t = () }\n0",
            "AddAssign<Tensor<f64>, f64> needs a type declared in this program as its target or right-hand type",
        ),
        (
            "instance AddAssign<Tensor.Mut<f64>, Tensor.View<f64>> { fn add_assign _r _t = () }\n0",
            "AddAssign<Tensor.Mut<f64>, Tensor.View<f64>> needs a type declared in this program as its target or right-hand type",
        ),
    ] {
        let d = rejects_in(bad, Edition::E2027, "E1016").into_data();
        assert_eq!(d.kind, Some("orphan_instance"), "{bad}\n{d:?}");
        assert_eq!(d.message, expected_msg);
    }

    // 3. overlapping_instance against std's `AddAssign<Tensor<'a>, 'a>`, reported at the user instance!
    let overlap_src = "record Money { cents: i64 }\ninstance AddAssign<Tensor<Money>, Money> {\n    fn add_assign _r _t = ()\n}\n0";
    let ov = rejects_in(overlap_src, Edition::E2027, "E1016").into_data();
    assert_eq!(ov.kind, Some("overlapping_instance"));
    assert_eq!(ov.span.source, Some(0), "must point at user module: {ov:?}");

    // 4. Reserved class name collision, constraint rejection, and method value rejection.
    rejects_in("record AddAssign { x: i64 }\n0", Edition::E2027, "E1001");
    rejects_in(
        "record IndexBorrowMut { x: i64 }\n0",
        Edition::E2027,
        "E1001",
    );
    rejects_in(
        "def f :: AddAssign<'a, 'b> => 'a -> 'b -> unit = \\_ _ -> ()\n0",
        Edition::E2027,
        "E0002",
    );
    rejects_in(
        "def f :: AddAssign<'a> => 'a -> unit = \\_ -> ()\n0",
        Edition::E2027,
        "E0002",
    );
    rejects_in("let g = AddAssign.add_assign\n0", Edition::E2027, "E1002");
    rejects_in(
        "let g = IndexBorrowMut.index_borrow_mut\n0",
        Edition::E2027,
        "E1002",
    );

    // 5. Missing AddAssign instance (BigInt has Add -> suggests `write 'x = x + y'`; View has no AddAssign -> E1005).
    let no_bigint = rejects_in(
        "let mut b = BigInt.of_i64 10\nb += BigInt.of_i64 5\n0",
        Edition::E2027,
        "E1005",
    )
    .into_data();
    assert_eq!(no_bigint.kind, Some("no_instance"));
    assert_eq!(no_bigint.help.as_deref(), Some("write 'x = x + y'"));

    let no_view = rejects_in(
        "let t = Tensor.zeros [3]\nlet mut v = Tensor.view (ref t)\nv += 1.0\n0",
        Edition::E2027,
        "E1005",
    )
    .into_data();
    assert_eq!(no_view.kind, Some("no_instance"));

    // 6. Ambiguous literal candidates -> E1043.
    let ambig = rejects_in(
        "\
record Bag { v: i64 }
instance AddAssign<Bag, i64> { fn add_assign r t = t.v += deref r }
instance AddAssign<Bag, i32> { fn add_assign r t = t.v += (deref r as i64) }
def main :: unit -> i32 = \\() ->
    let mut b = Bag { v: 0 }
    b += 1
    0i32
",
        Edition::E2027,
        "E1043",
    )
    .into_data();
    assert_eq!(ambig.kind, Some("ambiguous_instance_candidates"));

    // 7. Non-array element projection on non-builtin target (`ts[i] += y` on list) -> E1014 with
    // custom help, while array element projection (`[Tensor<f64>]`, A51) succeeds in edition 2027
    // and stays E1014 in edition 2026.
    let elem_proj = rejects_in(
        "\
def main :: unit -> i32 = \\() ->
    let mut ts: [|Tensor<f64>|] = [|Tensor.zeros [2], Tensor.ones [2]|]
    let y: Tensor<f64> = Tensor.ones [2]
    ts[0] += y
    0i32
",
        Edition::E2027,
        "E1014",
    )
    .into_data();
    assert_eq!(elem_proj.kind, Some("mutate_immutable_value"));
    assert_eq!(
        elem_proj.help.as_deref(),
        Some(
            "'+=' on Tensor<f64> borrows its target exclusively, which an element cannot be; keep the value in a 'let mut' local or a record field"
        )
    );
    let arr_compound = "\
def main :: unit -> i32 = \\() ->
    let mut ts: [Tensor<f64>] = [Tensor.zeros [2], Tensor.ones [2]]
    let y: Tensor<f64> = Tensor.ones [2]
    ts[0] += y
    0i32
";
    analyze_with_edition(arr_compound, Edition::E2027)
        .expect("A51 allows += on array element in edition 2027");
    let arr_compound_2026 = rejects_in(arr_compound, Edition::E2026, "E1012").into_data();
    assert_eq!(arr_compound_2026.kind, Some("assign_to_immutable_place"));

    // 8. Self-overlap (`x += x` and `model.w += model.w`) -> E1014 with snapshot help,
    // while disjoint fields (`model.w += model.g`) succeed!
    let self_overlap = rejects_in(
        "let mut x: Tensor<f64> = Tensor.zeros [3]\nx += x\n0",
        Edition::E2027,
        "E1014",
    )
    .into_data();
    assert_eq!(self_overlap.kind, Some("borrow_conflict"));
    assert_eq!(
        self_overlap.help.as_deref(),
        Some("copy the right side first with 'Tensor.clone', bound with 'let'")
    );

    let field_overlap = rejects_in(
        "\
record Model { w: Tensor<f64>, g: Tensor<f64> }
def main :: unit -> i32 = \\() ->
    let mut model = Model { w: Tensor.zeros [3], g: Tensor.ones [3] }
    model.w += model.w
    0i32
",
        Edition::E2027,
        "E1014",
    )
    .into_data();
    assert_eq!(field_overlap.kind, Some("borrow_conflict"));
    assert_eq!(
        field_overlap.help.as_deref(),
        Some("copy the right side first with 'Tensor.clone', bound with 'let'")
    );
}

#[test]
fn tensor_compound_assign_zero_allocations_and_move_on_return() {
    let dir = std::env::temp_dir().join(format!("tsuzuri-nc20-alloc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Tsuzuri.toml"),
        "[package]\nname = \"nc20alloc\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(
        &main_tz,
        r#"record Model { w: Tensor<f64>, g: Tensor<f64> }

def bump_mut { r } :: ref mut Tensor.Mut<f64> { r } -> unit = \m ->
    deref m += 1.0

def bump_tensor :: ref mut Tensor<f64> -> unit = \m ->
    deref m += 2.0

def return_plain :: unit -> Tensor<f64> = \() ->
    let t = Tensor.zeros [256]
    t

def return_after_add :: ref Tensor<f64> -> Tensor<f64> = \u ->
    let mut t = Tensor.zeros [256]
    t += u
    t

def return_model_plain :: unit -> Model = \() ->
    Model { w: Tensor.zeros [256], g: Tensor.ones [256] }

def return_model_after_add :: ref Tensor<f64> -> Model = \u ->
    let mut m = Model { w: Tensor.zeros [256], g: Tensor.ones [256] }
    m.w += u
    m

def main :: unit -> i32 = \() ->
    let mut x = Tensor.init [500] (\i -> i as f64)
    let y = Tensor.ones [500]
    let s1 = Alloc.snapshot ()
    x += y
    let u1 = Alloc.since s1

    let s2 = Alloc.snapshot ()
    x += 2.5
    let u2 = Alloc.since s2

    let mut model = Model { w: Tensor.zeros [500], g: Tensor.init [500] (\i -> (i + 1) as f64) }
    let s3 = Alloc.snapshot ()
    model.w += model.g
    let u3 = Alloc.since s3

    let mut raw = new [f64](500, \i -> i as f64)
    let mut mw = Tensor.borrow_mut [500] (ref mut raw)
    let s4 = Alloc.snapshot ()
    mw += 1.0
    bump_mut (ref mut mw)
    let u4 = Alloc.since s4

    let s5 = Alloc.snapshot ()
    bump_tensor (ref mut x)
    let u5 = Alloc.since s5

    let mut mat_s: Tensor<f64> = Tensor.zeros [10, 50]
    let mut mat_l: Tensor<f64> = Tensor.zeros [200, 50]
    let row: Tensor<f64> = Tensor.ones [50]
    let sb1 = Alloc.snapshot ()
    mat_s += row
    let ub1 = Alloc.since sb1
    let sb2 = Alloc.snapshot ()
    mat_l += row
    let ub2 = Alloc.since sb2

    let u_ret = Tensor.ones [256]
    let sp0 = Alloc.snapshot ()
    let _tp = return_plain ()
    let up0 = Alloc.since sp0
    let sp1 = Alloc.snapshot ()
    let _ta = return_after_add (ref u_ret)
    let up1 = Alloc.since sp1

    let sm0 = Alloc.snapshot ()
    let _mp = return_model_plain ()
    let um0 = Alloc.since sm0
    let sm1 = Alloc.snapshot ()
    let _ma = return_model_after_add (ref u_ret)
    let um1 = Alloc.since sm1

    do! IO.writeln ($"{u1.allocs}/{u2.allocs}/{u3.allocs}/{u4.allocs}/{u5.allocs} bcast={ub1.allocs == ub2.allocs} ret={up0.allocs == up1.allocs && up0.bytes == up1.bytes} mret={um0.allocs == um1.allocs && um0.bytes == um1.bytes}")
    0i32
"#,
    )
    .unwrap();
    for opt in ["-O0", "-O3"] {
        let exe = dir.join(if cfg!(windows) {
            format!("alloc{opt}.exe")
        } else {
            format!("alloc{opt}")
        });
        let build = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "--allocator", "counting", opt, "-o"])
            .arg(&exe)
            .arg(&dir)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{opt} build stderr:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let out = std::process::Command::new(&exe).output().unwrap();
        assert!(
            out.status.success(),
            "{opt} stderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        assert_eq!(stdout, "0/0/0/0/0 bcast=true ret=true mret=true\n", "{opt}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deferred_slice_borrow_and_array_slice_target_diagnostics() {
    // `xs[1..3] += 1` on a built-in array still reports `E0002` `slice_must_be_borrowed`.
    let arr_slice = rejects_in(
        "def main :: unit -> i32 = \\() ->\n    let mut xs = [1, 2, 3, 4]\n    xs[1..3] += 1\n    0i32\n",
        Edition::E2028,
        "E0002",
    )
    .into_data();
    assert_eq!(arr_slice.kind, Some("slice_must_be_borrowed"));

    // Deferred `SliceMustBeBorrowed` fires when the bracket is NOT the direct LHS of `op=`.
    for bad in [
        "def f :: Tensor.View<f64> -> i64 = \\_ -> 0\ndef main :: unit -> i32 = \\() ->\n    let mut t = Tensor.zeros [4]\n    let mut x = 0\n    f t[1..3] += 1\n    0i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut t = Tensor.zeros [4]\n    let a = Tensor.zeros [2]\n    a + t[1..3] += a\n    0i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut t = Tensor.zeros [4]\n    t[1..3] = t[1..3]\n    0i32\n",
    ] {
        let d = rejects_in(bad, Edition::E2028, "E0002").into_data();
        assert_eq!(d.kind, Some("slice_must_be_borrowed"), "{bad}\n{d:?}");
    }

    // Explicit `ref` / `ref mut` on LHS -> E1012 with `write the target without 'ref'`.
    for bad in [
        "def main :: unit -> i32 = \\() ->\n    let mut t = Tensor.zeros [3, 3]\n    ref t[1..2, ..] += 1.0\n    0i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut t = Tensor.zeros [3, 3]\n    ref mut t[1..2, ..] += 1.0\n    0i32\n",
    ] {
        let d = rejects_in(bad, Edition::E2028, "E1012").into_data();
        assert_eq!(d.kind, Some("assign_to_immutable_place"), "{bad}\n{d:?}");
        assert_eq!(
            d.help.as_deref(),
            Some("write the target without 'ref': 't[...] += ...'")
        );
    }

    // Formatter prints `t[1..3] += u` idempotently.
    let src = "def main :: unit -> i32 = \\() ->\n    let mut t = Tensor.zeros [4]\n    let u = Tensor.ones [3]\n    t[1 .. 3] += u\n    0i32\n";
    let formatted = tsuzuri::formatter::format_source_with_edition(
        "Main.tz",
        src,
        tsuzuri::syntax::SourceKind::from_extension("tz").unwrap(),
        Edition::E2028,
    )
    .unwrap();
    assert!(!formatted.changed);
    assert_eq!(formatted.formatted, src);
}

#[test]
fn d23_bitwise_and_shift_compound_assignment_semantics() {
    // All 8 new tokens across all integer widths, SIMD integer/mask vectors, deref, const def, and editions.
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        emits_in(
            "\
const def c :: unit -> i64 = \\() -> { let mut v = 1; v <<<= 4; v |= 3; v &&&= 0xFF; v ^^^= 5; v >>>= 1; v }
let mut a8: i8 = 10i8
a8 |= 3i8
a8 &= 15i8
a8 ^= 5i8
a8 <<<= 2i64
a8 >>>= 1i32u
let mut a16: i16 = 100i16
a16 |||= 7i16
a16 &&&= 0xFFi16
a16 ^^^= 3i16
a16 <<<= 3i64
a16 >>>= 2i8u
let mut a32: i32 = 50i32
a32 |= 1i32
a32 <<<= 4i64
let mut a64: i64 = 1
a64 <<<= 8
a64 |= 0xFF
a64 &= 0x10F
a64 ^= 0x05
a64 >>>= 2i32
let mut a128: i128 = 40i128
a128 <<<= 64i64
a128 >>>= 32i32u
let mut u8v: i8u = 1i8u
u8v <<<= 3i64
u8v |= 2i8u
let mut u16v: i16u = 1i16u
u16v <<<= 10i64
u16v >>>= 2i64
let mut u32v: i32u = 30i32u
u32v ^= 7i32u
u32v <<<= 5i64
let mut u64v: i64u = 99i64u
u64v |= 1 <<< 12i64
u64v >>>= 3i64
let mut u128v: i128u = 50i128u
u128v <<<= 70i64
u128v >>>= 10i8u
let mut vi: i32x4 = Simd.splat 3i32
vi |= Simd.splat 4i32
vi &= Simd.splat 7i32
vi ^= Simd.splat 1i32
vi <<<= Simd.splat 2i32
vi >>>= 1i64
vi <<<= 2
let mut vm: mask32x4 = Simd.eq vi vi
vm &= Simd.eq vi vi
vm |= Simd.eq vi vi
vm ^= Simd.eq vi vi
let mut r_target: i64u = 10i64u
let r = ref mut r_target
deref r |= 5i64u
deref r <<<= 2i64
let n_ref = 1i64
deref r >>>= ref n_ref
a64 + (r_target as i64) + c () + (a8 as i64) + (a16 as i64) + (a32 as i64) + (a128 as i64) + (u8v as i64) + (u16v as i64) + (u32v as i64) + (u64v as i64) + (u128v as i64) + (Simd.sum_lanes vi as i64) + (if Simd.all vm then 1 else 0)
",
            edition,
        );
    }

    // Edition 2027+: record fields, arrays, fixed arrays, Vec, Tensor elements, and nested generic `>>>=`.
    emits_in(
        "\
record State { bitbuf: i64u, bits: i64 }
record Wrap<'a> { inner: 'a }
def main :: unit -> i32 = \\() ->
    let mut st = State { bitbuf: 0i64u, bits: 0 }
    st.bitbuf |= (5i16u as i64u) <<< st.bits
    st.bitbuf >>>= 1i64
    let mut xs: [i16u] = [1i16u, 2i16u, 3i16u]
    xs[1] |= 8i16u
    xs[1] <<<= 2i64
    let mut v: Vec<i32u> = Vec.of_array [4i32u, 8i32u]
    v[0] ^= 3i32u
    v[0] >>>= 1i64
    let mut t = Tensor.of_array [2] [10i64, 20i64]
    t[0] |= 5
    t[1] <<<= 2i32u
    let w: Wrap<Wrap<Wrap<i64>>>= Wrap { inner: Wrap { inner: Wrap { inner: 7 } } }
    if st.bitbuf == 2i64u && xs[1] == 40i16u && v[0] == 3i32u && t[0] == 15 && t[1] == 80 && w.inner.inner.inner == 7 then 0i32 else 1i32
",
        Edition::E2027,
    );

    // Simple places emit identical IR to expanded `p = p op e`.
    let pairs = [
        (
            "export def f :: own i64u -> own i64 -> i64u = \\x n -> { let mut a = x; a |= 0xFFi64u; a &= 0x0FFFi64u; a ^= 3i64u; a <<<= n; a >>>= n; a }\n",
            "export def f :: own i64u -> own i64 -> i64u = \\x n -> { let mut a = x; a = a | 0xFFi64u; a = a & 0x0FFFi64u; a = a ^ 3i64u; a = a <<< n; a = a >>> n; a }\n",
        ),
        (
            "export def f :: own i64 -> i64 = \\i -> { let mut xs = [1i16u, 2i16u, 3i16u]; xs[i] |||= 4i16u; xs[i] as i64 }\n",
            "export def f :: own i64 -> i64 = \\i -> { let mut xs = [1i16u, 2i16u, 3i16u]; xs[i] = xs[i] ||| 4i16u; xs[i] as i64 }\n",
        ),
    ];
    for (compound, expanded) in pairs {
        let ir_c = emits_in(compound, Edition::E2027);
        let ir_e = emits_in(expanded, Edition::E2027);
        for side in [0, 1] {
            assert_eq!(
                strip_debug_and_trap_spans(&ir_c[side]),
                strip_debug_and_trap_spans(&ir_e[side]),
                "IR mismatch (side={side}):\n{compound}"
            );
        }
    }

    // RHS ownership guard rejects mutating target on RHS with E1014 and operator symbol.
    for (src, expected_help) in [
        (
            "let mut x = 1\nx |= { x = 5; 2 }\nx",
            "the right side of '|=' cannot change 'x'; compute it into a 'let' first",
        ),
        (
            "let mut x: i64u = 1i64u\nx <<<= { x = 0i64u; 2i64 }\nx as i64",
            "the right side of '<<<=' cannot change 'x'; compute it into a 'let' first",
        ),
        (
            "def main :: unit -> i32 = \\() ->\n    let mut xs = [1, 2, 3]\n    xs[1] ^= { xs = [9]; 4 }\n    0i32\n",
            "the right side of '^=' cannot change 'xs'; compute it into a 'let' first",
        ),
    ] {
        let diag = rejects_in(src, Edition::E2027, "E1014").into_data();
        assert_eq!(diag.kind, Some("borrow_conflict"), "{src}\n{diag:?}");
        assert_eq!(diag.help.as_deref(), Some(expected_help), "{src}");
    }

    // Rejections: bool, float, generic 'a, non-builtin record (with and without Bits), Tensor window.
    let bool_or =
        rejects_in("let mut b = false\nb |= true\n0", Edition::E2027, "E1005").into_data();
    assert_eq!(bool_or.kind, Some("no_instance"));
    assert!(
        bool_or.message.contains("Bits<bool>"),
        "{}",
        bool_or.message
    );

    let f64_and = rejects_in("let mut x = 1.0\nx &= 2.0\n0", Edition::E2027, "E1005").into_data();
    assert_eq!(f64_and.kind, Some("no_instance"));

    let gen_or = rejects_in(
        "def f :: Bits<'a> => 'a -> 'a -> 'a = \\x y -> { let mut a = x; a |= y; a }\n0",
        Edition::E2027,
        "E1005",
    )
    .into_data();
    assert_eq!(gen_or.kind, Some("compound_assign_unsupported_target"));
    assert_eq!(
        gen_or.message,
        "'|=' needs a concrete target type; write 'x = x | y' for a generic 'a"
    );

    let rec_bits = rejects_in(
        "record Flags { raw: i64 }\ninstance Bits<Flags> {\n    fn bit_and a b = Flags { raw: a.raw & b.raw }\n    fn bit_or a b = Flags { raw: a.raw | b.raw }\n    fn bit_xor a b = Flags { raw: a.raw ^ b.raw }\n    fn bit_not a = Flags { raw: ~a.raw }\n    fn shl a b = Flags { raw: a.raw <<< b.raw }\n    fn shr a b = Flags { raw: a.raw >>> b.raw }\n    fn ushr a b = Flags { raw: Bits.ushr a.raw b.raw }\n}\ndef main :: unit -> i32 = \\() ->\n    let mut f = Flags { raw: 1 }\n    f |= Flags { raw: 2 }\n    0i32\n",
        Edition::E2027,
        "E1005",
    )
    .into_data();
    assert_eq!(rec_bits.kind, Some("compound_assign_unsupported_target"));
    assert_eq!(rec_bits.help.as_deref(), Some("write 'x = x | y'"));

    let rec_plain = rejects_in(
        "record Plain { raw: i64 }\ndef main :: unit -> i32 = \\() ->\n    let mut p = Plain { raw: 1 }\n    p &= Plain { raw: 2 }\n    0i32\n",
        Edition::E2027,
        "E1005",
    )
    .into_data();
    assert_eq!(rec_plain.kind, Some("compound_assign_unsupported_target"));
    assert_eq!(rec_plain.help, None);

    let tensor_win = rejects_in(
        "def main :: unit -> i32 = \\() ->\n    let mut t = Tensor.of_array [4] [1, 2, 3, 4]\n    t[0..2] |= 1\n    0i32\n",
        Edition::E2028,
        "E1005",
    )
    .into_data();
    assert_eq!(tensor_win.kind, Some("compound_assign_unsupported_target"));

    // Edition 2026 rejects record field bitwise compound assignment with edition 2027 help.
    let e2026_field = rejects_in(
        "record S { x: i64 }\ndef main :: unit -> i32 = \\() ->\n    let mut s = S { x: 1 }\n    s.x |= 2\n    0i32\n",
        Edition::E2026,
        "E1012",
    )
    .into_data();
    assert_eq!(e2026_field.kind, Some("assign_to_immutable_place"));
    assert_eq!(
        e2026_field.help.as_deref(),
        Some("record fields can be updated with '|=' from edition 2027")
    );
}

/// G86: `t[k] op= e` reads its container before a key that redirects the `let mut` reference
/// the container is behind, as `t[k] = e` does. Each expected value is worked out by hand from
/// "base, then key": the update lands in the container that the reference had before the key.
#[test]
fn index_target_is_read_before_a_key_that_redirects_its_reference() {
    let dir = std::env::temp_dir().join(format!("tsuzuri-g86-redirect-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(
        &main_tz,
        r#"record Holder { items: [i64] }
record P { a: i64, b: i64 }
record Cell {r} { items: ref mut {r} [i64], tag: i64 }
record Money { cents: i64 }
instance AddAssign<Money, Money> {
    fn add_assign rhs target = target.cents += rhs.cents
}

def main :: unit -> i32 = \() ->
    let mut xs = [1, 2, 3]
    let mut ys = [4, 5, 6]
    let mut r = ref mut xs
    (deref r)[{ r = ref mut ys; 0 }] += 50
    (deref r)[1] += 7
    do! IO.writeln ($"{xs[0]} {ys[0]} {ys[1]}")
    let mut h1 = Holder { items: [1, 2, 3] }
    let mut h2 = Holder { items: [4, 5, 6] }
    let mut rh = ref mut h1
    (deref rh).items[{ rh = ref mut h2; 0 }] += 50
    rh.items[{ rh = ref mut h1; 1 }] += 70
    do! IO.writeln ($"{h1.items[0]} {h2.items[0]} {h1.items[1]} {h2.items[1]}")
    let mut ps = [P { a: 1, b: 2 }]
    let mut qs = [P { a: 5, b: 6 }]
    let mut rp = ref mut ps
    (deref rp)[{ rp = ref mut qs; 0 }].a += 50
    do! IO.writeln ($"{ps[0].a} {qs[0].a}")
    let mut g1 = [[1, 2], [3, 4]]
    let mut g2 = [[5, 6], [7, 8]]
    let mut rg = ref mut g1
    (deref rg)[{ rg = ref mut g2; 0 }][1] += 70
    (deref rg)[1][{ rg = ref mut g1; 0 }] += 9
    do! IO.writeln ($"{g1[0][1]} {g2[0][1]} {g1[1][0]} {g2[1][0]}")
    let mut vs = [1, 2, 3, 4]
    let mut ws = [5, 6, 7, 8]
    let mut s = ref mut vs[0..]
    s[{ s = ref mut ws[0..]; 0 }] += 50
    do! IO.writeln ($"{vs[0]} {ws[0]}")
    let mut cs = [1, 2, 3]
    let mut ds = [4, 5, 6]
    let mut cell = Cell { items: ref mut cs, tag: 0 }
    (deref cell.items)[{ cell = Cell { items: ref mut ds, tag: 1 }; 0 }] += 50
    let tag = cell.tag
    do! IO.writeln ($"{cs[0]} {ds[0]} {tag}")
    let mut ms = [Money { cents: 1 }]
    let mut ns = [Money { cents: 4 }]
    let mut rm = ref mut ms
    (deref rm)[{ rm = ref mut ns; 0 }] += Money { cents: 50 }
    do! IO.writeln ($"{ms[0].cents} {ns[0].cents}")
    let pick = 1
    let mut us = [1, 2, 3]
    let mut ts = [4, 5, 6]
    let mut ru = ref mut us
    (deref ru)[if pick > 0 then { ru = ref mut ts; 0 } else 1] += 50
    let mut rv = ref mut us
    (deref rv)[match pick with | 1 -> { rv = ref mut ts; 1 } | _ -> 2] += 70
    do! IO.writeln ($"{us[0]} {us[1]} {ts[0]} {ts[1]}")
    0i32
"#,
    )
    .unwrap();
    for opt in ["-O0", "-O3"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["run", "--no-cache", opt])
            .arg(&main_tz)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{opt} stderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        assert_eq!(
            stdout, "51 4 12\n51 4 2 75\n51 5\n72 6 3 16\n51 5\n51 4 1\n51 4\n51 72 4 5\n",
            "{opt}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// G86: the reference is reborrowed into a local (`$index.pin.`) only in front of a key that
/// assigns it. A key without effects, and a key with effects that leaves the reference alone (it
/// may read the container through it), keep the typed tree they had. The reborrow holds the old
/// target exclusively until the write, which the ownership pass enforces.
#[test]
fn only_a_redirecting_key_pins_the_reference_of_an_index_target() {
    use tsuzuri::check::{TypedExpr, TypedExprKind};
    fn pins(body: &TypedExpr) -> usize {
        let mut count = 0;
        let mut stack = vec![body];
        while let Some(current) = stack.pop() {
            if let TypedExprKind::Block { bindings, .. } = &current.kind {
                count += bindings
                    .iter()
                    .filter(|(local, _)| local.name.starts_with("$index.pin."))
                    .count();
            }
            let _ = current.try_for_each_child(&mut |child| {
                stack.push(child);
                Ok(())
            });
        }
        count
    }

    let source = r#"record Foo { v: i64 }
instance Index<Foo, i64, i64> {
    fn index k self = self.v + deref k
}
instance IndexMut<Foo, i64, i64> {
    fn index_mut k x self = deref self = Foo { v: (deref k) * 1000 + x }
}
def next :: ref mut i64 -> i64 = \k ->
    let cur = deref k
    deref k += 1
    cur
def id :: i64 -> i64 = \n -> n
def plain_keys :: own i64 -> i64 = \i ->
    let mut xs = [1, 2, 3]
    let mut r = ref mut xs
    let mut k = i
    (deref r)[i] += 1
    (deref r)[next (ref mut k)] += 2
    (deref r)[id (r.length - 1)] += 3
    (deref r)[{ k = 0; k }] += 4
    let mut fs = [Foo { v: 1 }, Foo { v: 2 }]
    let mut rf = ref mut fs
    (deref rf)[next (ref mut k)][id 0] += 5
    (deref rf)[id (rf.length - 1)][k] = 6
    xs[0] + fs[0].v
def redirecting_keys :: unit -> i64 = \() ->
    let mut xs = [1, 2, 3]
    let mut ys = [4, 5, 6]
    let mut r = ref mut xs
    (deref r)[{ r = ref mut ys; 0 }] += 50
    let mut fs = [Foo { v: 1 }]
    let mut gs = [Foo { v: 4 }]
    let mut rf = ref mut fs
    (deref rf)[0][{ rf = ref mut gs; 0 }] += 50
    let mut q = ref mut xs
    (deref q)[if fs.length > 0 then { q = ref mut ys; 0 } else 1] += 50
    xs[0] + ys[0] + fs[0].v + gs[0].v
plain_keys 0 + redirecting_keys ()
"#;
    let module = analyze_with_edition(source, Edition::E2027).unwrap_or_else(|error| {
        panic!("{}: {}", error.code, error.message);
    });
    let body = |name: &str| {
        &module
            .functions
            .iter()
            .find(|function| function.name.ends_with(name))
            .unwrap()
            .body
    };
    assert_eq!(pins(body("plain_keys")), 0);
    assert_eq!(pins(body("redirecting_keys")), 3);

    // The pin holds the old target exclusively until the write. A key reads the container
    // through the reference after it redirects it.
    let script = |statement: &str| {
        format!(
            "let mut xs = [1, 2, 3]\nlet mut ys = [4, 5, 6, 7]\nlet mut r = ref mut xs\n{statement}\nys[0]"
        )
    };
    emits_in(
        &script("(deref r)[{ r = ref mut ys; r.length - 2 }] += 50"),
        Edition::E2027,
    );
    // Every other access to the old target is `E1014`: a read through the reference before the
    // redirection; after it, a read by the owner's name in the key or in the right side (as for
    // `=`), and a key that replaces or moves the owner.
    for statement in [
        "(deref r)[{ let n = r.length; r = ref mut ys; n - 1 }] += 50",
        "(deref r)[{ r = ref mut ys; xs.length - 3 }] += 50",
        "(deref r)[{ r = ref mut ys; xs.length - 3 }] = 50",
        "(deref r)[{ r = ref mut ys; 0 }] += xs[1]",
        "(deref r)[{ r = ref mut ys; 0 }] = xs[1]",
        "(deref r)[{ r = ref mut ys; xs = [9, 9, 9]; 0 }] += 50",
        "(deref r)[{ r = ref mut ys; let moved = xs; moved.length - 3 }] += 50",
    ] {
        let conflict = rejects_in(&script(statement), Edition::E2027, "E1014").into_data();
        assert_eq!(conflict.kind, Some("borrow_conflict"), "{statement}");
    }
    let slice = rejects_in(
        "let mut vs = [1, 2, 3, 4]\nlet mut ws = [5, 6, 7, 8]\nlet mut s = ref mut vs[0..]\ns[{ s = ref mut ws[0..]; vs = [9]; 0 }] += 50\nws[0]",
        Edition::E2027,
        "E1014",
    )
    .into_data();
    assert_eq!(slice.kind, Some("borrow_conflict"));
    let record_held = rejects_in(
        "record Cell {r} { items: ref mut {r} [i64], tag: i64 }\nlet mut cs = [1, 2, 3]\nlet mut ds = [4, 5, 6]\nlet mut cell = Cell { items: ref mut cs, tag: 0 }\n(deref cell.items)[{ cell = Cell { items: ref mut ds, tag: 1 }; cs = [9]; 0 }] += 50\ncell.tag",
        Edition::E2027,
        "E1014",
    )
    .into_data();
    assert_eq!(record_held.kind, Some("borrow_conflict"));

    // A conflict with the pin itself names the key: an exclusive reborrow of the old target, a
    // move of the reference, and a record update that moves it into the new value of its holder.
    let pin_help = "the index target is fixed before its key, which assigns the reference that the target is read through or a value that holds it; compute the key into a 'let' first";
    for source in [
        "let mut vs = [1, 2, 3, 4]\nlet mut s = ref mut vs[0..]\ns[{ s = ref mut s[1..]; 0 }] += 50\n0".to_owned(),
        script("(deref r)[{ let t = r; r = ref mut ys; (deref t)[0] = 9; 0 }] += 50"),
        "record Cell {r} { items: ref mut {r} [i64], tag: i64 }\nlet mut cs = [1, 2, 3]\nlet mut cell = Cell { items: ref mut cs, tag: 0 }\n(deref cell.items)[{ cell = { cell with tag = cell.tag + 1 }; 0 }] += 50\ncell.tag".to_owned(),
    ] {
        let pinned = rejects_in(&source, Edition::E2027, "E1014").into_data();
        assert_eq!(pinned.help.as_deref(), Some(pin_help), "{source}");
    }
}

#[test]
fn g91_compound_assign_through_record_held_reference_reborrows_without_moving() {
    struct ScratchGuard(std::path::PathBuf);
    impl Drop for ScratchGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("scratch")
        .join("g91-compound-ref");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _guard = ScratchGuard(dir.clone());

    let main_tz = dir.join("Main.tz");
    std::fs::write(
        &main_tz,
        r#"record Cell {r} { items: ref mut {r} [i64], tag: i64 }
record View {r} { items: ref mut {r} [i64..], tag: i64 }
record VCell {r} { items: ref mut {r} Vec<i64>, tag: i64 }
record Counter {r} { value: ref mut {r} i64, step: i64 }

def main :: unit -> i32 = \() -> run 0

export def run :: i64 -> i32 = \_ ->
    let mut xs = [1, 2, 3]
    let mut h = Cell { items: ref mut xs, tag: 0 }
    (deref h.items)[h.tag] += 50
    (deref h.items)[h.tag + 1] += 70
    do! IO.writeln ($"{xs[0]} {xs[1]}")
    let mut ys = [1, 2, 3]
    let mut c2 = Cell { items: ref mut ys, tag: 0 }
    (deref c2.items)[0] += 50
    (deref c2.items)[1] += 70
    let mut zs = [1, 2, 3]
    let mut vw = View { items: ref mut zs[0..], tag: 0 }
    vw.items[vw.tag] += 50
    vw.items[vw.tag + 1] += 70
    let mut vec = Vec.of_array [1, 2, 3]
    let mut vc = VCell { items: ref mut vec, tag: 0 }
    (deref vc.items)[vc.tag] += 50
    (deref vc.items)[vc.tag + 1] += 70
    let mut total = 1
    let mut ctr = Counter { value: ref mut total, step: 50 }
    deref ctr.value += ctr.step
    deref ctr.value += 20
    do! IO.writeln ($"{ys[0]} {ys[1]} {zs[0]} {zs[1]} {vec[0]} {vec[1]} {total}")
    0i32
"#,
    )
    .unwrap();

    let expected = "51 72\n51 72 51 72 51 72 71\n";
    let wasm_runner = r#"
const fs = require("node:fs");
const bytes = fs.readFileSync(process.argv[1]);
const out = [];
let inst;
WebAssembly.instantiate(bytes, {
  tsuzuri_io: {
    write(dest, ptr, len) {
      if (dest === 1) {
        out.push(Buffer.from(new Uint8Array(inst.exports.memory.buffer, ptr, Number(len))));
      }
      return 0;
    },
    read_line() { return 1; }
  }
}).then(({ instance }) => {
  inst = instance;
  instance.exports.tz_run(0n);
  process.stdout.write(Buffer.concat(out).toString("utf8"));
}).catch((e) => { console.error(e); process.exit(1); });
"#;

    for opt in ["-O0", "-O3"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["run", "--no-cache", opt])
            .arg(&main_tz)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "native {opt} stderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
            expected,
            "native {opt}"
        );

        let wasm_file = dir.join(format!("out{opt}.wasm"));
        let build = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "--no-cache", opt, "--target", "wasm32"])
            .arg(&main_tz)
            .arg("-o")
            .arg(&wasm_file)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm32 {opt} build stderr:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run_wasm = std::process::Command::new("node")
            .arg("-e")
            .arg(wasm_runner)
            .arg(&wasm_file)
            .output()
            .unwrap();
        assert!(
            run_wasm.status.success(),
            "wasm32 {opt} run stderr:\n{}",
            String::from_utf8_lossy(&run_wasm.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run_wasm.stdout).replace("\r\n", "\n"),
            expected,
            "wasm32 {opt}"
        );
    }

    // G88 shape remains E1014 when the key exclusively borrows `h`.
    rejects_in(
        "record Cell {r} { items: ref mut {r} [i64], tag: i64 }\ndef poke :: ref mut Cell -> i64 = \\c -> { (deref c.items)[0] = 99; 0 }\nlet mut xs = [1, 2, 3]\nlet mut h = Cell { items: ref mut xs, tag: 0 }\n(deref h.items)[poke (ref mut h)] += 50\n0",
        Edition::E2027,
        "E1014",
    );
}

#[test]
fn g89_compound_assign_key_evaluates_with_shared_guard_on_base() {
    for edition in [Edition::E2027, Edition::E2028] {
        for (compound_src, simple_src) in [
            (
                "def grow :: ref mut [i64] -> i64 = \\zs -> { deref zs = [7, 8, 9]; 2 }\nlet mut zs = [1, 2]\nzs[grow (ref mut zs)] += 50\n0",
                "def grow :: ref mut [i64] -> i64 = \\zs -> { deref zs = [7, 8, 9]; 2 }\nlet mut zs = [1, 2]\nzs[grow (ref mut zs)] = 50\n0",
            ),
            (
                "let mut xs = [1, 2, 3]\nxs[{ xs = [9, 9, 9]; 0 }] += 50\n0",
                "let mut xs = [1, 2, 3]\nxs[{ xs = [9, 9, 9]; 0 }] = 50\n0",
            ),
            (
                "record Bag { xs: [i64] }\nlet mut bag = Bag { xs: [1, 2, 3] }\nbag.xs[{ bag.xs = [9, 9, 9]; 0 }] += 50\n0",
                "record Bag { xs: [i64] }\nlet mut bag = Bag { xs: [1, 2, 3] }\nbag.xs[{ bag.xs = [9, 9, 9]; 0 }] = 50\n0",
            ),
            (
                "let mut xs = [1, 2, 3]\nlet r = ref mut xs\n(deref r)[{ deref r = [9, 9, 9]; 0 }] += 50\n0",
                "let mut xs = [1, 2, 3]\nlet r = ref mut xs\n(deref r)[{ deref r = [9, 9, 9]; 0 }] = 50\n0",
            ),
            (
                "let mut grid = [[1, 2], [3, 4]]\ngrid[0][{ grid = [[9, 9], [9, 9]]; 0 }] += 50\n0",
                "let mut grid = [[1, 2], [3, 4]]\ngrid[0][{ grid = [[9, 9], [9, 9]]; 0 }] = 50\n0",
            ),
        ] {
            let compound_diag = rejects_in(compound_src, edition, "E1014");
            let simple_diag = rejects_in(simple_src, edition, "E1014");
            assert_eq!(compound_diag.message, simple_diag.message, "{compound_src}");
            assert_eq!(compound_diag.span, simple_diag.span, "{compound_src}");
        }

        // Reading the base inside the key and G86 reference redirection remain accepted.
        emits_in(
            "let mut xs = [1, 2, 3]\nxs[xs.length - 1] += 1\nlet mut ys = [4, 5, 6]\nlet mut r = ref mut xs\n(deref r)[{ r = ref mut ys; 0 }] += 10\nxs[0] + xs[2] + ys[0]",
            edition,
        );
    }
    let compound_diag = rejects_in(
        "let mut xs = [1, 2, 3]\nxs[^{ xs = [9, 9, 9]; 1 }] += 50\n0",
        Edition::E2028,
        "E1014",
    );
    let simple_diag = rejects_in(
        "let mut xs = [1, 2, 3]\nxs[^{ xs = [9, 9, 9]; 1 }] = 50\n0",
        Edition::E2028,
        "E1014",
    );
    assert_eq!(compound_diag.message, simple_diag.message);
    assert_eq!(compound_diag.span, simple_diag.span);
}

#[test]
fn g90_compound_assign_rhs_and_later_key_preserve_earlier_place() {
    struct ScratchGuard(std::path::PathBuf);
    impl Drop for ScratchGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("scratch")
        .join("g90-compound-order");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _guard = ScratchGuard(dir.clone());

    let main_tz = dir.join("Main.tz");
    std::fs::write(
        &main_tz,
        r#"record Bag { xs: [i64] }
record Foo { v: i64 }
instance Index<Foo, i64, i64> {
    fn index k self = self.v + deref k
}
instance IndexMut<Foo, i64, i64> {
    fn index_mut k x self = deref self = Foo { v: (deref k) * 1000 + x }
}
record Cell {r} { items: ref mut {r} [Foo], tag: i64 }
record Num { n: i64 }
instance AddAssign<Num, Num> {
    fn add_assign rhs self = deref self = Num { n: self.n + rhs.n }
}

def main :: unit -> i32 = \() -> run 0

export def run :: i64 -> i32 = \_ ->
    let mut xs = [1, 2, 3]
    let mut i = 0
    xs[i] += { i = 2; 50 }
    do! IO.writeln ($"{xs[0]} {xs[1]} {xs[2]}")

    let mut ps = [1, 2, 3]
    let mut qs = [4, 5, 6]
    let mut r = ref mut ps
    (deref r)[0] += { r = ref mut qs; 50 }
    do! IO.writeln ($"{ps[0]} {qs[0]}")

    let mut grid = [[1, 2], [3, 4]]
    let mut j = 0
    grid[j][{ j = 1; 0 }] += 70
    do! IO.writeln ($"{grid[0][0]} {grid[1][0]}")

    let mut bag = Bag { xs: [1, 2, 3] }
    let mut bi = 0
    bag.xs[bi] += { bi += 2; 50 }
    let mut sl_arr = [1, 2, 3]
    let mut sl_other = [4, 5, 6]
    let mut s = ref mut sl_arr[0..]
    let mut si = 0
    s[si] += { si = 2; 50 }
    s[1] += { s = ref mut sl_other[0..]; 60 }
    let mut vec = Vec.of_array [1, 2, 3]
    let mut vec2 = Vec.of_array [4, 5, 6]
    let mut vi = 0
    vec[vi] += { vi = 2; 50 }
    let mut rv = ref mut vec
    (deref rv)[1] += { rv = ref mut vec2; 60 }
    do! IO.writeln ($"{bag.xs[0]} {sl_arr[0]} {sl_arr[1]} {sl_other[1]} {vec[0]} {vec[1]} {vec2[1]}")

    let mut foo = Foo { v: 1 }
    let mut fi = 0
    foo[fi] += { fi = 2; 50 }
    let mut fs = [Foo { v: 1 }, Foo { v: 2 }]
    let mut gs = [Foo { v: 4 }, Foo { v: 5 }]
    let mut fj = 0
    fs[fj][{ fj = 1; 0 }] += 70
    let mut rf = ref mut fs
    (deref rf)[1][0] += { rf = ref mut gs; 80 }
    let mut nums = [Num { n: 1 }]
    let mut nums2 = [Num { n: 4 }]
    let mut rn = ref mut nums
    (deref rn)[0] += { rn = ref mut nums2; Num { n: 50 } }
    do! IO.writeln ($"{foo.v} {fs[0].v} {fs[1].v} {gs[1].v} {nums[0].n} {nums2[0].n}")

    let mut cs = [Foo { v: 1 }]
    let mut es = [Foo { v: 9 }]
    let mut cell = Cell { items: ref mut cs, tag: 0 }
    let mut other = Cell { items: ref mut gs, tag: 0 }
    let o = ref mut other
    (deref cell.items)[0][{ o.items = ref mut es; cell.items.length - 1 }] += 50
    do! IO.writeln ($"{cs[0].v}")
    0i32
"#,
    )
    .unwrap();

    let expected = "51 2 3\n51 4\n71 3\n51 51 62 5 51 62 5\n51 71 82 5 51 4\n51\n";
    let wasm_runner = r#"
const fs = require("node:fs");
const bytes = fs.readFileSync(process.argv[1]);
const out = [];
let inst;
WebAssembly.instantiate(bytes, {
  tsuzuri_io: {
    write(dest, ptr, len) {
      if (dest === 1) {
        out.push(Buffer.from(new Uint8Array(inst.exports.memory.buffer, ptr, Number(len))));
      }
      return 0;
    },
    read_line() { return 1; }
  }
}).then(({ instance }) => {
  inst = instance;
  instance.exports.tz_run(0n);
  process.stdout.write(Buffer.concat(out).toString("utf8"));
}).catch((e) => { console.error(e); process.exit(1); });
"#;

    for opt in ["-O0", "-O3"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["run", "--no-cache", opt])
            .arg(&main_tz)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "native {opt} stderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
            expected,
            "native {opt}"
        );

        let wasm_file = dir.join(format!("out{opt}.wasm"));
        let build = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "--no-cache", opt, "--target", "wasm32"])
            .arg(&main_tz)
            .arg("-o")
            .arg(&wasm_file)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm32 {opt} build stderr:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run_wasm = std::process::Command::new("node")
            .arg("-e")
            .arg(wasm_runner)
            .arg(&wasm_file)
            .output()
            .unwrap();
        assert!(
            run_wasm.status.success(),
            "wasm32 {opt} run stderr:\n{}",
            String::from_utf8_lossy(&run_wasm.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run_wasm.stdout).replace("\r\n", "\n"),
            expected,
            "wasm32 {opt}"
        );
    }

    // Tensor index local mutation and IndexBorrowMut window RHS reference redirection update the
    // original target rather than the redirected reference target.
    let win_dir = dir.join("window");
    std::fs::create_dir_all(&win_dir).unwrap();
    let win_tz = win_dir.join("Main.tz");
    std::fs::write(
        &win_tz,
        r#"def main :: unit -> i32 = \() ->
    let mut t = Tensor.zeros [3]
    let mut i = 0
    t[i] += { i = 2; 50.0 }
    let mut ps = [Tensor.zeros [2]]
    let mut qs = [Tensor.ones [2]]
    let mut r = ref mut ps
    (deref r)[0][0..<1] += { r = ref mut qs; 50.0 }
    do! IO.writeln ($"{t[0]} {ps[0][0]} {qs[0][0]}")
    0i32
"#,
    )
    .unwrap();
    let win_out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["run", "--no-cache", "-O0"])
        .arg(&win_tz)
        .output()
        .unwrap();
    assert!(
        win_out.status.success(),
        "window stderr:\n{}",
        String::from_utf8_lossy(&win_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&win_out.stdout).replace("\r\n", "\n"),
        "50 50 1\n"
    );

    // Post-G86 shapes:
    // 1. Redirection through a live exclusive alias `c = ref mut cell` is now E1014, matching `=`.
    let alias_hdr = "record Foo { v: i64 }\ninstance Index<Foo, i64, i64> { fn index k self = self.v + deref k }\ninstance IndexMut<Foo, i64, i64> { fn index_mut _k x self = deref self = Foo { v: x } }\nrecord Cell {r} { items: ref mut {r} [Foo], tag: i64 }\n";
    for op in ["+=", "="] {
        let diag = rejects_in(
            &format!(
                "{alias_hdr}let mut cs = [Foo {{ v: 1 }}]\nlet mut ds = [Foo {{ v: 4 }}]\nlet mut cell = Cell {{ items: ref mut cs, tag: 0 }}\nlet c = ref mut cell\n(deref cell.items)[0][{{ c.items = ref mut ds; 0 }}] {op} 50\ncs[0].v"
            ),
            Edition::E2027,
            "E1014",
        )
        .into_data();
        assert_eq!(diag.kind, Some("borrow_conflict"), "{op}");
    }

    // 2 & 3. Record update moving a pinned reference and reading through `r` before redirecting
    // remain E1014 with the pin help, and touching the old owner in RHS after RHS redirection is E1014.
    let pin_help = "the index target is fixed before its key, which assigns the reference that the target is read through or a value that holds it; compute the key into a 'let' first";
    for src in [
        format!(
            "{alias_hdr}let mut cs = [Foo {{ v: 1 }}]\nlet mut cell = Cell {{ items: ref mut cs, tag: 0 }}\n(deref cell.items)[0][{{ cell = {{ cell with tag = cell.tag + 1 }}; 0 }}] += 50\ncell.tag"
        ),
        "let mut xs = [1, 2, 3]\nlet mut ys = [4, 5, 6]\nlet mut r = ref mut xs\n(deref r)[{ let n = r.length; r = ref mut ys; n - 1 }] += 1\nys[0]".to_owned(),
    ] {
        let diag = rejects_in(&src, Edition::E2027, "E1014").into_data();
        assert_eq!(diag.help.as_deref(), Some(pin_help), "{src}");
    }
    rejects_in(
        "let mut ps = [1, 2, 3]\nlet mut qs = [4, 5, 6]\nlet mut r = ref mut ps\n(deref r)[0] += { r = ref mut qs; ps[1] }\n0",
        Edition::E2027,
        "E1014",
    );
}
