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
    push_len (ref mut v) (Vec.len (ref v))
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

#[test]
fn scoped_callbacks_capture_exclusive_borrows_zero_alloc_native_and_wasm() {
    let runtime_src = r#"record Counter { total: i64, steps: i64 }

def bump_counter :: ref mut Counter -> i64 -> unit = \c delta ->
    c.total = c.total + delta
    c.steps = c.steps + 1

def run_twice :: own (unit -> unit) -> unit = \f ->
    f ()
    f ()

def run_twice_read :: (unit -> unit) -> unit = \f ->
    f ()
    f ()

def apply_ref_cb :: ref (i64 -> unit) -> i64 -> unit = \f x ->
    (deref f) x

def rec repeat_serial :: own (unit -> unit) -> i64 -> unit = \f n ->
    if n > 0 then
        f ()
        repeat_serial f (n - 1)
    else
        ()

record DropToken { log: Arc<Mutex<i64>>, id: i64 }

instance Drop<DropToken> {
    fn drop tok =
        let id = tok.id
        Mutex.with_lock (Arc.get (ref tok.log)) (\n -> { deref n = deref n + id })
}

test "a52 phase 1 builtins and zero heap allocation" =
    let m = Mutex.create [10i64, 20i64, 30i64]
    let rw = RwMutex.create 7i64
    let mut out_slice_backing = new [ubyte](4, \_ -> 0i8u)
    let mut counter = Counter { total: 0, steps: 0 }
    let mut direct_sum = 0i64

    let before = Alloc.snapshot ()
    let out_slice = ref mut out_slice_backing[0..<4]
    let counter_ref = ref mut counter
    Mutex.with_lock (ref m) (\xs ->
        Array.write 0 (xs[0] as ubyte) out_slice
        Array.write 1 (xs[1] as ubyte) out_slice
        bump_counter counter_ref xs[2]
        direct_sum = direct_sum + xs[0] + xs[1]
    )
    RwMutex.with_read (ref rw) (\v ->
        Array.write 2 ((deref v) as ubyte) out_slice
        bump_counter counter_ref (deref v)
    )
    RwMutex.with_write (ref rw) (\v ->
        deref v = deref v + 5
        Array.write 3 ((deref v) as ubyte) out_slice
        direct_sum = direct_sum + deref v
    )
    Routine.with_locked_thread (\() ->
        bump_counter counter_ref 100
        direct_sum = direct_sum + 1
    )
    let delta = Alloc.since before
    assert (delta.allocs == 0)
    assert (counter.total == 137 && counter.steps == 3)
    assert (direct_sum == 43)
    assert (out_slice_backing == [10i8u, 20i8u, 7i8u, 12i8u])

    let mut out_buf = [0i8u, 0i8u]
    let byte_lock = Mutex.create 77i8u
    Mutex.with_lock (ref byte_lock) (\b ->
        Array.write 0 (deref b) (ref mut out_buf)
        Array.write 1 (deref b + 1i8u) out_buf
    )
    assert (out_buf == [77i8u, 78i8u])

    let mut updates = 0i64
    let updated = Array.update 1 (\x -> { updates = updates + 1; x * 10 }) [3i64, 4i64, 5i64]
    assert (updates == 1 && updated == [3i64, 40i64, 5i64])

    let ov = OnceValue.create ()
    let mut inits = 0i64
    let v1 = OnceValue.get ov (\() -> { inits = inits + 1; 42i64 })
    let v2 = OnceValue.get ov (\() -> { inits = inits + 1; 99i64 })
    assert (v1 == 42 && v2 == 42 && inits == 1)

    let anchor = Anchor.create 15i64
    let anchor_key = Anchor.token (ref anchor)
    let mut anchor_acc = 0i64
    let _ = Anchor.read (\v -> { anchor_acc = anchor_acc + deref v }) anchor_key
    let _ = Anchor.update (\v -> { anchor_acc = anchor_acc + v; v + 5 }) anchor_key
    let _ = Anchor.read (\v -> { anchor_acc = anchor_acc + deref v }) anchor_key
    assert (anchor_acc == 50)

test "a52 phase 2 serial higher-order callbacks and nested captures" =
    let mut out: Vec<i64> = Vec.with_cap 8
    let mut acc = 0i64
    let xs = [2i64, 4i64, 6i64]

    let before = Alloc.snapshot ()
    let out_ref = ref mut out
    Array.iter (\x ->
        acc = acc + x
        Vec.push_mut (x * 10) out_ref
    ) (ref xs)
    run_twice (\() -> { acc = acc + 1 })
    let delta = Alloc.since before
    assert (delta.allocs == 0)
    run_twice_read (\() -> { acc = acc + 2 })
    xs |> Array.iter (\x -> { acc = acc + x })
    (\() -> { acc = acc + 10 }) |> run_twice
    apply_ref_cb (\n -> { acc = acc + n }) 5
    assert (acc == 55)
    assert (Vec.to_array out == [20i64, 40i64, 60i64])

    let mut mapped_steps = 0i64
    let doubled = Array.map (\x -> { mapped_steps = mapped_steps + 1; x * 2 }) (ref xs)
    assert (mapped_steps == 3 && doubled == [4i64, 8i64, 12i64])

    let mut maybe_hits = 0i64
    let none_m: Maybe<i64> = Maybe.None
    let m1 = Maybe.map (\x -> { maybe_hits = maybe_hits + 1; x + 1 }) (Maybe.Some 9i64)
    let m2 = Maybe.map (\x -> { maybe_hits = maybe_hits + 1; x + 1 }) none_m
    assert (m1 == Maybe.Some 10 && m2 == Maybe.None && maybe_hits == 1)

    let mut res_hits = 0i64
    let r1: Result<i64, string> = Result.map (\x -> { res_hits = res_hits + 1; x * 3 }) (Result.Ok 5i64)
    assert (r1 == Result.Ok 15 && res_hits == 1)

    let once = Once.create ()
    let mut once_count = 0i64
    Once.call once (\() -> { once_count = once_count + 1 })
    Once.call once (\() -> { once_count = once_count + 1 })
    assert (once_count == 1)

    let m = Mutex.create [1i64, 2i64, 3i64]
    let mut nested_total = 0i64
    let mut nested_vec: Vec<i64> = Vec.of_array []
    Mutex.with_lock (ref m) (\arr ->
        Array.iter (\v ->
            nested_total = nested_total + v
            Vec.push_mut (v + nested_total) (ref mut nested_vec)
        ) arr
    )
    assert (nested_total == 6 && Vec.to_array nested_vec == [2i64, 5i64, 9i64])

    let mut slots = [10i64, 20i64, 30i64]
    let mut step_idx = 0i64
    repeat_serial (\() ->
        slots[step_idx] = slots[step_idx] + 100
        step_idx += 1
    ) 3
    assert (slots == [110i64, 120i64, 130i64] && step_idx == 3)

    let drop_log = Arc.new (Mutex.create 0i64)
    if true then
        let log_ref = ref drop_log
        let mut holder = DropToken { log: Arc.share log_ref, id: 1 }
        let mut next_id = 10i64
        run_twice (\() ->
            holder = DropToken { log: Arc.share log_ref, id: next_id }
            next_id = next_id * 10
        )
    let dropped_sum = Mutex.with_lock (Arc.get (ref drop_log)) (\n -> deref n)
    assert (dropped_sum == 111)

    let mut outer_acc = 10i64
    let mut outer_tag = "ok"
    let m_arr = Mutex.create [1i64, 2i64, 3i64]
    let nested_read = Mutex.with_lock (ref m_arr) (\xs ->
        outer_acc = outer_acc + 5
        outer_tag = "done"
        let rec sum_down = \i ->
            if i <= 0 then 0i64
            else outer_acc + outer_tag.length + sum_down (i - 1)
        let mapped = Array.map (\x -> x + outer_acc) xs
        mapped[0] + mapped[2] + sum_down 2
    )
    assert (outer_acc == 15 && outer_tag == "done" && nested_read == 72)

    let mut rc_box = Rc.new 40i64
    let mut arc_box = Arc.new 40i64
    let rc_sum = Routine.with_locked_thread (\() ->
        rc_box = Rc.new 50i64
        arc_box = Arc.new 50i64
        let rec read_arc = \k ->
            if k <= 0 then 0i64
            else deref (Arc.get (ref arc_box)) + read_arc (k - 1)
        let view = Rc.get (ref rc_box)
        let mapped = Array.map (\d -> d + deref view) [1i64, 2i64]
        mapped[0] + mapped[1] + read_arc 2
    )
    assert (deref (Rc.get (ref rc_box)) == 50 && deref (Arc.get (ref arc_box)) == 50 && rc_sum == 203)

def (|Ran|_|) :: own (unit -> unit) -> i64 -> bool = \f _ -> { f (); true }
def run_in_pattern :: own (unit -> unit) -> i64 = \f ->
    match 0 with
    | Ran f -> 1
    | _ -> 0

def nop_cb :: unit -> unit = \() -> ()
def (|KeepCb|_|) :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \f _ -> Maybe.Some f
def call_cb :: own (unit -> unit) -> unit = \f ->
    match 0 with
    | KeepCb nop_cb g -> { f (); g () }
    | _ -> ()

test "ga74 control a recognizer calls callback without returning it" =
    let mut x = 1
    let r = run_in_pattern (\() -> { x = x + 1 })
    assert (r == 1 && x == 2)

test "ga74 control b callback called in arm body not passed to recognizer" =
    let mut x = 1
    call_cb (\() -> { x = x + 1 })
    assert (x == 2)

test "ga95 sums" =
    let mut total = 0
    let sums = new [i64] (4, \i -> { total = total + i; total })
    assert (sums[1] == 1 && sums[2] == 3 && sums[3] == 6 && total == 6)

test "ga95 adders" =
    let mut total = 0
    let adders = new [i64 -> i64] (3, \i ->
        total = total + i
        let base = total
        \x -> x + base)
    assert (adders[1] 10 == 11 && adders[2] 10 == 13)

def ga95_twice :: (i64 -> i64 -> i64) -> i64 = \f -> f 1 2 + f 3 4

test "ga95 twice" =
    let mut total = 0
    let r = ga95_twice (\i -> { total = total + i; \x -> x + 1 })
    assert (r == 8 && total == 4)

def gb15_each :: own (i64 -> unit) -> ref [i64] -> unit = \action values -> Array.iter action values
def gb15_each_pipe :: own (i64 -> unit) -> ref [i64] -> unit = \action values -> values |> Array.iter action
def gb15_each_generic :: Copy<'a> => own ('a -> unit) -> ref ['a] -> unit = \action values -> Array.iter action values
def gb15_map_arr :: own (i64 -> i64) -> ref [i64] -> [i64] = \f values -> Array.map f values
def gb15_mapi_arr :: own (i64 -> i64 -> i64) -> ref [i64] -> [i64] = \f values -> Array.mapi f values
def gb15_iteri_arr :: own (i64 -> i64 -> unit) -> ref [i64] -> unit = \f values -> Array.iteri f values
def gb15_fold_arr :: own (i64 -> i64 -> i64) -> i64 -> ref [i64] -> i64 = \f acc values -> Array.fold f acc values
def gb15_foldb_arr :: own (i64 -> i64 -> i64) -> i64 -> ref [i64] -> i64 = \f acc values -> Array.fold_back f acc values
def gb15_iter_list :: own (i64 -> unit) -> ref [|i64|] -> unit = \f values -> List.iter f values
def gb15_iteri_list :: own (i64 -> i64 -> unit) -> ref [|i64|] -> unit = \f values -> List.iteri f values
def gb15_map_list :: own (i64 -> i64) -> ref [|i64|] -> [|i64|] = \f values -> List.map f values
def gb15_mapi_list :: own (i64 -> i64 -> i64) -> ref [|i64|] -> [|i64|] = \f values -> List.mapi f values
def gb15_fold_list :: own (i64 -> i64 -> i64) -> i64 -> ref [|i64|] -> i64 = \f acc values -> List.fold f acc values
def gb15_foldb_list :: own (i64 -> i64 -> i64) -> i64 -> ref [|i64|] -> i64 = \f acc values -> List.fold_back f acc values

test "gb15 callback forwarding and list map/fold" =
    let mut sum = 0
    let values = [10, 20, 30]
    gb15_each (\x -> sum += x) (ref values)
    gb15_each_pipe (\x -> sum += x) (ref values)
    gb15_each_generic (\x -> sum += x) (ref values)
    let _ = gb15_map_arr (\x -> { sum += x; x }) (ref values)
    let _ = gb15_mapi_arr (\i x -> { sum += i + x; x }) (ref values)
    gb15_iteri_arr (\i x -> sum += i + x) (ref values)
    let _ = gb15_fold_arr (\acc x -> { sum += x; acc + x }) 0 (ref values)
    let _ = gb15_foldb_arr (\x acc -> { sum += x; acc + x }) 0 (ref values)
    assert (sum == 486)

    let mut seen = 0
    let items = [|10, 20, 30|]
    let folded = List.fold (\acc x -> { seen += 1; acc + x }) 0 (ref items)
    assert (folded == 60 && seen == 3)
    let mut mapped_seen = 0
    let mapped = List.map (\x -> { mapped_seen += 1; x + 1 }) (ref items)
    let mapped_r = List.mapr (\x -> { mapped_seen += 1; deref x + 1 }) (ref items)
    let mapped_o = List.map_owned (\x -> { mapped_seen += 1; x + 1 }) [|1, 2, 3|]
    let mapped_p = items |> List.map (\x -> { mapped_seen += 1; x + 1 })
    let folded_r = List.foldr (\acc x -> { mapped_seen += 1; acc + deref x }) 0 (ref items)
    assert (mapped_seen == 15 && folded_r == 60)
    assert (List.len (ref mapped) == 3 && List.len (ref mapped_r) == 3 && List.len (ref mapped_o) == 3 && List.len (ref mapped_p) == 3)

    let mut lsum = 0
    gb15_iter_list (\x -> lsum += x) (ref items)
    gb15_iteri_list (\i x -> lsum += i + x) (ref items)
    let _ = gb15_map_list (\x -> { lsum += x; x }) (ref items)
    let _ = gb15_mapi_list (\i x -> { lsum += i + x; x }) (ref items)
    let _ = gb15_fold_list (\acc x -> { lsum += x; acc + x }) 0 (ref items)
    let _ = gb15_foldb_list (\x acc -> { lsum += x; acc + x }) 0 (ref items)
    assert (lsum == 366)
"#;
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            for attempt in 0..5 {
                if fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                    return;
                }
                if cfg!(windows) && attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                } else {
                    break;
                }
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join("a52");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let _scratch = Scratch(root.clone());
    fs::write(
        root.join("tsuzuri.toml"),
        "[package]\nname = \"a52\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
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
}

