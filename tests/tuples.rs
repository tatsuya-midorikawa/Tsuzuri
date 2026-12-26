use std::path::PathBuf;
use std::process::Command;

use tsuzuri::check::semantic::Role;
use tsuzuri::formatter::{ast_fingerprint, format_source_with_edition};
use tsuzuri::syntax::{Edition, SourceKind};
use tsuzuri::{analyze_modules_with_semantics, analyze_with_edition, llvm, parser};

fn accepts_2027(source: &str) {
    let module = analyze_with_edition(source, Edition::E2027)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "{source}"
        );
    }
}

fn rejects_2027(source: &str, code: &str) {
    let error = analyze_with_edition(source, Edition::E2027).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn tuple_destructuring_assignment_formats_and_indexes_in_lsp() {
    let source = "\
record State { len: i64, off: i64 }

def update :: i64 -> i64 -> i64
fn update x0 y0 =
    let mut a = x0
    let mut b = y0
    let mut st = State { len: 0, off: 0 }
    let mut arr = [10, 20]
    (a, b) = (b, a)
    (st.len, _, (st.off, arr[0])) = (a + 1, 999, (b + 2, a + b))
    st.len + st.off + arr[0]
";
    for edition in [Edition::E2026, Edition::E2027] {
        let formatted = format_source_with_edition(
            "Main.tz",
            source.replace("arr[0]", "b").as_str(),
            SourceKind::Code,
            edition,
        )
        .unwrap();
        let again =
            format_source_with_edition("Main.tz", &formatted.formatted, SourceKind::Code, edition)
                .unwrap();
        assert!(!again.changed, "{edition}: {}", again.formatted);
        let parsed_a = parser::parse_with_source(&formatted.formatted, 0, edition).unwrap();
        let parsed_b = parser::parse_with_source(&again.formatted, 0, edition).unwrap();
        assert_eq!(ast_fingerprint(parsed_a), ast_fingerprint(parsed_b));
    }

    let formatted_2027 =
        format_source_with_edition("Main.tz", source, SourceKind::Code, Edition::E2027).unwrap();
    let round_trip = format_source_with_edition(
        "Main.tz",
        &formatted_2027.formatted,
        SourceKind::Code,
        Edition::E2027,
    )
    .unwrap();
    assert!(!round_trip.changed);

    // LSP semantic index resolves write occurrences and definitions on LHS variables without
    // leaking internal generated locals.
    let lsp_src = "\
def update :: i64 -> i64 -> i64
fn update x0 y0 =
    let mut a = x0
    let mut b = y0
    let mut c = 0
    (a, _, (b, c)) = (b, 99, (a, x0 + y0))
    a + b + c
";
    let (_, index) = analyze_modules_with_semantics(&[("Main.tz", lsp_src)]).unwrap();
    assert!(
        index
            .definitions
            .iter()
            .filter(|def| def.span.source == Some(0))
            .all(|def| !def.name.starts_with('$')),
        "generated locals must not appear in LSP definitions"
    );
    let assign_offset = lsp_src.find("(a, _, (b, c))").unwrap() + 1;
    let occ = index
        .occurrence_at(0, assign_offset)
        .expect("occurrence on LHS 'a' in tuple assignment");
    assert_eq!(occ.role, Role::Write);
    assert_eq!(index.definitions[occ.definition].name, "a");
}

#[test]
fn tuple_destructuring_assignment_checks_types_places_and_rejections() {
    for source in [
        // Swap on scalars and owned strings, contextual literal typing, and nested tuples.
        "let mut a: i32 = 10\nlet mut b: f32 = 2.5\n(a, b) = (20, 3.5)\n(a as i64) + (b as i64)",
        "let mut s = \"left\"\nlet mut t = \"right\"\n(s, t) = (t, s)\ns.length * 10 + t.length",
        "let mut a = 1\nlet mut b = 2\nlet mut c = 3\n(a, (b, c)) = (10, (20, 30))\n(_, _) = (\"drop_a\", \"drop_b\")\na + b + c",
        // Record fields, built-in arrays, fixed arrays, Vec, A51 `Array.at_mut` and `ref mut arr[i]`, and Matrix `IndexMut`.
        "record Pair { x: i64, y: i64 }\n\
         let mut r = Pair { x: 1, y: 2 }\n\
         let mut arr = [10, 20, 30]\n\
         let mut fix: [i64; 2] = [4, 5]\n\
         let mut v = Vec.of_array [7, 8]\n\
         (r.x, arr[1]) = (arr[1], r.x)\n\
         (fix[0], v[1]) = (v[1], fix[0])\n\
         (deref (Array.at_mut 0 (ref mut arr)), r.y) = (arr[2], arr[0])\n\
         let slot = ref mut fix[1]\n\
         (deref slot, r.x) = (99, 88)\n\
         let mut m: Tensor<f64> = Tensor.zeros [2, 2]\n\
         (m[0, 1], arr[2]) = (4.5, 12)\n\
         r.x + r.y + arr[0] + arr[1] + arr[2] + fix[0] + fix[1] + v[1] + (m[0, 1] as i64)",
        // Distinct `ref mut` parameters do not alias.
        "def swap_refs :: ref mut i64 -> ref mut i64 -> unit\n\
         fn swap_refs p q = (deref p, deref q) = (deref q, deref p)\n\
         let mut x = 3\n\
         let mut y = 8\n\
         swap_refs (ref mut x) (ref mut y)\n\
         x * 10 + y",
    ] {
        accepts_2027(source);
    }

    for (source, code) in [
        // Immutable binding on LHS -> E1014.
        (
            "let immut_x = 1\nlet mut mut_y = 2\n(immut_x, mut_y) = (3, 4)\nmut_y",
            "E1014",
        ),
        // Non-place literal on LHS -> E1012.
        ("let mut y = 2\n(1, y) = (3, 4)\ny", "E1012"),
        // Bare wildcard outside tuple LHS is not an identifier -> E1002.
        ("_ = 1", "E1002"),
        // Type mismatch and arity mismatch -> E1003.
        (
            "let mut x: i64 = 1\nlet mut y: i64 = 2\n(x, y) = (\"bad\", 2)\nx",
            "E1003",
        ),
        (
            "let mut x = 1\nlet mut y = 2\n(x, y) = (1, 2, 3)\nx",
            "E1003",
        ),
        ("let mut x = 1\nlet mut y = 2\n(x, y) = 42\nx", "E1003"),
        // Duplicate or overlapping LHS places -> E1014.
        ("let mut x = 1\n(x, x) = (2, 3)\nx", "E1014"),
        (
            "let mut x = 1\nlet mut y = 2\n(x, (y, x)) = (1, (2, 3))\nx + y",
            "E1014",
        ),
        (
            "record R { x: i64, y: i64 }\nlet mut r = R { x: 1, y: 2 }\n(r, r.x) = (R { x: 3, y: 4 }, 5)\nr.x",
            "E1014",
        ),
        (
            "record R { x: i64, y: i64 }\nlet mut r = R { x: 1, y: 2 }\n(r.x, r) = (5, R { x: 3, y: 4 })\nr.x",
            "E1014",
        ),
        (
            "record R { x: i64, y: i64 }\nlet mut r = R { x: 1, y: 2 }\n(r.x, r.x) = (5, 6)\nr.x",
            "E1014",
        ),
        (
            "let mut arr = [1, 2]\n(arr, arr[0]) = ([3, 4], 5)\narr[0]",
            "E1014",
        ),
        (
            "let mut arr = [1, 2]\n(arr[0], arr[0]) = (3, 4)\narr[0]",
            "E1014",
        ),
        (
            "let mut arr = [1, 2]\nlet i = 0\n(arr[i], arr[i]) = (3, 4)\narr[0]",
            "E1014",
        ),
        (
            "let mut m: Tensor<f64> = Tensor.zeros [2, 2]\n(m[0, 1], m[0, 1]) = (1.0, 2.0)\n0",
            "E1014",
        ),
        // Aliased `ref mut` overlapping LHS in either order -> E1014.
        (
            "let mut x = 1\nlet p = ref mut x\n(deref p, x) = (2, 3)\nx",
            "E1014",
        ),
        (
            "let mut x = 1\nlet p = ref mut x\n(x, deref p) = (2, 3)\nx",
            "E1014",
        ),
        // Live shared borrow during tuple assignment -> E1014.
        (
            "let mut x = \"abc\"\nlet mut y = 1\nlet b = ref x\n(x, y) = (\"def\", 2)\nb.length + y",
            "E1014",
        ),
        // A31: local borrow stored into outer reference through tuple assignment -> E1013.
        (
            "let global = \"global\"\nlet mut outer_ref = ref global\n{ let local = \"short\" + \"!\"; (outer_ref, _) = (ref local, 0) }\nouter_ref.length",
            "E1013",
        ),
    ] {
        rejects_2027(source, code);
    }
}

#[test]
fn tuple_destructuring_assignment_executes_on_native_wasm_and_asan() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/scratch/b14_tuple_assign");
    let _ = std::fs::remove_dir_all(&dir);
    let native_dir = dir.join("native");
    let wasm_dir = dir.join("wasm");
    let trap_dir = dir.join("trap");
    std::fs::create_dir_all(&native_dir).unwrap();
    std::fs::create_dir_all(&wasm_dir).unwrap();
    std::fs::create_dir_all(&trap_dir).unwrap();

    let shared_lib = r#"record Resource { id: i64, text: string, log: Rc<Atomic<i64>> }

instance Drop<Resource> {
    fn drop value =
        let atom = Rc.get (ref value.log)
        let prev = Atomic.load atom
        Atomic.store atom (prev * 100 + value.id)
}

def make_res :: i64 -> string -> ref Rc<Atomic<i64>> -> Resource
fn make_res id tag log =
    Resource { id: id, text: tag + "_res", log: Rc.share log }

record PairState { x: i64, y: i64 }

const def const_fib_and_swap :: i64 -> i64
fn const_fib_and_swap n =
    let mut prev = 0
    let mut curr = 1
    let mut step = 0
    while step < n do
        (prev, curr) = (curr, prev + curr)
        step = step + 1
    let mut st = PairState { x: prev, y: curr }
    let mut arr = [10, 20]
    (st.x, arr[0]) = (arr[1], st.y)
    st.x * 1000 + arr[0]

const ConstCheck: i64 = const_fib_and_swap 7

def run_drop_and_order :: ref Rc<Atomic<i64>> -> i64 -> i64
fn run_drop_and_order log seed =
    // 1. Swap two user-Drop values without temporary variables: zero drops during swap!
    let mut r1 = make_res 11 "a" log
    let mut r2 = make_res 22 "b" log
    (r1, r2) = (r2, r1)
    let after_swap_log = Atomic.load (Rc.get log)

    // 2. `(r1, _, r2) = triple`: old r1 (now 22) drops first, old r2 (now 11) drops second,
    //    and discarded middle wildcard (44) drops at statement end!
    (r1, _, r2) = (make_res 33 "c" log, make_res 44 "mid" log, make_res 55 "d" log)
    let after_triple_log = Atomic.load (Rc.get log)

    // 3. Evaluation order: RHS first (1), then LHS index 0 (2), then LHS index 1 (3) => 123,
    //    plus nested tuple, string swap, and A51 `Array.at_mut` swap.
    let mut order = 0
    let mut arr = [1, 2, 3]
    let mut st = PairState { x: 0, y: 0 }
    (arr[{ order = order * 10 + 2; 0 }], (st.x, arr[{ order = order * 10 + 3; 2 }])) =
        { order = order * 10 + 1; (70, (seed + 5, 90)) }
    (arr[0], arr[2]) = (arr[2], arr[0])
    (deref (Array.at_mut 1 (ref mut arr)), st.y) = (arr[0] + arr[2], st.x + 1)

    let mut s1 = "alpha" + "_1"
    let mut s2 = "beta" + "_22"
    (s1, s2) = (s2, s1)

    let mut prev = 0
    let mut curr = 1
    let mut k = 0
    while k < 7 do
        (prev, curr) = (curr, prev + curr)
        k = k + 1

    if after_swap_log == 0
        && after_triple_log == 221144
        && order == 123
        && arr[0] == 90
        && arr[1] == 160
        && arr[2] == 70
        && st.x == seed + 5
        && st.y == seed + 6
        && s1.length == 7
        && s2.length == 7
        && curr == 21
        && r1.id == 33
        && r2.id == 55
    then
        1
    else
        0

export def verify_tuple_assign :: i64 -> i64
fn verify_tuple_assign seed =
    let log = Rc.new (Atomic.create 0)
    let ok = run_drop_and_order (ref log) seed
    // Scope exit of `run_drop_and_order` drops `r2` (55) then `r1` (33) in LIFO order:
    // 22 -> 11 -> 44 -> 55 -> 33 => 2211445533.
    let final_log = Atomic.load (Rc.get (ref log))
    if ok == 1 && final_log == 2211445533 && ConstCheck == 20021 then 1 else 0
"#;

    let native_src = format!(
        "{shared_lib}\n\
def main :: unit -> i32\n\
fn main _unit =\n\
    let mark = Alloc.snapshot ()\n\
    let ok = verify_tuple_assign 10\n\
    let stats = Alloc.since mark\n\
    if ok == 1 && stats.allocs > 0 && stats.allocs == stats.frees then 0i32 else 1i32\n"
    );

    let trap_src = "\
record Boxed { x: i64 }
def main :: unit -> i32
fn main _unit =
    let mut b = Boxed { x: 0 }
    let mut arr = [10, 20]
    (b.x, arr[5]) = (1, 2)
    b.x as i32
";

    std::fs::write(native_dir.join("Main.tz"), &native_src).unwrap();
    std::fs::write(wasm_dir.join("Main.tz"), shared_lib).unwrap();
    std::fs::write(trap_dir.join("Main.tz"), trap_src).unwrap();
    let bin = env!("CARGO_BIN_EXE_tsuzuri");

    for opt in ["-O0", "-O3"] {
        let exe = dir.join(if cfg!(windows) {
            format!("b14{opt}.exe")
        } else {
            format!("b14{opt}")
        });
        let build = Command::new(bin)
            .args(["build", "--no-cache", "--allocator", "counting", opt, "-o"])
            .arg(&exe)
            .arg(&native_dir)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "native build {opt} failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&exe).output().unwrap();
        assert!(
            run.status.success(),
            "native run {opt} failed (code {:?}):\nstdout:\n{}\nstderr:\n{}",
            run.status.code(),
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );

        let wasm = dir.join(format!("b14{opt}.wasm"));
        let wasm_build = Command::new(bin)
            .args(["build", "--target", "wasm32", "--no-cache", opt, "-o"])
            .arg(&wasm)
            .arg(&wasm_dir)
            .output()
            .unwrap();
        assert!(
            wasm_build.status.success(),
            "wasm build {opt} failed:\n{}",
            String::from_utf8_lossy(&wasm_build.stderr)
        );
        let js = "const fs=require('node:fs');\
             const m=new WebAssembly.Module(fs.readFileSync(process.argv[1]));\
             const r=new WebAssembly.Instance(m).exports.tz_verify_tuple_assign(10n);\
             if(r!==1n)process.exit(3);";
        let wasm_run = Command::new("node")
            .args(["-e", js])
            .arg(&wasm)
            .output()
            .unwrap();
        assert!(
            wasm_run.status.success(),
            "wasm run {opt} failed (code {:?}):\nstdout:\n{}\nstderr:\n{}",
            wasm_run.status.code(),
            String::from_utf8_lossy(&wasm_run.stdout),
            String::from_utf8_lossy(&wasm_run.stderr)
        );
    }

    // Out-of-bounds index in LHS of tuple assignment must trap at runtime.
    let trap_exe = dir.join(if cfg!(windows) {
        "b14_trap.exe"
    } else {
        "b14_trap"
    });
    let trap_build = Command::new(bin)
        .args(["build", "--no-cache", "-O0", "-o"])
        .arg(&trap_exe)
        .arg(&trap_dir)
        .output()
        .unwrap();
    assert!(trap_build.status.success());
    let trap_run = Command::new(&trap_exe).output().unwrap();
    assert!(
        !trap_run.status.success(),
        "expected out-of-bounds LHS index in tuple assignment to trap"
    );

    if cfg!(any(target_os = "macos", target_os = "linux")) {
        let ir_path = dir.join("b14_asan.ll");
        let asan_exe = dir.join("b14_asan");
        let ir_build = Command::new(bin)
            .args([
                "build",
                "--no-cache",
                "--allocator",
                "counting",
                "--emit",
                "llvm",
                "-o",
            ])
            .arg(&ir_path)
            .arg(&native_dir)
            .output()
            .unwrap();
        assert!(
            ir_build.status.success(),
            "llvm emit failed:\n{}",
            String::from_utf8_lossy(&ir_build.stderr)
        );
        let clang = std::env::var("TSUZURI_CLANG").unwrap_or_else(|_| "clang".to_owned());
        let link = Command::new(&clang)
            .args(["-O1", "-fsanitize=address", "-Wno-override-module"])
            .arg(&ir_path)
            .args(["-lm", "-o"])
            .arg(&asan_exe)
            .output();
        if let Ok(link) = link
            && link.status.success()
        {
            let asan_run = Command::new(&asan_exe).output().unwrap();
            assert!(
                asan_run.status.success(),
                "ASan run failed:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&asan_run.stdout),
                String::from_utf8_lossy(&asan_run.stderr)
            );
        }
    }

    let _ = std::fs::remove_dir_all(&dir);

    // Regression: `(deref p, m[...])` on an `IndexMut` container is rejected with `E1014`, while
    // disjoint `Array.split_at_mut` halves succeed with `Array.at_mut` and `ref mut slice[i]`.
    let bad_index_mut = "\
def bad :: unit -> f64 = \\() ->
    let mut m: Tensor<f64> = Tensor.zeros [2, 2]
    let p = ref mut m
    (deref p, m[0, 1]) = (Tensor.zeros [2, 2], 99.0)
    m[0, 1]
";
    let err = tsuzuri::analyze_with_edition(bad_index_mut, tsuzuri::syntax::Edition::E2027)
        .expect_err("expected E1014 on (deref p, m[0, 1])");
    assert_eq!(err.code, "E1014", "{err:?}");

    let bad_at_mut_same = "\
let mut xs = [1, 2]
(deref (Array.at_mut 0 (ref mut xs)), deref (Array.at_mut 0 (ref mut xs))) = (10, 20)
xs[0]
";
    let err_same = tsuzuri::analyze_with_edition(bad_at_mut_same, tsuzuri::syntax::Edition::E2027)
        .expect_err("expected E1014 on duplicate Array.at_mut 0");
    assert_eq!(err_same.code, "E1014", "{err_same:?}");

    let split_ok = "\
let mut xs = [1, 2, 3, 4]
let (left, right) = Array.split_at_mut 2 (ref mut xs)
(deref (Array.at_mut 0 left), deref (Array.at_mut 0 right)) = (10, 30)
(deref (ref mut left[1]), deref (ref mut right[1])) = (20, 40)
xs[0] + xs[1] + xs[2] + xs[3]
";
    tsuzuri::analyze_with_edition(split_ok, tsuzuri::syntax::Edition::E2027)
        .expect("expected disjoint split_at_mut tuple assignment to succeed");
}

