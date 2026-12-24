//! Owned aggregates keep their slot inside a function (PR63): no aggregate `phi`, no copy where a
//! pattern takes apart a tuple that was just made, one slot for a parameter of a self tail call.
use std::process::Command;

use tsuzuri::check::CheckedModule;
use tsuzuri::llvm::{self, DropPlanMode};
use tsuzuri::syntax::Edition;
use tsuzuri::{analyze, analyze_with_edition};

const BAG: &str = "%tz.record.Main.Bag";
const BIG: &str = "%tz.record.Main.Big";

/// A `Bag` has 56 bytes, a `Big` 384. A callee writes a result of more than 64 bytes that it has to
/// drop where its caller wants it (`sret`, or the storage of an argument of the same type: PR64).
const PRELUDE: &str = "\
record Bag { left: Vec<i64>, right: Vec<i64>, size: i64 }
record Big { bag: Bag, pad: [i64; 41] }
@inline(never)
def sink :: own Bag -> i64 = \\taken -> Vec.len (ref taken.left)
@inline(never)
def make :: i64 -> Bag = \\n -> Bag { left: Vec.push_owned n (Vec.empty()), right: Vec.empty(), size: n }
@inline(never)
def trade :: own Bag -> own Bag -> (Bag * Bag) = \\a b -> (b, a)
@inline(never)
def step :: own Big -> (i64 * Big) = \\big -> (big.pad[0], big)
@inline(never)
def width :: own Big -> i64 = \\big -> big.pad[1]
";

fn emit(module: &CheckedModule, wasm: bool, mode: DropPlanMode) -> String {
    let options = llvm::EmitOptions {
        entry: llvm::Entry::Library,
        wasm,
        wasm_simd128: false,
        debug_output: false,
        runtime_objects: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    };
    llvm::emit_with_drop_plan(module, options, mode).unwrap()
}