#[test]
fn scoped_callbacks_reject_escape_aliasing_reentrancy_and_concurrency() {
    for edition in [Edition::E2026, Edition::E2027] {
        for (source, expected_codes) in [
            // 1. A31 lock-borrow escape through captured `ref mut` or outer `let mut` -> E1013.
            (
                "let seed = \"seed\"\nlet m = Mutex.create \"secret\"\nlet mut outer_arr = new [ref seed]\nlet slot_slice = ref mut outer_arr[0..1]\nMutex.with_lock (ref m) (\\inner -> { Array.write 0 (ref inner) slot_slice })\nString.len outer_arr[0]",
                &["E1013"][..],
            ),
            (
                "let seed = \"seed\"\nlet m = Mutex.create \"secret\"\nlet mut outer_slot = ref seed\nMutex.with_lock (ref m) (\\inner -> { outer_slot = ref inner })\nString.len outer_slot",
                &["E1013"][..],
            ),
            (
                "let seed = \"seed\"\nlet rw = RwMutex.create \"secret\"\nlet mut outer_slot = ref seed\nRwMutex.with_read (ref rw) (\\inner -> { outer_slot = inner })\nString.len outer_slot",
                &["E1013"][..],
            ),
            // 2. A31 local-borrow escape into outer `let mut` inside callback -> E1013.
            (
                "let seed = \"seed\"\nlet mut outer_slot = ref seed\nArray.iter (\\_x -> { let local = \"tmp\"; outer_slot = ref local }) (ref [1])\nString.len outer_slot",
                &["E1013"][..],
            ),
            // 2b. Returning or storing a borrow of an exclusive capture across multiple serial
            // invocations (where invocation #2 replaces/frees the buffer from invocation #1) -> E1013.
            (
                "def twice_borrow :: own (unit -> ref utf8string) -> string\nfn twice_borrow f =\n    let first = f ()\n    let second = f ()\n    let _ = second\n    String.from_utf8 first\nlet mut text = u8\"init\"\ntwice_borrow (\\() -> { text = u8\"reallocated-\" + u8\"buffer\"; ref text })",
                &["E1013"][..],
            ),
            (
                "def twice_fn :: own (unit -> Maybe<unit -> i64>) -> i64\nfn twice_fn f =\n    match (f (), f ()) with\n    | (Maybe.Some first, Maybe.Some second) -> first () + second ()\n    | _ -> 0\nlet mut text = u8\"init\"\ntwice_fn (\\() -> { text = u8\"reallocated-\" + u8\"buffer\"; let view = ref text; Maybe.Some (\\() -> Utf8String.len view) })",
                &["E1013"][..],
            ),
            (
                "def run2 :: own (unit -> unit) -> unit\nfn run2 f = { f (); f () }\nlet seed = u8\"seed\"\nlet mut text = u8\"init\"\nlet mut out = new [ref seed]\nlet out_slice = ref mut out[0..<1]\nrun2 (\\() -> { text = u8\"reallocated-\" + u8\"buffer\"; Array.write 0 (ref text) out_slice })\nUtf8String.len out[0]",
                &["E1013"][..],
            ),
            // 2c. Nested lambda inside `Routine.with_locked_thread` escaping a borrow of a mutated
            // outer `Rc` (or attempting to move/capture promoted non-Copy `Arc`/`Rc`) -> rejected.
            (
                "let mut rc = Rc.new 42\nlet escaped = Routine.with_locked_thread (\\() -> { rc = Rc.new 99; let r = Rc.get (ref rc); \\() -> deref r })\nescaped ()",
                &["E1013"][..],
            ),
            (
                "let mut rc = Rc.new 42\nlet escaped = Routine.with_locked_thread (\\() -> { rc = Rc.new 99; \\() -> deref (Rc.get (ref rc)) })\nescaped ()",
                &["E1005", "E1012", "E1013"][..],
            ),
            (
                "let mut arc = Arc.new 42\nlet escaped = Routine.with_locked_thread (\\() -> { arc = Arc.new 99; \\() -> deref (Arc.get (ref arc)) })\nescaped ()",
                &["E1012", "E1013"][..],
            ),
            // 3. Same-call argument aliasing with captured `ref mut` -> E1014.
            (
                "let mut arr = new [10, 20]\nlet updated = Array.update 0 (\\x -> { Array.write 0 99 (ref mut arr[0..<2]); x }) arr\nupdated[0]",
                &["E1014"][..],
            ),
            (
                "def cb_and_read :: own (unit -> unit) -> ref i64 -> i64\nfn cb_and_read f r = { f (); deref r }\nlet mut x = 1\ncb_and_read (\\() -> { x = x + 1 }) (ref x)",
                &["E1014"][..],
            ),
            // 4. Two callbacks in the same call capturing the same mutable state -> E1014.
            (
                "def run_pair :: own (unit -> unit) -> own (unit -> unit) -> unit\nfn run_pair f g = { f (); g () }\nlet mut x = 1\nrun_pair (\\() -> { x = x + 1 }) (\\() -> { x = x + 2 })\nx",
                &["E1014"][..],
            ),
            // 5. Binding a `ref mut`-capturing lambda to a variable -> E1005.
            (
                "let mut x = 1\nlet r = ref mut x\nlet f = \\() -> { deref r = 2 }\nf ()\nx",
                &["E1005"][..],
            ),
            // 6. Escaping HOF that returns or stores its callback -> E1005.
            (
                "def keep_cb :: own (unit -> unit) -> (unit -> unit)\nfn keep_cb f = f\nlet mut x = 1\nlet g = keep_cb (\\() -> { x = x + 1 })\ng ()\nx",
                &["E1005"][..],
            ),
            // 7. Lazy sequence HOF (`Seq.map`) stores callback in lazy step -> E1005.
            (
                "let mut sum = 0\nlet s = Seq.map (\\x -> { sum = sum + x; x }) (Seq.once 1)\nArray.len (Seq.to_array s) + sum",
                &["E1005"][..],
            ),
            // 8. Re-entrant HOF `f (f 0)` and indirect `f (apply_one (\() -> f 0))` -> E1005.
            (
                "def reenter :: own (i64 -> i64) -> i64\nfn reenter f = f (f 0)\nlet mut x = 1\nreenter (\\n -> { x = x + n; x })",
                &["E1005"][..],
            ),
            (
                "def apply_one :: own (unit -> i64) -> i64\nfn apply_one g = g ()\ndef sneaky :: own (i64 -> i64) -> i64\nfn sneaky f = f (apply_one (\\() -> f 0))\nlet mut x = 1\nsneaky (\\n -> { x = x + n; x })",
                &["E1005"][..],
            ),
            // 9. HOF duplicating callback into two arguments `both f f` -> E1005.
            (
                "def both :: own (unit -> unit) -> own (unit -> unit) -> unit\nfn both f g = { f (); g () }\ndef dup :: own (unit -> unit) -> unit\nfn dup f = both f f\nlet mut x = 1\ndup (\\() -> { x = x + 1 })\nx",
                &["E1005"][..],
            ),
            // 10. Partial application of serial HOF -> E1005 / E1014.
            (
                "let mut sum = 0\nlet r = ref mut sum\nlet step = Array.iter (\\x -> { deref r = deref r + x })\nstep (ref [1, 2])\nsum",
                &["E1005"][..],
            ),
            (
                "let mut sum = 0\nlet step = Array.iter (\\x -> { sum = sum + x })\nstep (ref [1, 2])\nsum",
                &["E1005", "E1014"][..],
            ),
            // 11. `Domain.run` must NOT allow exclusive-borrow capture -> E1005 / E1014 / E1038.
            (
                "let mut x = 1\nlet r = ref mut x\nlet _ = Domain.run (\\() -> { deref r = 2; 0 })\nx",
                &["E1005", "E1038"][..],
            ),
            (
                "let mut x = 1\nlet _ = Domain.run (\\() -> { x = 2; 0 })\nx",
                &["E1005", "E1014", "E1038", "E1011"][..],
            ),
            // 12. `Owned.function`, `Parallel.map`, and `tzroutine` reject `ref mut` capture.
            (
                "let mut x = 1\nlet r = ref mut x\nlet _f = Owned.function (\\() -> { deref r = 2 })\nx",
                &["E1005", "E1013"][..],
            ),
            (
                "let mut sum = 0\nlet ys = Parallel.map (\\x -> { sum = sum + x; x }) [1, 2, 3]\nys[0] + sum",
                &["E1005", "E1013", "E1014"][..],
            ),
            (
                "let mut x = 1\nlet r = ref mut x\nlet _t = tzroutine { deref r = 2 }\n0",
                &["E1013"][..],
            ),
            // 13. `pure` callback parameter cannot capture `ref mut` or mutate outer `let mut`.
            (
                "def apply_pure :: own (pure (i64 -> i64)) -> i64 -> i64\nfn apply_pure f x = f x\nlet mut acc = 0\napply_pure (\\n -> { acc = acc + n; n }) 5",
                &["E1011", "E1005", "E1014", "E1029"][..],
            ),
            (
                "def apply_pure :: own (pure (i64 -> i64)) -> i64 -> i64\nfn apply_pure f x = f x\nlet mut acc = 0\nlet r = ref mut acc\napply_pure (\\n -> { deref r = deref r + n; n }) 5",
                &["E1005", "E1029"][..],
            ),
            // 14. GA74: active pattern recognizer steps must be inspected for callback escape/alias/reentrancy.
            (
                "def nop :: unit -> unit = \\() -> ()\ndef (|Keep|_|) :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \\f _ -> Maybe.Some f\ndef keep_cb :: own (unit -> unit) -> (unit -> unit) = \\f ->\n    match 0 with\n    | Keep f g -> g\n    | _ -> nop\nlet mut x = 1\nlet g = keep_cb (\\() -> { x = x + 1 })\ng ()\nx",
                &["E1005"][..],
            ),
            (
                "def both :: own (unit -> unit) -> own (unit -> unit) -> unit = \\f g -> { f (); g () }\ndef (|Keep|_|) :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \\f _ -> Maybe.Some f\ndef dup :: own (unit -> unit) -> unit = \\f ->\n    match 0 with\n    | Keep f g -> both f g\n    | _ -> ()\nlet mut x = 1\ndup (\\() -> { x = x + 1 })\nx",
                &["E1005"][..],
            ),
            (
                "def nop :: unit -> unit = \\() -> ()\ndef (|Keep|_|) :: own ((unit -> unit) -> unit) -> i64 -> Maybe<(unit -> unit) -> unit> = \\f _ -> Maybe.Some f\ndef reenter :: own ((unit -> unit) -> unit) -> unit = \\f ->\n    match 0 with\n    | Keep f g -> f (\\() -> g nop)\n    | _ -> ()\nlet mut v: Vec<i64> = Vec.of_array [1]\nlet mut depth = 0\nreenter (\\k ->\n    depth = depth + 1\n    if depth > 1 then\n        let mut i = 0\n        while i <= 4000 do\n            Vec.push_mut (1000 + i) (ref mut v)\n            i = i + 1\n    let r = Vec.at 0 (ref v)\n    k ()\n    let _ = deref r\n    ()\n)\nVec.len (ref v)",
                &["E1005"][..],
            ),
            (
                "def nop :: unit -> unit = \\() -> ()\ndef (|Keep|_|) :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \\f _ -> Maybe.Some f\ndef keep_cb :: own (unit -> unit) -> (unit -> unit) = \\f ->\n    if let Keep f g = 0 then g else nop\nlet mut x = 1\nlet g = keep_cb (\\() -> { x = x + 1 })\ng ()\nx",
                &["E1005"][..],
            ),
            (
                "def nop :: unit -> unit = \\() -> ()\ndef (|Keep|_|) :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \\f _ -> Maybe.Some f\ndef keep_cb :: own (unit -> unit) -> (unit -> unit) = \\f ->\n    let Keep f g = 0 else return nop\n    g\nlet mut x = 1\nlet g = keep_cb (\\() -> { x = x + 1 })\ng ()\nx",
                &["E1005"][..],
            ),
            (
                "def nop :: unit -> unit = \\() -> ()\ndef (|Keep|_|) :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \\f _ -> Maybe.Some f\ndef keep_cb :: own (unit -> unit) -> (unit -> unit) = \\f ->\n    match 0 with\n    | Keep f g -> g\n    | _ -> nop\nlet mut x = 1\nlet r = ref mut x\nlet g = keep_cb (\\() -> { deref r = deref r + 1 })\ng ()\nx",
                &["E1005"][..],
            ),
            (
                "def nop :: unit -> unit = \\() -> ()\ndef (|Keep|_|) :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \\f _ -> Maybe.Some f\ndef keep_cb :: own (unit -> unit) -> (unit -> unit) = \\f ->\n    match 0 with\n    | Keep f _ -> nop\n    | _ -> nop\nlet mut x = 1\nlet g = keep_cb (\\() -> { x = x + 1 })\ng ()\nx",
                &["E1005"][..],
            ),
            (
                "def nop :: unit -> unit = \\() -> ()\ndef keep :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \\f _ -> Maybe.Some f\ndef keep_cb :: own (unit -> unit) -> (unit -> unit) = \\f ->\n    match keep f 0 with\n    | Maybe.Some g -> g\n    | _ -> nop\nlet mut x = 1\nlet g = keep_cb (\\() -> { x = x + 1 })\ng ()\nx",
                &["E1005"][..],
            ),
            (
                "def nop :: unit -> unit = \\() -> ()\ndef keep :: own (unit -> unit) -> i64 -> Maybe<unit -> unit> = \\f _ -> Maybe.Some f\ndef is_some :: Maybe<unit -> unit> -> bool = \\m -> match m with | Maybe.Some _ -> true | Maybe.None -> false\ndef keep_cb :: own (unit -> unit) -> (unit -> unit) = \\f ->\n    match 0 with\n    | _ when is_some (keep f 0) -> nop\n    | _ -> nop\nlet mut x = 1\nlet g = keep_cb (\\() -> { x = x + 1 })\ng ()\nx",
                &["E1005"][..],
            ),
        ] {
            let error = analyze_with_edition(source, edition).expect_err(source);
            assert!(
                expected_codes.contains(&error.code),
                "edition={edition:?}\n{source}\ngot {}: {} (expected one of {expected_codes:?})",
                error.code,
                error.message
            );
        }
        // Item 7: `Array.update` alias conflict via `ref mut arr` (whole-slice view) must report
        // `E1014` (`borrow_conflict`), NOT `MutateImmutableValue`.
        let alias_src = "let mut arr = new [10, 20]\nlet updated = Array.update 0 (\\x -> { Array.write 0 99 (ref mut arr); x }) arr\nupdated[0]";
        let alias_err = analyze_with_edition(alias_src, edition).expect_err(alias_src);
        assert_eq!(alias_err.code, "E1014", "{alias_err:?}");
        assert_eq!(alias_err.kind, Some("borrow_conflict"), "{alias_err:?}");
        // 15. GA95: callbacks with more parameters than the slot supplies leave a partial
        // application that retains exclusive borrows, so they must fail with E1005.
        for partial_src in [
            "def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\nlet mut stock = numbers 10\nlet handlers = new [(unit -> i64) -> i64] (2, \\id next ->\n    if id == 0 then { let first = ref stock[0]; let _ = next (); let other = numbers 900; deref first + 0 * other[0] }\n    else { stock = []; 0 })\nhandlers[0] (\\() -> handlers[1] (\\() -> 0))",
            "def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\nlet mut stock = numbers 10\nlet handlers = new [|(unit -> i64) -> i64|] (2, \\id next ->\n    if id == 0 then { let first = ref stock[0]; let _ = next (); let other = numbers 900; deref first + 0 * other[0] }\n    else { stock = []; 0 })\n0",
            "def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\nlet mut stock = numbers 10\nlet handlers = Array.init 2 (\\id next ->\n    if id == 0 then { let first = ref stock[0]; let _ = next (); let other = numbers 900; deref first + 0 * other[0] }\n    else { stock = []; 0 })\nhandlers[0] (\\() -> handlers[1] (\\() -> 0))",
            "def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\nlet mut stock = numbers 10\nlet handlers: [(unit -> i64) -> i64; 2] = FixedArray.init (\\id next ->\n    if id == 0 then { let first = ref stock[0]; let _ = next (); let other = numbers 900; deref first + 0 * other[0] }\n    else { stock = []; 0 })\nhandlers[0] (\\() -> handlers[1] (\\() -> 0))",
            "def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\nlet mut stock = numbers 10\nlet handlers = (\\(id: i64) (next: unit -> i64) ->\n    if id == 0 then { let first = ref stock[0]; let _ = next (); let other = numbers 900; deref first + 0 * other[0] }\n    else { stock = []; 0 }) |> Array.init 2\nhandlers[0] (\\() -> handlers[1] (\\() -> 0))",
            "def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef run_all :: (i64 -> (unit -> i64) -> i64) -> i64 = \\f ->\n    let handlers = new [(unit -> i64) -> i64] (2, f)\n    handlers[0] (\\() -> handlers[1] (\\() -> 0))\nlet mut stock = numbers 10\nrun_all (\\id next ->\n    if id == 0 then { let first = ref stock[0]; let _ = next (); let other = numbers 900; deref first + 0 * other[0] }\n    else { stock = []; 0 })",
            "def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef locked :: i64 -> i64 = \\n ->\n    let mut stock = numbers 10\n    let step = Routine.with_locked_thread (\\() outer (next: unit -> i64) ->\n        if outer then { let first = ref stock[0]; let _ = next (); let other = numbers 900; deref first + 0 * other[0] }\n        else { if n > 0 then stock = []; 0 })\n    step true (\\() -> step false (\\() -> 0))\nlocked 1",
            "def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef upd :: i64 -> i64 = \\n ->\n    let mut stock = numbers 10\n    let start = [\\(_outer: bool) (next: unit -> i64) -> next ()]\n    let steps = Array.update 0 (\\_old outer next ->\n        if outer then { let first = ref stock[0]; let _ = next (); let other = numbers 900; deref first + 0 * other[0] }\n        else { if n > 0 then stock = []; 0 }) start\n    steps[0] true (\\() -> steps[0] false (\\() -> 0))\nupd 1",
            "def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef upd :: i64 -> i64 = \\n ->\n    let mut stock = numbers 10\n    let start = [\\(_outer: bool) (next: unit -> i64) -> next ()]\n    let steps = start |> Array.update 0 (\\_old outer next ->\n        if outer then { let first = ref stock[0]; let _ = next (); let other = numbers 900; deref first + 0 * other[0] }\n        else { if n > 0 then stock = []; 0 })\n    steps[0] true (\\() -> steps[0] false (\\() -> 0))\nupd 1",
            "def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef nested :: (bool -> (unit -> i64) -> i64) -> i64 = \\f ->\n    let step = new [bool -> (unit -> i64) -> i64] (1, \\_i outer next -> f outer next)\n    step[0] true (\\() -> step[0] false (\\() -> 0))\nlet mut stock = numbers 10\nnested (\\outer next ->\n    if outer then { let first = ref stock[0]; let _ = next (); let other = numbers 900; deref first + 0 * other[0] }\n    else { stock = []; 0 })",
        ] {
            let err = analyze_with_edition(partial_src, edition).expect_err(partial_src);
            assert_eq!(
                err.code, "E1005",
                "edition={edition:?}\n{partial_src}\ngot {err:?}"
            );
            assert_eq!(
                err.kind,
                Some("capture_exclusive_in_reusable_function"),
                "edition={edition:?}\n{partial_src}\ngot {err:?}"
            );
        }
        // 16. GB15: alias-into-array, keeping the original callback name, and double application
        // through a block alias stay rejected with E1005.
        for gb15_bad in [
            "def each :: own (i64 -> unit) -> ref [i64] -> unit = \\action values -> { let g = action; let kept = [g]; kept[0] values[0] }\nlet mut sum = 0\nlet values = [1, 2]\neach (\\x -> sum += x) (ref values)\nsum",
            "def each :: own (i64 -> unit) -> ref [i64] -> unit = \\action values -> Array.iterr ({ let g = action; \\x -> { g (deref x); action 1 } }) values\nlet mut sum = 0\nlet values = [1, 2]\neach (\\x -> sum += x) (ref values)\nsum",
            "def twice :: own (i64 -> i64) -> ref [i64] -> i64 = \\f xs -> { let g = f; g (g xs[0]) }\nlet mut sum = 0\nlet values = [1, 2]\ntwice (\\x -> { sum += x; x }) (ref values)",
        ] {
            let err = analyze_with_edition(gb15_bad, edition).expect_err(gb15_bad);
            assert_eq!(
                err.code, "E1005",
                "edition={edition:?}\n{gb15_bad}\ngot {err:?}"
            );
        }
        // 17. GB15: List.map and List.fold cannot return a borrow derived from an exclusive capture.
        for gb15_escape in [
            "let mut text = u8\"init\"\nlet xs = [|1, 2|]\nlet _ = List.map (\\_x -> { text = u8\"re-\" + u8\"buf\"; ref text }) (ref xs)\n0",
            "let init = u8\"seed\"\nlet mut text = u8\"init\"\nlet xs = [|1, 2|]\nlet _ = List.fold (\\_acc _x -> { text = u8\"re-\" + u8\"buf\"; ref text }) (ref init) (ref xs)\n0",
        ] {
            let err = analyze_with_edition(gb15_escape, edition).expect_err(gb15_escape);
            assert_eq!(
                err.code, "E1013",
                "edition={edition:?}\n{gb15_escape}\ngot {err:?}"
            );
            assert!(
                err.message.starts_with(
                    "a callback that captures an exclusive borrow cannot return a value that borrows from that exclusive capture"
                ),
                "edition={edition:?}\n{gb15_escape}\ngot {err:?}"
            );
        }
    }
}

