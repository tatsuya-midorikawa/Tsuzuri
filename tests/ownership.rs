use std::fs;
use std::path::Path;
use std::process::Command;
use tsuzuri::syntax::Edition;
use tsuzuri::{analyze, analyze_with_edition, llvm};

fn emit_in(source: &str, edition: Edition, wasm: bool) -> String {
    let module = analyze_with_edition(source, edition)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
}

fn rejects_in(source: &str, edition: Edition, code: &str) {
    let error = analyze_with_edition(source, edition).expect_err(source);
    assert_eq!(
        error.code, code,
        "{source}\n{}: {}",
        error.code, error.message
    );
}

#[test]
fn two_phase_borrows_accept_temporary_shared_reads_and_preserve_ir() {
    let source_2027 = r#"record Arena { nodes: Vec<i64>, head: i64 }
def loop_lo :: ref Arena -> i64 -> i64 = \a id -> a.nodes[id]
def loop_hi :: ref Arena -> i64 -> i64 = \a id -> a.nodes[id] + a.head
def mk_loop :: ref mut Arena -> i64 -> i64 -> unit = \a lo hi ->
    Vec.push_mut (lo * 100 + hi) (ref mut a.nodes)
    a.head = a.head + 1

def push_len :: ref mut Vec<i64> -> i64 -> unit = \v n ->
    Vec.push_mut n v

def run :: i64 -> i64 = \seed ->
    let mut a = Arena { nodes: Vec.of_array [3, 7], head: seed }
    mk_loop (ref mut a) (loop_lo (ref a) 0) (loop_hi (ref a) 1)
    mk_loop a a.head (loop_lo (ref a) 2)
    let mut r = ref mut a
    mk_loop r r.head (loop_lo (ref r) 0)
    let mut v = Vec.of_array [10, 20]
    push_len (ref mut v) (Vec.length (ref v))
    a.nodes[2] + a.nodes[3] + a.nodes[4] + v[2]
"#;
    for wasm in [false, true] {
        let ir = emit_in(source_2027, Edition::E2027, wasm);
        assert_eq!(ir, emit_in(source_2027, Edition::E2027, wasm));
        assert!(ir.contains("noalias"), "noalias metadata preserved:\n{ir}");
    }

    // Existing code that bound temporaries with `let` produces deterministic valid IR too, and
    // existing accepted functions without two-phase borrows emit byte-identical IR.
    let plain = "def bump :: ref mut i64 -> i64 -> unit\nfn bump r d = deref r = deref r + d\nexport def f :: i64 -> i64\nfn f n = { let mut x = n; bump (ref mut x) 4; x }\n";
    let m = analyze(plain).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&m, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&m, llvm::Entry::Library, wasm).unwrap()
        );
    }

    // End-to-end execution across native and wasm32 at -O0 and -O3, checking left-to-right
    // evaluation order and snapshot semantics on Copy aggregates/arrays.
    let runtime_src = r#"record State { s_rev_ts: i64, log: [i64] }

def step_end :: ref mut State -> i64 -> i64 -> unit = \e rev c ->
    deref e = State { s_rev_ts: rev + c, log: Array.append e.log [rev * 10 + c] }

def overwrite_and_sum :: ref mut [i64] -> own [i64] -> i64 = \dst src ->
    deref dst = [99]
    src[0] + src[1]

def swap_step :: ref mut i64 -> ref mut i64 -> i64 -> unit = \a b sum ->
    deref a = deref a + sum
    deref b = deref b + sum

def fill_header :: ref mut [i64..] -> i64 -> unit = \buf hdr ->
    Array.write 0 hdr buf

test "a47 two-phase borrows runtime semantics" =
    let mut e = State { s_rev_ts: 4, log: [1] }
    step_end (ref mut e) e.s_rev_ts 3
    step_end e e.s_rev_ts 2
    let mut ref_e = ref mut e
    step_end ref_e ref_e.s_rev_ts 5
    assert (e.s_rev_ts == 14 && e.log == [1, 43, 72, 95])

    let mut xs = [10i64, 25i64]
    let s = overwrite_and_sum (ref mut xs) xs
    assert (s == 35 && xs == [99])

    let mut x = 2
    let mut y = 5
    let read_i64 = \(r: ref i64) -> deref r
    swap_step (ref mut x) (ref mut y) (read_i64 (ref x) + read_i64 (ref y))
    assert (x == 9 && y == 12)

    let mut hdr_buf = [0i64, 10i64, 20i64]
    fill_header (ref mut hdr_buf) hdr_buf.length
    fill_header hdr_buf (hdr_buf[0] + hdr_buf[2])
    let slice_ref = ref mut hdr_buf[0..<3]
    fill_header (ref mut slice_ref) (slice_ref.length + 100)
    assert (hdr_buf == [103i64, 10i64, 20i64])