/// The body of `Main.f` of `source`, which follows `PRELUDE`, the same for both targets but for the
/// sizes of their types.
fn body(source: &str, mode: DropPlanMode) -> String {
    let source = format!("{PRELUDE}{source}\n");
    let module = analyze(&source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let [native, wasm] = [false, true].map(|wasm| {
        let ir = emit(&module, wasm, mode);
        assert_eq!(ir, emit(&module, wasm, mode));
        let start = ir.find("@tz.fn.Main.f(").unwrap();
        let start = ir[..start].rfind("define internal ").unwrap();
        ir[start..start + ir[start..].find("\n}\n").unwrap() + 3].to_owned()
    });
    let shape = |body: &str| (slots(body, ""), phis(body), body.lines().count());
    assert_eq!(shape(&native), shape(&wasm), "{native}\n{wasm}");
    native
}

/// The slots of type `ty` in `body`, or of any type.
fn slots(body: &str, ty: &str) -> usize {
    body.lines()
        .filter_map(|line| line.split_once(" = alloca "))
        .filter(|(_, rest)| ty.is_empty() || rest.starts_with(&format!("{ty},")))
        .count()
}

/// The `phi`s of an aggregate type.
fn phis(body: &str) -> usize {
    body.lines()
        .filter_map(|line| line.split_once(" = phi "))
        .filter(|(_, rest)| rest.starts_with(['%', '{', '[']))
        .count()
}

/// The loads and stores of whole values of type `ty`.
fn copies(body: &str, ty: &str) -> usize {
    body.matches(&format!(" = load {ty}, ptr ")).count()
        + body.matches(&format!("  store {ty} ")).count()
}

/// `source` with every aggregate kept in its slot, and as it was before.
fn both(source: &str) -> [String; 2] {
    [DropPlanMode::Static, DropPlanMode::Off].map(|mode| body(source, mode))
}

#[test]
fn a_tuple_taken_apart_at_once_is_never_made() {
    let [kept, copied] = both(
        "def f :: own Bag -> own Bag -> i64 = \\x y ->\n    let (a, b) = (x, y)\n    sink a * 10 + sink b",
    );
    // The parameters have the only slots, and nothing copies them but the calls that take them.
    assert_eq!((slots(&kept, ""), slots(&kept, BAG)), (2, 2), "{kept}");
    assert!(!kept.contains("insertvalue"), "{kept}");
    assert_eq!(copies(&kept, BAG), 2 + 2, "{kept}");
    assert_eq!(slots(&copied, BAG), 4, "{copied}");
}

#[test]
fn branches_that_exchange_two_values_meet_in_their_slots() {
    let [kept, copied] = both(
        "def f :: bool -> own Bag -> own Bag -> i64 = \\c x y ->\n    let (a, b) = if c then (x, y) else (y, x)\n    sink a * 10 + sink b",
    );
    assert_eq!((slots(&kept, ""), phis(&kept)), (2, 0), "{kept}");
    // The branch that passes them on writes nothing. The other one reads both before it writes.
    let (passing, exchanging) = kept
        .split_once("\nb0:\n")
        .and_then(|(_, rest)| rest.split_once("\nb1:\n"))
        .unwrap();
    assert_eq!(passing, "  br label %b2", "{kept}");
    let exchanging = exchanging.split_once("\nb2:\n").unwrap().0;
    let order: Vec<_> = exchanging
        .lines()
        .filter(|line| line.contains(BAG))
        .map(|line| line.contains(" = load "))
        .collect();
    assert_eq!(order, [true, true, false, false], "{kept}");
    assert_eq!(phis(&copied), 1, "{copied}");
}

#[test]
fn a_call_in_one_branch_writes_the_slots_that_the_other_passes_on() {
    let [kept, copied] = both(
        "def f :: i64 -> own Bag -> own Bag -> i64 = \\n x y ->\n    let (a, b) = match n with | 0 -> trade x y | 1 -> (x, y) | _ -> (make n, { x with right = y.right })\n    sink a * 10 + sink b",
    );
    // `y` gives up only a part in the last arm, so it keeps its slot to itself.
    assert_eq!((slots(&kept, BAG), phis(&kept)), (3, 0), "{kept}");
    assert_eq!(phis(&copied), 1, "{copied}");
}

#[test]
fn branches_of_one_value_meet_in_a_slot() {
    for (value, expected) in [
        ("if c then { x with size = 4 } else x", 1),
        (
            "match n with | 0 -> x | 1 -> (if c then x else sink x |> make) | _ -> sink x |> make",
            1,
        ),
        // `x` stays where it is in the second branch, so the value needs a slot of its own.
        ("if c then x else make 1", 2),
    ] {
        let source = format!(
            "def f :: bool -> i64 -> own Bag -> i64 = \\c n x ->\n    let v = {value}\n    sink v"
        );
        let [kept, copied] = both(&source);
        assert_eq!((slots(&kept, BAG), phis(&kept)), (expected, 0), "{kept}");
        assert!(phis(&copied) > 0, "{copied}");
        // The argument of a call meets there too, and then goes to the callee as a value.
        let [kept, _] = both(&format!(
            "def f :: bool -> i64 -> own Bag -> i64 = \\c n x -> sink ({value}) + 1"
        ));
        assert_eq!((slots(&kept, BAG), phis(&kept)), (expected, 0), "{kept}");
    }
}

#[test]
fn an_update_of_a_moved_record_stays_in_its_slot() {
    let [kept, _] = both(
        "def f :: own Bag -> Bag = \\x ->\n    let y = { x with size = 1 }\n    let z = { y with left = Vec.push_owned 2 y.left }\n    { z with size = 3 }",
    );
    assert_eq!(slots(&kept, ""), 1, "{kept}");
    // In at the start, out at the end.
    assert_eq!(copies(&kept, BAG), 2, "{kept}");
}

#[test]
fn a_callee_writes_the_tuple_that_the_pattern_takes_apart() {
    let [kept, copied] =
        both("def f :: own Big -> i64 = \\x ->\n    let (n, y) = step x\n    width y + n");
    // `step` leaves `Big` in the storage of its argument (PR64), which is the slot of `x`. `y` takes
    // it over, so nothing makes a slot or copies a `Big`, and the call has no `sret` for the tuple.
    let call = kept
        .lines()
        .find(|line| line.contains("@tz.fn.Main.step("))
        .unwrap();
    assert!(call.ends_with("@tz.fn.Main.step(ptr %arg0)"), "{kept}");
    assert_eq!(
        (slots(&kept, BIG), slots(&kept, ""), copies(&kept, BIG)),
        (0, 1, 0),
        "{kept}"
    );
    assert_eq!(slots(&copied, BIG), 2, "{copied}");
    assert_eq!(slots(&copied, ""), 4, "{copied}");
}

/// LLVM does not take the slot that a callee writes apart, so it would not see there that the second
/// drop of a value that moves on some paths only has nothing to free.
#[test]
fn a_part_whose_drop_depends_on_the_path_has_a_slot_of_its_own() {
    let [kept, _] = both(
        "def f :: bool -> own Big -> i64 = \\c x ->\n    let (n, y) = step x\n    let m = if c then width y else 0\n    n + m",
    );
    assert_eq!((slots(&kept, BIG), slots(&kept, "")), (2, 3), "{kept}");
}

#[test]
fn a_parameter_of_a_self_tail_call_has_one_slot_for_all_rounds() {
    let [kept, copied] = both(
        "def rec f :: i64 -> own Bag -> own Bag -> i64 = \\n a b ->\n    if n == 0 then sink a * 10 + sink b\n    elif n == 7 then f (n - 1) b a\n    elif n % 2 == 0 then f (n - 1) ({ a with size = n }) b\n    else\n        let (c, d) = if n == 5 then trade a b else (a, b)\n        f (n - 1) c d",
    );
    let (entry, rounds) = kept.split_once("\nloop:\n").unwrap();
    assert_eq!(slots(&kept, BAG), 2, "{kept}");
    assert_eq!(
        entry.matches(&format!("  store {BAG} %arg")).count(),
        2,
        "{kept}"
    );
    assert_eq!(phis(&kept), 0, "{kept}");
    // Two values out for the last calls and for `trade`, and an exchange. `trade` returns its tuple
    // through an `sret` (112 bytes of values that need a drop), from which `memcpy`s fill the slots.
    assert_eq!(copies(rounds, BAG), 2 + 2 + 4, "{kept}");
    assert_eq!(rounds.matches("@llvm.memcpy").count(), 2, "{kept}");
    let rounds = copied.split_once("\nloop:\n").unwrap().1;
    assert_eq!(phis(rounds), 3, "{copied}");
    assert!(rounds.contains(&format!("  store {BAG} %p1")), "{copied}");
}

#[test]
fn a_slot_that_gets_another_value_is_not_taken_over() {
    let [kept, _] = both(
        "def f :: own Bag -> i64 = \\x ->\n    let mut v = x\n    let (w, n) = (v, 1)\n    v = make 3\n    sink w * 10 + sink v + n",
    );
    // `v` takes the slot of `x` over, but `w` needs one while `v` gets its next value.
    assert_eq!(slots(&kept, BAG), 2, "{kept}");
    let [kept, _] = both(
        "def f :: bool -> own Bag -> i64 = \\c x ->\n    let (w, n) = if c then (x, 1) else (make 2, 2)\n    if n == 1 then sink w else sink w + 1",
    );
    // `x` is still there after the branch that does not take it.
    assert_eq!(slots(&kept, BAG), 2, "{kept}");
}

/// In the branch that is not taken over, `held` has the slot of `x` until its value has been stored.
#[test]
fn a_slot_where_branches_meet_goes_to_nobody_inside_them() {
    let [kept, _] = both(
        "def f :: bool -> own Bag -> own Bag -> i64 = \\c x y ->\n    let (w, n) =\n        if c then (x, sink y)\n        else\n            let (held, other) = (x, y)\n            (make held.size, sink held + sink other)\n    sink w + n",
    );
    assert_eq!((slots(&kept, BAG), phis(&kept)), (3, 0), "{kept}");
}

#[test]
fn owned_aggregates_return_through_one_slot_unless_a_call_may_be_the_last_thing() {
    let [kept, copied] = both(
        "def f :: i64 -> own Bag -> (i64 * Bag) = \\n x ->\n    if n == 0 then (1, x) elif n == 1 then (2, { x with size = 2 }) else (3, make 3)",
    );
    assert_eq!(kept.matches("\n  ret ").count(), 1, "{kept}");
    assert_eq!(copied.matches("\n  ret ").count(), 3, "{copied}");
    // LLVM may turn this call into a jump only if its result is returned as it is.
    let [kept, _] = both(
        "def f :: i64 -> own Bag -> own Bag -> (Bag * Bag) = \\n x y -> if n == 0 then (x, y) else trade x y",
    );
    assert_eq!(kept.matches("\n  ret ").count(), 2, "{kept}");
}

#[test]
fn small_values_and_debug_builds_keep_their_code() {
    // 32 bytes or less, or nothing to drop.
    for (ty, value) in [
        ("Vec<i64>", "Vec.empty()"),
        ("(Vec<i64> * i64)", "(Vec.empty(), 1)"),
        ("[i64; 8]", "FixedArray.init (\\i -> i)"),
    ] {
        let [kept, copied] = both(&format!(
            "def f :: bool -> own {ty} -> {ty} = \\c x ->\n    let y = if c then x else {value}\n    y"
        ));
        let aggregates = |body: &str| (phis(body), slots(body, ""));
        assert_eq!(aggregates(&kept), aggregates(&copied), "{kept}\n{copied}");
    }
}

/// A directory of this process that goes away with the test.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("tsuzuri-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The fixture writes down the order of its drops and compares the blocks that it allocates and
/// frees, also for 100,000 rounds of a self tail call. Its expected values follow from the rules of
/// the language, worked out by hand and, for the long loops, with a model of the two sizes.
#[test]
fn the_same_values_drop_in_the_same_order() {
    let root = Scratch::new("slot-forwarding-run");
    std::fs::write(
        root.0.join("Main.tz"),
        include_str!("fixtures/slot_forwarding/Main.tz"),
    )
    .unwrap();
    for mode in ["static", "off", "audit"] {
        for target in ["native", "wasm32"] {
            for level in ["-O0", "-O3"] {
                let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                    .args(["test", level, "--target", target])
                    .arg(&root.0)
                    .env("TSUZURI_CACHE_DIR", root.0.join("cache"))
                    .env("TSUZURI_DROP_PLAN", mode)
                    .output()
                    .unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(
                    output.status.success() && stdout.contains("10 passed; 0 failed"),
                    "{mode} {target} {level}\n{stdout}\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    }
}

/// The run above says nothing about the slots unless the fixture uses them.
#[test]
fn the_fixture_keeps_its_aggregates_in_slots() {
    let source = include_str!("fixtures/slot_forwarding/Main.tz");
    let module = analyze_with_edition(source, Edition::E2028).unwrap();
    // The functions with a `phi` of a `Bag` or of something that holds one.
    let merges = |mode: DropPlanMode| {
        let ir = emit(&module, false, mode);
        let mut found = Vec::new();
        for body in ir.split("\ndefine ").skip(1) {
            let body = body.split("\n}\n").next().unwrap();
            let name = body.split_once("@tz.fn.Main.").map(|(_, rest)| rest);
            let merged = body
                .lines()
                .filter_map(|line| line.split_once(" = phi "))
                .filter(|(_, rest)| rest.contains(BAG) || rest.contains(BIG))
                .count();
            if let (Some(name), true) = (name, merged > 0) {
                found.push(name.split('(').next().unwrap().to_owned());
            }
        }
        found
    };
    // The parameter of `fresh` gets a new value in every round, so it has no slot for all of them.
    assert_eq!(merges(DropPlanMode::Static), ["fresh"]);
    assert!(merges(DropPlanMode::Off).len() > 10);
}

#[test]
fn unreachable_branch_does_not_share_its_slot() {
    let [kept, _] = both(
        "def f :: i64 -> own Bag -> i64 = \\n x ->\n    let c = if n == 2 then { return 0; x } else make n\n    sink c",
    );
    assert_eq!(slots(&kept, BAG), 2, "{kept}");
}

#[test]
fn nested_part_of_meeting_slot_is_not_taken_over_and_disjoint_part_stays_forwarded() {
    let [kept, _] = both(
        "record Case { bag: Bag, more: Vec<i64> }\nrecord Outer { item: Case, rest: Case }\ndef f :: bool -> own Outer -> i64 = \\c outer ->\n    let Outer { item: item, rest: _ } = outer\n    let current =\n        if c then\n            let Case { bag: held, more: more } = item\n            Case { bag: make held.size, more: more }\n        else item\n    sink current.bag",
    );
    assert_eq!(slots(&kept, BAG), 1, "{kept}");

    let [apart, _] = both(
        "record Case { bag: Bag, more: Vec<i64> }\nrecord Two { left: Case, right: Case }\n@inline(never)\ndef shown_case :: own Case -> i64 = \\c -> sink c.bag\ndef f :: bool -> own Two -> i64 = \\c two ->\n    let Two { left: left, right: right } = two\n    let mut other = 0\n    let current =\n        if c then\n            let Case { bag: held, more: more } = right\n            other = shown_case left\n            Case { bag: make (held.size + 5), more: more }\n        else\n            other = shown_case right\n            left\n    sink current.bag + other",
    );
    assert_eq!(slots(&apart, BAG), 0, "{apart}");
}