#[test]
fn pr56_readonly_copy_views_preserve_drop_counts_and_value_independence() {
    let source = r#"
record Tracked { items: [i64], drops: Arc<Atomic<i64>> }
instance Drop<Tracked> {
    fn drop self =
        let _ = Atomic.fetch_add (Arc.get (ref self.drops)) 1
        ()
}
union Boxed = | Empty | Full of Tracked

def read_only :: ref Boxed -> i64 = \b ->
    match b with
    | Full t -> t.items[0] + t.items.length
    | Empty -> 0

def take_items :: ref Boxed -> [i64] = \b ->
    match b with
    | Full t -> t.items
    | Empty -> []

def make_boxed :: own Arc<Atomic<i64>> -> Boxed = \counter ->
    Boxed.Full (Tracked { items: [5, 6, 7], drops: counter })

def run_scoped :: own Arc<Atomic<i64>> -> i64 = \drops ->
    let b = make_boxed drops
    let a = read_only (ref b)
    let copy = take_items (ref b)
    let c = read_only (ref b)
    a + c + copy[2]

test "pr56 drop counts on readonly views escaping payloads and temporaries" =
    let drops = Arc.new (Atomic.create 0)
    let first = run_scoped (Arc.share (ref drops))
    Test.is_true (first == 23)
    Test.is_true (Atomic.load (Arc.get (ref drops)) == 1)
    let from_temp = match make_boxed (Arc.share (ref drops)) with
        | Full t -> t.items[1]
        | Empty -> -1
    Test.is_true (from_temp == 6)
    Test.is_true (Atomic.load (Arc.get (ref drops)) == 2)
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for target in [
        tsuzuri::driver::Target::Native,
        tsuzuri::driver::Target::Wasm32,
    ] {
        for optimization in [0, 3] {
            let report = tsuzuri::driver::run_tests(
                &module,
                &tsuzuri::driver::TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization} {}: {}", e.code, e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}\n{}",
                report.results[0].failure,
                report.results[0].output
            );
        }
    }
}