"#;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join(format!("a47-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("Main.tz"), runtime_src).unwrap();
    for target in ["native", "wasm32"] {
        for opt in ["-O0", "-O3"] {
            let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(["test", root.to_str().unwrap(), "--target", target, opt])
                .env("TSUZURI_CACHE_DIR", root.join("cache"))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "target={target} opt={opt}\nstdout={}\nstderr={}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn two_phase_borrows_reject_aliasing_mutation_partial_and_store_escapes() {
    for edition in [Edition::E2026, Edition::E2027] {
        for (source, code) in [
            // 1. Passing `ref mut x` and `ref x` (or view borrowing `x`) to the same call -> E1014.
            (
                "def alias_both :: ref mut i64 -> ref i64 -> unit\nfn alias_both m r = deref m = deref r + 1\nlet mut x = 1\nalias_both (ref mut x) (ref x)\nx",
                "E1014",
            ),
            (
                "def alias_slice :: ref mut [i64..] -> ref [i64] -> unit\nfn alias_slice buf view = Array.write 0 view[0] buf\nlet mut xs = [1, 2]\nalias_slice (ref mut xs) (ref xs)\nxs[0]",
                "E1014",
            ),
            (
                "def alias_vec :: ref mut Vec<i64> -> ref i64 -> unit\nfn alias_vec v r = Vec.push_mut (deref r) v\nlet mut v = Vec.of_array [10]\nalias_vec (ref mut v) (Vec.at 0 (ref v))\n0",
                "E1014",
            ),
            // Reborrowed `r: ref mut i64` aliased with `ref r` in the same call -> E1014.
            (
                "def alias_both :: ref mut i64 -> ref i64 -> unit\nfn alias_both m s = deref m = deref s\nlet mut x = 1\nlet r = ref mut x\nalias_both r (ref r)\nx",
                "E1014",
            ),
            // Bypassing an outer live `r: ref mut i64` to read `x` directly -> E1014.
            (
                "def step :: ref mut i64 -> i64 -> unit\nfn step m n = deref m = n\nlet mut x = 1\nlet r = ref mut x\nstep r x\nderef r",
                "E1014",
            ),
            // 2. Second mutable borrow, assignment, or non-Copy move during reservation -> E1014.
            (
                "def mutate_and_get :: ref mut i64 -> i64\nfn mutate_and_get r = { deref r = deref r + 1; deref r }\ndef two_mut :: ref mut i64 -> i64 -> unit\nfn two_mut r n = deref r = n\nlet mut x = 1\ntwo_mut (ref mut x) (mutate_and_get (ref mut x))\nx",
                "E1014",
            ),
            (
                "def two_mut :: ref mut i64 -> i64 -> unit\nfn two_mut r n = deref r = n\nlet mut x = 1\ntwo_mut (ref mut x) ({ x = 2; 0 })\nx",
                "E1014",
            ),
            (
                "def take_mut_and_own :: ref mut string -> own string -> unit\nfn take_mut_and_own m s = deref m = s\nlet mut s = \"hi\"\ntake_mut_and_own (ref mut s) s\n0",
                "E1014",
            ),
            // 3. Pre-existing outer shared reference still live after the call -> E1014.
            (
                "def modify :: ref mut i64 -> i64 -> unit\nfn modify m n = deref m = n\nlet mut x = 1\nlet r = ref x\nmodify (ref mut x) (deref r)\nderef r",
                "E1014",
            ),
            // 4. Partial application is rejected (`E1005` capture rule), not two-phase.
            (
                "def partial_mut :: ref mut i64 -> i64 -> unit\nfn partial_mut m n = deref m = n\ndef read_ref :: ref i64 -> i64\nfn read_ref r = deref r\nlet mut x = 1\nlet f = partial_mut (ref mut x)\nlet n = read_ref (ref x)\nf n\nx",
                "E1005",
            ),
            // Indirect call through a first-class function value applies stage-by-stage -> E1014.
            (
                "let f = \\(m: ref mut i64) (n: i64) -> { deref m = n; 0 }\nlet mut x = 1\nf (ref mut x) x",
                "E1014",
            ),
            // Record construction containing `ref mut` activates immediately -> E1014.
            (
                "record MutBox { r } { p: ref mut { r } i64 }\ndef take_box :: MutBox -> i64 -> unit\nfn take_box _b _n = ()\nlet mut x = 1\ntake_box (MutBox { p: ref mut x }) x\nx",
                "E1014",
            ),
            // 5. A31 store escape during reservation into an outer local `Vec` -> E1014.
            (
                "def step :: ref mut i64 -> i64 -> unit\nfn step m n = deref m = n\nlet mut x = 1\nlet mut out: Vec<ref i64> = Vec.of_array []\nstep (ref mut x) ({ Vec.push_mut (ref x) (ref mut out); 0 })\nout.length",
                "E1014",
            ),
            // A31 store escape through a function parameter that stores the lent borrow before
            // Activation overwrites the referent -> E1013.
            (
                "record Pair { x: string }\ndef reset :: ref mut Pair -> i64 -> unit\nfn reset p _n = deref p = Pair { x: \"new\" }\ndef bad :: ref mut Pair -> own (ref string -> unit) -> unit\nfn bad p f = reset p ({ f (ref (deref p).x); 0 })\nlet init = \"seed\"\nlet mut p = Pair { x: \"old\" }\nlet kept = Mutex.create [ref init]\nlet kept_ref = ref kept\nbad (ref mut p) (\\s -> Mutex.with_lock kept_ref (\\slot -> Array.write 0 s slot))\n0",
                "E1013",
            ),
        ] {
            rejects_in(source, edition, code);
        }
    }
}