#[test]
fn gd44_tuple_assign_errors_point_to_target_line() {
    let line_col = |source: &str, start: usize| {
        let before = &source[..start];
        let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
        let col = before.rfind('\n').map_or(start, |i| start - i - 1) + 1;
        (line, col)
    };
    let joined = "\
def joined :: ref (string * string) -> string = \\pair ->
    let mut left = \"\"
    let mut right = \"\"
    (left, right) = deref pair
    $\"{left} {right}\"
def main :: unit -> i32 = \\() ->
    let pair = (\"ab\", \"cd\")
    do! IO.puts (joined (ref pair))
    0
";
    let err = tsuzuri::analyze_with_edition(joined, tsuzuri::syntax::Edition::E2028)
        .expect_err("expected E1012 on tuple assign from ref");
    assert_eq!(err.code, "E1012", "{err:?}");
    assert_eq!(line_col(joined, err.span.start), (4, 6), "{err:?}");

    // Multi-module case: error must point to Words.tz:4:6, not Main.tz:1:1.
    let words = "\
def joined :: ref (string * string) -> string = \\pair ->
    let mut left = \"\"
    let mut right = \"\"
    (left, right) = deref pair
    $\"{left} {right}\"
";
    let main = "def main :: unit -> i32 = \\() ->\n    let pair = (\"ab\", \"cd\")\n    do! IO.puts (Words.joined (ref pair))\n    0\n";
    let m_err = tsuzuri::analyze_modules_with_edition(
        &[("Words.tz", words), ("Main.tz", main)],
        tsuzuri::syntax::Edition::E2028,
    )
    .expect_err("expected E1012 in Words.tz");
    assert_eq!(m_err.code, "E1012", "{m_err:?}");
    assert_eq!(m_err.span.source, Some(0), "{m_err:?}");
    assert_eq!(line_col(words, m_err.span.start), (4, 6), "{m_err:?}");

    // Other tuple-assign error shapes also stay on the assignment line.
    for (src, code, expected_line) in [
        (
            "def f :: ref [(string * string)] -> i64 = \\xs ->\n    let mut a = \"\"\n    let mut b = \"\"\n    (a, b) = xs[0]\n    String.len a + String.len b\n",
            "E1012",
            4,
        ),
        (
            "record Holder { p: (string * string) }\ndef f :: ref Holder -> i64 = \\h ->\n    let mut a = \"\"\n    let mut b = \"\"\n    (a, b) = h.p\n    String.len a + String.len b\n",
            "E1012",
            5,
        ),
        (
            "def f :: ref ((string * string) * i64) -> i64 = \\h ->\n    let mut a = \"\"\n    let mut b = \"\"\n    let mut n = 0i64\n    ((a, b), n) = deref h\n    n\n",
            "E1012",
            5,
        ),
        (
            "def f :: unit -> i64 = \\() ->\n    let p = (\"ab\", \"cd\")\n    let r = ref p\n    let mut a = \"\"\n    let mut b = \"\"\n    (a, b) = p\n    String.len a + String.len b + String.len (match deref r with | (x, _) -> x)\n",
            "E1014",
            6,
        ),
    ] {
        let e = tsuzuri::analyze_with_edition(src, tsuzuri::syntax::Edition::E2028).expect_err(src);
        assert_eq!(e.code, code, "{src}\n{e:?}");
        assert_eq!(line_col(src, e.span.start).0, expected_line, "{src}\n{e:?}");
    }
}