#[test]
fn pr57_large_owned_drop_counts_self_rebinding_and_inplace_record_update() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
record DropToken {
    weight: i64,
    log: Arc<Atomic<i64>>
}

instance Drop<DropToken> {
    fn drop token =
        let _ = Atomic.fetch_add (Arc.get (ref token.log)) token.weight
        ()
}

record BigOwned {
    tok: DropToken,
    v0: Vec<i64>,
    v1: Vec<i64>,
    v2: Vec<i64>,
    pad: [i64; 64],
    tag: i64
}

def make_big :: ref Arc<Atomic<i64>> -> i64 -> i64 -> BigOwned
fn make_big log weight tag =
    BigOwned {
        tok: DropToken { weight, log: Arc.share log },
        v0: Vec.of_array [tag],
        v1: Vec.of_array [tag * 2],
        v2: Vec.empty(),
        pad: FixedArray.init (\_ -> 0),
        tag
    }

def step_rebind :: ref Arc<Atomic<i64>> -> own BigOwned -> BigOwned
fn step_rebind log s =
    if s.tag < 0 then
        return { s with tag = 999 }
    // Overwrite `tok` (old token must drop once) while reading `s.tag` and `s.tok.weight` first!
    let next_tag = s.tag + s.tok.weight
    {
        s with
        tok = DropToken { weight: s.tok.weight + 1, log: Arc.share log };
        v0 = Vec.push_owned next_tag s.v0;
        tag = next_tag
    }

test "drop counts, self-rebinding, early return, and in-place record update are exact" =
    let log = Arc.new (Atomic.create 0)
    let total = {
        let mut s = make_big (ref log) 10 1;
        // Self-rebinding `s = step_rebind ... s`: distinct input & sret slots, old weight 10 drops once
        s = step_rebind (ref log) s;
        assert (Atomic.load (Arc.get (ref log)) == 10);
        // Second rebind: old weight 11 drops once (total drops = 21)
        s = step_rebind (ref log) s;
        assert (Atomic.load (Arc.get (ref log)) == 21);
        // Early-return branch with sret
        let early = step_rebind (ref log) (make_big (ref log) 100 (-5));
        assert (early.tag == 999);
        s.tag + s.v0[1] + s.v0[2] + early.tag
    }
    // s.tag = 1 + 10 + 11 = 22; s.v0 = [1, 11, 22]; early.tag = 999 => 22 + 11 + 22 + 999 = 1054
    assert (total == 1054)
    // All remaining tokens dropped: 10 + 11 + 12 (final s) + 100 (early) = 133
    assert (Atomic.load (Arc.get (ref log)) == 133)
"#;
    let module = analyze(source).unwrap();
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
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0].failure
            );
        }
    }
}

#[test]
fn pr57_soundness_regressions_readonly_byval_and_early_exit_drops() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
record DropTok { weight: i64, log: Arc<Atomic<i64>> }
instance Drop<DropTok> {
    fn drop tok =
        let _ = Atomic.fetch_add (Arc.get (ref tok.log)) tok.weight
        ()
}

// > 32 B Copy/!needs_drop (ReadOnlyByVal without sret)
record MedCopy { a: i64, b: i64, c: i64, d: i64, e: i64 }
// > 256 B Copy/!needs_drop (ReadOnlyByVal WITH sret)
record BigCopy { a: i64, pad: [i64; 32], i: i64 }

@inline(never)
def update_med :: MedCopy -> MedCopy
fn update_med s = { s with a = 99 }

@inline(never)
def update_big :: BigCopy -> BigCopy
fn update_big s = { s with a = 99 }

// > 512 B owned record (OwnedMove parameter + sret return)
record BigOwned {
    tok: DropTok,
    v0: Vec<i64>,
    v1: Vec<i64>,
    v2: Vec<i64>,
    pad: [i64; 64],
    tag: i64
}

def make_big :: ref Arc<Atomic<i64>> -> i64 -> i64 -> BigOwned
fn make_big log weight tag =
    BigOwned {
        tok: DropTok { weight, log: Arc.share log },
        v0: Vec.of_array [tag],
        v1: Vec.of_array [tag * 2],
        v2: Vec.empty(),
        pad: FixedArray.init (\_ -> 0),
        tag
    }

@inline(never)
def consume_big :: own BigOwned -> i64 -> i64
fn consume_big b k = b.tag + k

// 2a: local OwnedMove arg before early `return` in second arg
def test_2a :: ref Arc<Atomic<i64>> -> bool -> i64
fn test_2a log bail =
    let b = make_big log 10 1
    consume_big b (if bail then return 77 else 2)

// 2b: temporary OwnedMove arg before early `return` in second arg
def test_2b :: ref Arc<Atomic<i64>> -> bool -> i64
fn test_2b log bail =
    consume_big (make_big log 20 1) (if bail then return 88 else 2)

// 2c: local OwnedMove arg before @checked overflow inside try
def test_2c :: ref Arc<Atomic<i64>> -> bool -> i64
fn test_2c log boom =
    let max_i64 = 9223372036854775807
    let outcome =
        try
            let b = make_big log 30 1
            consume_big b (if boom then @checked (max_i64 + 1) else 2)
        with
        | e is OverflowException -> e
    match outcome with
    | Result.Ok v -> v
    | Result.Error _ -> -3

// 2d: temporary OwnedMove arg before @checked overflow inside try
def test_2d :: ref Arc<Atomic<i64>> -> bool -> i64
fn test_2d log boom =
    let max_i64 = 9223372036854775807
    let outcome =
        try
            consume_big (make_big log 40 1) (if boom then @checked (max_i64 + 1) else 2)
        with
        | e is OverflowException -> e
    match outcome with
    | Result.Ok v -> v
    | Result.Error _ -> -4

// 2e: sret tuple first field initialized before early `return` in second field
def test_2e :: ref Arc<Atomic<i64>> -> bool -> (BigOwned * BigOwned)
fn test_2e log bail =
    (
        make_big log 50 1,
        if bail then return (make_big log 5 2, make_big log 6 3) else make_big log 60 4
    )

// 2f: sret record literal first field initialized before early `return` or loop `break`
record PairOwned { first: BigOwned, second: BigOwned }

def test_2f_ret :: ref Arc<Atomic<i64>> -> bool -> PairOwned
fn test_2f_ret log bail =
    PairOwned {
        first: make_big log 70 1,
        second: if bail then return PairOwned { first: make_big log 7 2, second: make_big log 8 3 } else make_big log 80 4
    }

def test_2f_break :: ref Arc<Atomic<i64>> -> i64
fn test_2f_break log =
    let mut sum = 0
    for i in 0 ..< 2 do
        let p = PairOwned {
            first: make_big log 90 i,
            second: if i == 0 then { break; make_big log 91 i } else make_big log 91 i
        }
        sum = sum + p.first.tag + p.second.tag
    sum

test "bug5: ReadOnlyByVal record update never corrupts caller variable" =
    let xm = MedCopy { a: 1, b: 2, c: 3, d: 4, e: 5 }
    let ym = update_med xm
    assert (xm.a == 1)
    assert (ym.a == 99)
    assert (ym.e == 5)
    let xb = BigCopy { a: 1, pad: FixedArray.init (\_ -> 0), i: 9 }
    let yb = update_big xb
    assert (xb.a == 1)
    assert (yb.a == 99)
    assert (yb.i == 9)

test "bug6: OwnedMove arguments and sret fields drop cleanly on early return, break, and try-overflow" =
    let log = Arc.new (Atomic.create 0)
    assert (test_2a (ref log) true == 77)
    assert (Atomic.load (Arc.get (ref log)) == 10)
    assert (test_2b (ref log) true == 88)
    assert (Atomic.load (Arc.get (ref log)) == 30)
    assert (test_2c (ref log) true == -3)
    assert (Atomic.load (Arc.get (ref log)) == 60)
    assert (test_2d (ref log) true == -4)
    assert (Atomic.load (Arc.get (ref log)) == 100)
    let (e1, e2) = test_2e (ref log) true
    assert (e1.tag == 2 && e2.tag == 3)
    // First field (50) must already have dropped during early return!
    assert (Atomic.load (Arc.get (ref log)) == 150)
    let p = test_2f_ret (ref log) true
    assert (p.first.tag == 2 && p.second.tag == 3)
    // First field (70) must already have dropped during early return!
    assert (Atomic.load (Arc.get (ref log)) == 220)
    assert (test_2f_break (ref log) == 0)
    // First field (90) must have dropped when `break` exited the loop!
    assert (Atomic.load (Arc.get (ref log)) == 310)
"#;
    let module = analyze(source).unwrap();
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
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 2, "{target:?} -O{optimization}");
            for result in &report.results {
                assert!(
                    result.failure.is_none(),
                    "{target:?} -O{optimization} {}: {:?}\n{}",
                    result.case.name,
                    result.failure,
                    result.output
                );
            }
        }
    }

    // Read-only comparison on an overwritten heap-backed string field inside `{ s with text = ... }`
    // must still drop the overwritten string (zero leaked heap allocations).
    let str_source = r#"
record StrBox { text: string, tag: i64 }

@inline(never)
def make_long :: i64 -> string
fn make_long n =
    "0123456789abcdef0123456789abcdef_" + str n

@inline(never)
def label :: own bool -> string
fn label matched =
    if matched then "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_yes"
    else "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_no"

@inline(never)
def update_str :: own StrBox -> StrBox
fn update_str s =
    { s with text = label (s.text == "0123456789abcdef0123456789abcdef_1") }

test "record update with read-only comparison on overwritten string field frees old heap string" =
    let before = Alloc.snapshot ()
    let ok = {
        let s0 = StrBox { text: make_long 1, tag: 1 };
        let s1 = update_str s0;
        s1.text == "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_yes"
    }
    let delta = Alloc.since before
    assert ok
    assert (delta.allocs == delta.frees)
"#;
    let str_module = analyze(str_source).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &str_module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0].failure
            );
        }
    }
}

#[test]
fn owned_list_cons_pattern_moves_non_copy_bindings_and_consumes_subject() {
    let accepted = r#"
def take_head :: own [|string|] -> string = \xs ->
    match xs with
    | [||] -> ""
    | s :: _ -> s

def rec drain :: own [|string|] -> own i64 -> i64 = \xs acc ->
    match xs with
    | [||] -> acc
    | s :: rest -> drain rest (acc + s.length)

def take_tail :: own [|string|] -> [|string|] = \xs ->
    match xs with
    | [||] -> [||]
    | _ :: rest -> rest

def read_only_keeps_subject :: own [|string|] -> i64 = \xs ->
    let n = match xs with
        | [||] -> 0
        | s :: rest -> s.length + List.len (ref rest)
    n + List.len (ref xs)

def local_literal_head :: i64 -> string = \_ ->
    let words = [|"alpha", "beta", "gamma"|]
    match words with
    | first :: _ ->
        let mine = first
        mine
    | _ -> ""

def local_literal_worklist :: i64 -> i64 = \_ ->
    let mut todo = [|"alpha", "beta", "gamma"|]
    let mut total = 0
    while let item :: rest = todo do
        total = total + item.length
        todo = rest
    total

union Token = | Word of string | Number of i64
record Item { name: string, note: string }

def item :: i64 -> Item = \i -> Item { name: str (i + 100), note: str (i + 1000) }

def next_token :: own [|Token|] -> (string * [|Token|]) = \tokens ->
    match tokens with
    | token :: rest ->
        match token with
        | Word w -> (w, rest)
        | Number n -> (str n, rest)
    | _ -> ("", [||])

def nested_name :: i64 -> i64 = \n ->
    match new [|Item|] (n, \i -> item i) with
    | first :: rest ->
        let { name } = first
        let mine = name
        let left = rest
        mine.length * 10 + left.length
    | _ -> 0

def nested_group :: i64 -> i64 = \n ->
    match new [|[|string|]|] (n, \i -> [|str (i + 10), str i|]) with
    | words :: rest ->
        match words with
        | word :: _ ->
            let mine = word
            let left = rest
            mine.length * 10 + left.length
        | _ -> 0
    | _ -> 0

def nested_tail :: i64 -> i64 = \n ->
    match new [|Item|] (n, \i -> item i) with
    | first :: rest ->
        match rest with
        | second :: _ ->
            let mine = second
            let other = first
            mine.name.length * 10 + other.note.length
        | _ -> 0
    | _ -> 0

def nested_three :: i64 -> i64 = \n ->
    match new [|Maybe<Item>|] (n, \i -> Some (item i)) with
    | first :: _ ->
        match first with
        | Some found ->
            let { note } = found
            let mine = note
            mine.length
        | None -> 0
    | _ -> 0

def nested_keep :: i64 -> i64 = \n ->
    match new [|Item|] (n, \i -> item i) with
    | first :: _ ->
        let { name } = first
        let length = name.length
        let kept = first
        kept.note.length * 10 + length
    | _ -> 0

def nested_look :: i64 -> i64 = \n ->
    let items = new [|Item|] (n, \i -> item i)
    let length = match items with
        | first :: _ -> { let { name } = first; name.length }
        | _ -> 0
    length * 10 + items.length

test "non-copy list moves" =
    let before = Alloc.snapshot ()
    let ok = {
        take_head [|"alpha", "beta"|] == "alpha"
            && drain [|"a", "bb", "ccc"|] 0 == 6
            && (take_tail [|"x", "yy", "zzz"|]).length == 2
            && read_only_keeps_subject [|"p", "qq"|] == 4
            && local_literal_head 0 == "alpha"
            && local_literal_worklist 0 == 14
            && (match next_token [|Word "let", Word "x", Number 1|] with | (word, rest) -> word == "let" && rest.length == 2)
            && nested_name 3 == 32
            && nested_group 3 == 22
            && nested_tail 3 == 34
            && nested_three 3 == 4
            && nested_keep 3 == 43
            && nested_look 3 == 33
    }
    let delta = Alloc.since before
    assert ok
    assert (delta.allocs == delta.frees)
"#;
    let module =
        analyze(accepted).unwrap_or_else(|e| panic!("{accepted}\n{}: {}", e.code, e.message));
    use tsuzuri::driver::{Target, TestOptions, run_tests};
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
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0].failure
            );
        }
    }

    // After a consuming arm, reading the subject again is rejected with E1012.
    rejects_in(
        "def f :: own [|string|] -> (string * i64) = \\xs ->\n    let h = match xs with\n        | [||] -> \"\"\n        | s :: _ -> s\n    (h, xs.length)\n0",
        Edition::E2027,
        "E1012",
    );
    // Reading the subject inside a consuming arm body is rejected with E1012.
    rejects_in(
        "def f :: own [|string|] -> string = \\xs ->\n    match xs with\n    | [||] -> \"\"\n    | s :: _ ->\n        let _ = xs.length\n        s\n0",
        Edition::E2027,
        "E1012",
    );
    // Moving a non-Copy binding from a borrowed list stays rejected with E1012.
    rejects_in(
        "def f :: ref [|string|] -> string = \\xs ->\n    match xs with\n    | [||] -> \"\"\n    | s :: _ -> s\n0",
        Edition::E2027,
        "E1012",
    );
    // Moving inside a `when` guard stays rejected with E1012.
    rejects_in(
        "def take :: own string -> bool = \\s -> s.length > 0\ndef f :: own [|string|] -> string = \\xs ->\n    match xs with\n    | [||] -> \"\"\n    | s :: _ when take s -> s\n    | _ -> \"\"\n0",
        Edition::E2027,
        "E1012",
    );
    // Moving out of a record field holding a list stays rejected with E1012.
    rejects_in(
        "record Wrap { items: [|string|] }\ndef f :: own Wrap -> string = \\w ->\n    match w.items with\n    | [||] -> \"\"\n    | s :: _ -> s\n0",
        Edition::E2027,
        "E1012",
    );
    // Moving out of a user-Drop element payload stays rejected with E1012.
    rejects_in(
        "record Boxed { name: string }\ninstance Drop<Boxed> { fn drop _v = () }\ndef f :: own [|Boxed|] -> string = \\xs ->\n    match xs with\n    | [||] -> \"\"\n    | Boxed { name } :: _ -> name\n0",
        Edition::E2027,
        "E1012",
    );
    // Overlapping cons-pattern projections must not both be promoted to independent owners.
    rejects_in(
        "def f :: own [|string|] -> (string * string) = \\xs ->\n    match xs with\n    | [||] -> (\"\", \"\")\n    | (s as t) :: _ -> (s, t)\n0",
        Edition::E2027,
        "E1012",
    );
    rejects_in(
        "def f :: own [|(string * i64)|] -> (string * (string * i64)) = \\xs ->\n    match xs with\n    | [||] -> (\"\", (\"\", 0))\n    | ((a, _) as p) :: _ -> (a, p)\n0",
        Edition::E2027,
        "E1012",
    );
    // Disjoint field moves within one cons-pattern element remain accepted.
    assert!(
        analyze_with_edition(
            "def f :: own [|(string * string)|] -> (string * string) = \\xs ->\n    match xs with\n    | [||] -> (\"\", \"\")\n    | (a, b) :: _ -> (a, b)\n0",
            Edition::E2027,
        )
        .is_ok()
    );
    // GD65 C: negative cases for two-step moves from list elements.
    rejects_in(
        "record Item { name: string, note: string }\ninstance Drop<Item> { fn drop _v = () }\ndef f :: own [|Item|] -> string = \\xs ->\n    match xs with\n    | first :: _ -> { let { name } = first; let mine = name; mine }\n    | _ -> \"\"\n0",
        Edition::E2027,
        "E1012",
    );
    rejects_in(
        "record Item { name: string, note: string }\ndef f :: ref [|Item|] -> string = \\xs ->\n    match xs with\n    | first :: _ -> { let { name } = first; let mine = name; mine }\n    | _ -> \"\"\n0",
        Edition::E2027,
        "E1012",
    );
    rejects_in(
        "record Item { name: string, note: string }\nrecord Bag { items: [|Item|] }\ndef f :: own Bag -> string = \\bag ->\n    match bag.items with\n    | first :: _ -> { let { name } = first; let mine = name; mine }\n    | _ -> \"\"\n0",
        Edition::E2027,
        "E1012",
    );
    rejects_in(
        "record Item { name: string, note: string }\ndef f :: own [Item] -> string = \\xs ->\n    let { name } = xs[0]\n    let mine = name\n    mine\n0",
        Edition::E2027,
        "E1012",
    );
    rejects_in(
        "record Item { name: string, note: string }\ndef f :: own [|Item|] -> (string * Item) = \\xs ->\n    match xs with\n    | first :: _ ->\n        let { name } = first\n        (name, first)\n    | _ -> (\"\", Item { name: \"\", note: \"\" })\n0",
        Edition::E2027,
        "E1012",
    );
    rejects_in(
        "record Item { name: string, note: string }\ndef f :: own [|Item|] -> (string * string) = \\xs ->\n    match xs with\n    | first :: _ ->\n        let { name } = first\n        let { name: other } = first\n        (name, other)\n    | _ -> (\"\", \"\")\n0",
        Edition::E2027,
        "E1012",
    );
    rejects_in(
        "record Item { name: string, note: string }\ndef f :: own [|Item|] -> (string * i64) = \\xs ->\n    let h = match xs with\n        | first :: _ -> { let { name } = first; let mine = name; mine }\n        | _ -> \"\"\n    (h, xs.length)\n0",
        Edition::E2027,
        "E1012",
    );
    rejects_in(
        "record Item { name: string, note: string }\ndef take :: own string -> bool = \\s -> s.length > 0\ndef f :: own [|Item|] -> string = \\xs ->\n    match xs with\n    | first :: _ ->\n        match first with\n        | { name } when take name -> name\n        | _ -> \"\"\n    | _ -> \"\"\n0",
        Edition::E2027,
        "E1014",
    );

    // GB64 (D-75 D1): owned list consuming arms accept `Owned.Function` elements and Copy
    // function elements, and continue rejecting non-Copy values carrying ordinary functions.
    let owned_fn_accepted = r#"
def rec drain_fn :: own [|Owned.Function<unit, i64>|] -> i64 = \jobs ->
    match jobs with
    | job :: rest ->
        let n = Owned.call (ref job) ()
        n + drain_fn rest
    | [||] -> 0

record Job { run: Owned.Function<i64, i64>, id: i64 }

def finish_job :: own Job -> i64 = \j -> j.id
def job :: i64 -> Job = \id -> Job { run: Owned.function (\n -> n + id), id: id }

def rec drain_job :: own [|Job|] -> i64 = \l -> match l with | c :: rest -> { let n = finish_job c; n + drain_job rest } | [||] -> 0
def rec count_job :: own [|Job|] -> i64 = \l -> match l with | _ :: rest -> 1 + count_job rest | [||] -> 0
def head_job :: own [|Job|] -> i64 = \l -> match l with | c :: _ -> finish_job c | [||] -> 0
def two_job :: own [|Job|] -> i64 = \l -> match l with | [|a, b|] -> finish_job a * 10 + finish_job b | _ -> 0
def guarded_job :: own [|Job|] -> i64 = \l -> { if let c :: _ = l then finish_job c else 0 }

record Command { name: string, run: i64 -> i64 }

def rec run_tail :: own [|Command|] -> i64 -> i64 = \todo x ->
    if todo.length == 0 then return x
    let y = todo[0].run x
    run_tail (List.tail todo) y

record Step { run: i64 -> i64, id: i64 }

def rec apply_fn :: own [|i64 -> i64|] -> i64 -> i64 = \fs x ->
    match fs with
    | f :: rest -> apply_fn rest (f x)
    | [||] -> x

def rec total_step :: own [|Step|] -> i64 -> i64 = \fs x ->
    match fs with
    | s :: rest -> total_step rest (s.run x)
    | [||] -> x

test "gb64 owned function list consuming arms" =
    let before = Alloc.snapshot ()
    let ok = {
        let a = strdup "abc";
        let drained = drain_fn [|Owned.function (\() -> a.length), Owned.function (\() -> 4)|];
        drained == 7
            && drain_job [|job 1, job 2, job 3|] == 6
            && count_job [|job 1, job 2|] == 2
            && head_job [|job 4, job 5|] == 4
            && two_job [|job 6, job 7|] == 67
            && guarded_job [|job 8|] == 8
            && run_tail [|Command { name: "double", run: \n -> n * 2 }, Command { name: "next", run: \n -> n + 1 }|] 20 == 41
            && apply_fn [|\n -> n * 2, \n -> n + 1|] 20 == 41
            && total_step [|Step { run: \n -> n * 3, id: 1 }|] 5 == 15
    }
    let delta = Alloc.since before
    assert ok
    assert (delta.allocs == delta.frees)
"#;
    let owned_fn_module = analyze(owned_fn_accepted)
        .unwrap_or_else(|e| panic!("{owned_fn_accepted}\n{}: {}", e.code, e.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &owned_fn_module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0].failure
            );
        }
    }
    // Non-Copy elements carrying ordinary function values remain rejected with E1012 (D1).
    rejects_in(
        "record Command { name: string, run: i64 -> i64 }\ndef finish :: own Command -> i64 -> i64 = \\c x -> c.run x\ndef rec run_all :: own [|Command|] -> i64 -> i64 = \\todo x ->\n    match todo with\n    | c :: rest -> run_all rest (finish c x)\n    | [||] -> x\n0",
        Edition::E2027,
        "E1012",
    );
}

#[test]
fn gb63_pattern_view_of_owned_function_is_accepted_and_stays_readonly() {
    let accepted = r#"
record Job { run: Owned.Function<i64, i64>, id: i64 }

def size :: ref Maybe<string> -> i64 = \slot ->
    match slot with
    | Maybe.Some text -> text.length
    | Maybe.None -> -1

def fire :: ref Maybe<Owned.Function<i64, i64>> -> i64 -> i64 = \slot x ->
    match slot with
    | Maybe.Some f -> Owned.call (ref f) x
    | Maybe.None -> -1

def generic :: ref 'a -> i64 = \_ -> 1
def seen :: ref Maybe<'a> -> i64 = \slot -> match slot with | Maybe.Some x -> generic (ref x) | Maybe.None -> 0

def payload :: ref Maybe<Job> -> i64 = \m -> match m with | Maybe.Some x -> x.id | Maybe.None -> 0
def tuple :: ref (Job * i64) -> i64 = \p -> match p with | (x, k) -> x.id + k
def head :: ref [|Job|] -> i64 = \l -> match l with | x :: _ -> x.id | [||] -> 0
def tail :: ref [|Job|] -> i64 = \l -> match l with | _ :: t -> t.length | [||] -> 0
def first :: ref [Job] -> i64 = \a -> match a with | [x, ..] -> x.id | [] -> 0
def sum :: ref [(Job * i64)] -> i64 = \v -> { let mut n = 0; for (x, k) in v do n = n + x.id + k; n }
def guarded :: ref Maybe<Job> -> i64 = \m -> { if let Maybe.Some x = m then x.id else 0 }
def unwrapped :: ref Maybe<Job> -> i64 = \m -> { let Maybe.Some x = m else return 0; x.id }
def tested :: ref (i64 | Job) -> i64 = \u -> match u with | :? Job as x -> x.id | _ -> 0

def job :: i64 -> Job = \id -> Job { run: Owned.function (\n -> n + id), id: id }

def number :: ref (i64 | bool | Job) -> i64 = \u ->
    match u with
    | :? (i64 | bool) as x -> (match x with | :? i64 as n -> n | :? bool as _b -> 1)
    | _ -> 0

test "owned function pattern views" =
    let before = Alloc.snapshot ()
    let ok = {
        let text = Maybe.Some (strdup "four");
        let slot = Maybe.Some (Owned.function (\n -> n * 2));
        let some = Maybe.Some (job 1);
        let pair = (job 2, 10);
        let list = [|job 3, job 4|];
        let array = [job 5];
        let pairs = [(job 6, 1), (job 7, 2)];
        let either: (i64 | Job) = job 8;
        let a: (i64 | bool | Job) = 5;
        let b: (i64 | bool | Job) = job 8;
        size (ref text) == 4
            && fire (ref slot) 21 == 42
            && payload (ref some) == 1
            && tuple (ref pair) == 12
            && head (ref list) == 3
            && tail (ref list) == 1
            && first (ref array) == 5
            && sum (ref pairs) == 16
            && guarded (ref some) == 1
            && unwrapped (ref some) == 1
            && tested (ref either) == 8
            && seen (ref some) == 1
            && number (ref a) == 5
            && number (ref b) == 0
    }
    let delta = Alloc.since before
    assert ok
    assert (delta.allocs == delta.frees)
"#;
    let module =
        analyze(accepted).unwrap_or_else(|e| panic!("{accepted}\n{}: {}", e.code, e.message));
    use tsuzuri::driver::{Target, TestOptions, run_tests};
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
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}", e.message));
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0].failure
            );
        }
    }

    // Moving a view of `Owned.Function` remains rejected with E1012.
    rejects_in(
        "def fire :: ref Maybe<Owned.Function<i64, i64>> -> i64 -> i64 = \\slot x ->\n    match slot with\n    | Maybe.Some f -> { Owned.drop f; x }\n    | Maybe.None -> -1\n0",
        Edition::E2027,
        "E1012",
    );

    // Check Gate drop order and output across default, -O0, and -O0 --backend fast.
    let gate_src = r#"
record Gate { id: i64 }

instance Drop<Gate> {
    fn drop gate =
        do! IO.puts $"drop {gate.id}"
}

def fire :: ref Maybe<Owned.Function<i64, i64>> -> i64 -> i64 = \slot x ->
    match slot with
    | Maybe.Some f -> Owned.call f x
    | Maybe.None -> -1

def main :: unit -> i32 = \() ->
    let gate = Gate { id: 2 }
    let slot = Maybe.Some (Owned.function (\n -> n * gate.id))
    do! IO.puts $"{fire (ref slot) 21} {fire (ref slot) 1}"
    0
"#;
    let root = std::env::temp_dir().join(format!("tsuzuri-gb63-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir(&root).unwrap();
    fs::write(root.join("Main.tz"), gate_src).unwrap();
    for args in [
        vec!["run"],
        vec!["run", "-O0"],
        vec!["run", "-O0", "--backend", "fast"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(&args)
            .arg(&root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout)
                .unwrap()
                .replace("\r\n", "\n"),
            "42 2\ndrop 2\n",
            "{args:?}"
        );
    }
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn gd42_borrow_ends_after_last_use_and_empty_references() {
    let eat = "def eat :: own string -> i64 = \\s -> s.length\n";
    // Rejected A cases: borrow remains live across the conflicting access.
    for source in [
        format!(
            "{eat}let mut a = \"abcd\"\nlet mut k = 0i64\nlet r = ref a\nif r.length > 3 then {{ a = \"z\"; k = r.length }}\nk\n"
        ),
        format!("{eat}let mut a = \"abcd\"\nlet r = ref a\nlet _p = (r, eat a)\n0\n"),
        "let mut a = \"abcd\"\nlet mut i = 0i64\nlet r = ref a\nwhile i < r.length do { i = i + 1; a = \"z\" }\na.length\n".to_string(),
        "let mut a = \"abcd\"\nlet mut k = 0i64\nlet n = 1i64\nlet r = ref a\nlet _t = try { a = \"z\"; @checked (n + 1i64) } with | e -> { k = r.length; e }\nk\n".to_string(),
        "record Probe {r} { seen: ref {r} string }\n\
         instance Drop<Probe> { fn drop p = { let _ = p.seen.length; () } }\n\
         def peek {r} :: ref Probe {r} -> ref {r} string = \\p -> p.seen\n\
         let mut a = \"abcd\"\n\
         let r = ref a\n\
         (peek (ref (Probe { seen: r }))).length + { a = \"z\"; 1 }\n"
            .to_owned(),
    ] {
        rejects_in(&source, Edition::E2027, "E1014");
    }

    // Rejected B cases.
    let loop_escape = "def f :: unit -> i64 = \\() ->\n\
        \x20   let mut prev : Maybe<ref string> = None\n\
        \x20   let mut out = 0i64\n\
        \x20   for i in 0 ..< 3 do\n\
        \x20       if let Some p = prev then out = out + p.length\n\
        \x20       let s = str i\n\
        \x20       prev = Some (ref s)\n\
        \x20   out\n0\n";
    let err = analyze_with_edition(loop_escape, Edition::E2027).expect_err(loop_escape);
    assert_eq!(err.code, "E1013", "{}: {}", err.code, err.message);
    assert!(
        err.message
            .contains("assignment lets a reference outlive its owner"),
        "{}",
        err.message
    );

    rejects_in(
        "let mut inner = \"hello\"\n\
         let mut slots : [Maybe<ref string>] = [None, None]\n\
         Array.write 0 (Some (ref inner)) (ref mut slots)\n\
         inner = \"world\"\n\
         match slots[0] with | Some s -> s.length | None -> 0\n",
        Edition::E2027,
        "E1014",
    );

    rejects_in(
        "let m : Maybe<ref string> = None\n\
         match m with | Some r -> deref r | None -> \"\"\n",
        Edition::E2027,
        "E1012",
    );

    // Loop soundness regression: overwriting `r` in a loop must not prematurely drop `r` before
    // `LoopSummary` compares the iteration state.
    rejects_in(
        "let mut a = \"abcd\"\n\
         let mut r = ref a\n\
         let mut m = ref mut a\n\
         let mut i = 0i64\n\
         while i < 2 do\n\
             i = i + 1\n\
             m = ref mut a\n\
             r = ref (deref m)\n\
         r.length\n",
        Edition::E2027,
        "E1014",
    );

    // Empty `Maybe<ref mut i64>` and empty `[ref string]` index compile and run safely.
    let ok = "let empty_mut : Maybe<ref mut i64> = None\n\
        let n = match empty_mut with | Some r -> deref r | None -> 7\n\
        let empty_arr : [ref string] = []\n\
        let _read = \\() -> empty_arr[0].length\n\
        n\n";
    let res = analyze_with_edition(ok, Edition::E2027);
    assert!(res.is_ok(), "{ok}: {:?}", res.err());
}

#[test]
fn pr97_unmerged_or_patterns_still_reject_alias_and_moves() {
    let prelude = "union Tree = Leaf of i64 | One of Tree | Left of (Tree * Tree) | Right of (Tree * Tree)\n\
        def set :: ref mut Tree -> i64 = \\t ->\n\
            deref t = Leaf 5\n\
            1\n\
        def eat :: own Tree -> i64 = \\t -> 1\n";
    rejects_in(
        &format!(
            "{prelude}\
            def alias :: ref mut Tree -> i64 = \\t ->\n\
                match t with\n\
                | Left (x, _) | Right (_, x) ->\n\
                    let z = ref mut (deref x)\n\
                    deref x = Leaf 7\n\
                    set z\n\
                | _ -> 0\n\
            def main :: unit -> i32 = \\() -> 0\n"
        ),
        Edition::E2028,
        "E1014",
    );
    rejects_in(
        &format!(
            "{prelude}\
            def twice :: own Tree -> i64 = \\t ->\n\
                match t with\n\
                | Left (x, _) | Right (_, x) -> eat x + eat x\n\
                | _ -> 0\n\
            def main :: unit -> i32 = \\() -> 0\n"
        ),
        Edition::E2028,
        "E1012",
    );
    rejects_in(
        &format!(
            "{prelude}\
            def after :: own Tree -> i64 = \\t ->\n\
                let n = match t with | Left (x, _) | Right (_, x) -> eat x | _ -> 0\n\
                n + eat t\n\
            def main :: unit -> i32 = \\() -> 0\n"
        ),
        Edition::E2028,
        "E1012",
    );
}
