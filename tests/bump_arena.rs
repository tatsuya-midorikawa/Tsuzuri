//! C17: Scoped linear bump allocator (`BumpArena`) tests covering privacy, opaqueness, flat Copy
//! element restrictions, borrow exclusivity (`E1014`), escape prevention (`E1013`), `Send`/`!Sync`
//! thread safety, deterministic native/WASM IR, batch reuse with 0 allocations, chunk-growth
//! pointer immutability, alignment, edge cases, and Drop cleanup.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use tsuzuri::{analyze, analyze_modules, llvm};

fn rejects(source: &str, code: &str) -> String {
    let error = analyze(source).expect_err(source);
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
        assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
        ir
    })
}

fn scratch_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join(format!("c17-{tag}-{}-{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn bump_arena_primitives_are_private() {
    for source in [
        "BumpArena.__new 64",
        "BumpArena.__drop 0",
        "let mut pool = BumpArena.empty()\nBumpArena.__reset (ref mut pool)",
        "let pool = BumpArena.empty()\nBumpArena.__allocated_bytes (ref pool)",
        "let pool = BumpArena.empty()\nBumpArena.__capacity (ref pool)",
        "let pool = BumpArena.empty()\nlet s = BumpArena.__alloc_bytes 8 (ref pool)\ns.length",
        "let pool = BumpArena.empty()\nlet xs = [1i64]\nlet s = BumpArena.__copy_slice (ref xs) (ref pool)\ns.length",
        "let pool = BumpArena.empty()\nlet s = BumpArena.__init_slice 2 (\\i -> i) (ref pool)\ns.length",
        "let pool = BumpArena.empty()\nlet s = BumpArena.__fill_slice 2 7i64 (ref pool)\ns.length",
        "let pool = BumpArena.empty()\nlet v = BumpArena.__alloc 7i64 (ref pool)\nderef v",
    ] {
        let message = rejects(source, "E1022");
        assert!(
            message.contains("private to the standard BumpArena module"),
            "{source}\n{message}"
        );
    }
}

#[test]
fn bump_arena_is_opaque_noncopy_noncapture_reserved_and_opt_in() {
    for source in [
        "let pool: BumpArena = BumpArena { state: 0 }\n0",
        "let pool = BumpArena.empty()\npool.state",
        "let pool = BumpArena.empty()\nlet other = { pool with state = 0 }\n0",
        "let pool = BumpArena.empty()\nmatch pool with\n| BumpArena { state = s } -> s",
    ] {
        let message = rejects(source, "E1022");
        assert!(message.contains("is opaque"), "{source}\n{message}");
    }
    // Non-Copy: moving `pool` invalidates further use.
    rejects(
        "let pool = BumpArena.empty()\nlet other = pool\nBumpArena.allocated_bytes (ref pool) + BumpArena.allocated_bytes (ref other)",
        "E1012",
    );
    // Non-Capture: cannot capture a Drop value by value in a reusable closure.
    rejects(
        "let pool = BumpArena.empty()\nlet f = \\() -> BumpArena.allocated_bytes (ref pool)\nf ()",
        "E1005",
    );
    // Non-exportable and non-const.
    rejects(
        "export def bad :: BumpArena\nfn bad = BumpArena.empty()",
        "E1008",
    );
    rejects("const bad: BumpArena = BumpArena.empty()\n0", "E1026");
    // Reserved module name.
    let error = analyze_modules(&[("BumpArena", "")]).unwrap_err();
    assert_eq!(error.code, "E1011", "{}", error.message);
    // Opt-in: untouched programs emit zero BumpArena IR.
    for ir in emits("let xs = [1i64, 2i64]\nxs[0] + xs[1]") {
        assert!(!ir.contains("tz.bump"), "{ir}");
        assert!(!ir.contains("BumpArena"), "{ir}");
    }
}

#[test]
fn bump_arena_rejects_non_flat_element_types() {
    // Non-Copy types rejected by Copy<'a>.
    for source in [
        "let pool = BumpArena.empty()\nlet words = [\"a\", \"b\"]\nlet s = BumpArena.copy_slice (ref words) (ref pool)\ns.length",
        "let pool = BumpArena.empty()\nlet s = BumpArena.init_slice 2 (\\_ -> Vec.empty()) (ref pool)\nlet _: ref [Vec<i64>] = s\ns.length",
        "let pool = BumpArena.empty()\nlet s = BumpArena.alloc \"owned\" (ref pool)\ns.length",
        "record Guard { x: i64 }\ninstance Drop<Guard> {\n    fn drop _ = ()\n}\nlet pool = BumpArena.empty()\nlet s = BumpArena.alloc (Guard { x: 1 }) (ref pool)\ns.x",
    ] {
        rejects(source, "E1005");
    }
    // Heap-owning Copy types (`needs_drop == true`) would leak without per-element Drop.
    for source in [
        "let pool = BumpArena.empty()\nlet nested = [[1i64, 2i64]]\nlet s = BumpArena.copy_slice (ref nested) (ref pool)\ns.length",
        "let pool = BumpArena.empty()\nlet s = BumpArena.init_slice 2 (\\i -> [i, i + 1]) (ref pool)\ns.length",
        "let pool = BumpArena.empty()\nlet s = BumpArena.fill_slice 2 [|1i64, 2i64|] (ref pool)\ns.length",
        "let pool = BumpArena.empty()\nlet f = \\x -> x + 1i64\nlet s = BumpArena.alloc f (ref pool)\n(deref s) 1i64",
    ] {
        let message = rejects(source, "E1005");
        assert!(
            message.contains("flat Copy values without Drop or borrows"),
            "{source}\n{message}"
        );
    }
    // Borrow-carrying Copy types (`carries_loans == true`) would violate `{r}` region soundness.
    for source in [
        "let pool = BumpArena.empty()\nlet x = 1i64\nlet refs = [ref x]\nlet s = BumpArena.copy_slice (ref refs) (ref pool)\ns.length",
        "def bad :: ref [ubyte] -> ref BumpArena -> i64\nfn bad data pool =\n    let s = BumpArena.init_slice 2 (\\_ -> data) pool\n    s.length\nlet pool = BumpArena.empty()\nlet raw = [1ubyte, 2ubyte]\nbad (ref raw) (ref pool)",
        "record View {r} { data: ref {r} [ubyte] }\nlet pool = BumpArena.empty()\nlet raw = [1ubyte]\nlet views = [View { data: ref raw }]\nlet s = BumpArena.copy_slice (ref views) (ref pool)\ns.length",
        "let pool = BumpArena.empty()\nlet x = 42i64\nlet _s = BumpArena.alloc (ref x) (ref pool)\n0",
    ] {
        let message = rejects(source, "E1005");
        assert!(
            message.contains("flat Copy values without Drop or borrows"),
            "{source}\n{message}"
        );
    }
    // Generic wrapper accepts flat types and rejects heap-owning Copy types on specialization.
    let wrapper = "def dup {r} :: Copy<'a> => ref ['a] -> ref {r} BumpArena -> ref {r} ['a]\nfn dup xs pool = BumpArena.copy_slice xs pool\n";
    emits(&format!(
        "{wrapper}let pool = BumpArena.empty()\nlet xs = [1i64, 2i64]\nlet s = dup (ref xs) (ref pool)\ns[0] + s[1]"
    ));
    let message = rejects(
        &format!(
            "{wrapper}let pool = BumpArena.empty()\nlet xs = [[1i64]]\nlet s = dup (ref xs) (ref pool)\ns.length"
        ),
        "E1005",
    );
    assert!(
        message.contains("flat Copy values without Drop or borrows"),
        "{message}"
    );
}

#[test]
fn bump_arena_enforces_borrow_exclusivity_and_scope_lifetime() {
    // E1014: reset while any slice/ref borrowed from the arena is live.
    for source in [
        "let mut pool = BumpArena.empty()\nlet data = [1ubyte, 2ubyte]\nlet s = BumpArena.copy_slice (ref data) (ref pool)\nBumpArena.reset (ref mut pool)\ns[0] as i64",
        "let mut pool = BumpArena.empty()\nlet s = BumpArena.alloc_bytes 16 (ref pool)\nBumpArena.reset (ref mut pool)\ns.length",
        "let mut pool = BumpArena.empty()\nlet s = BumpArena.init_slice 4 (\\i -> i) (ref pool)\nBumpArena.reset (ref mut pool)\ns[0]",
        "let mut pool = BumpArena.empty()\nlet s = BumpArena.fill_slice 4 9i64 (ref pool)\nBumpArena.reset (ref mut pool)\ns[0]",
        "let mut pool = BumpArena.empty()\nlet v = BumpArena.alloc 7i64 (ref pool)\nBumpArena.reset (ref mut pool)\nderef v",
        // Moving `pool` while a slice is live is also E1014.
        "let pool = BumpArena.empty()\nlet data = [1ubyte, 2ubyte]\nlet s = BumpArena.copy_slice (ref data) (ref pool)\nlet moved = pool\ns.length + BumpArena.allocated_bytes (ref moved)",
        // A borrowed view record wrapping a BumpArena slice blocks reset with E1014.
        "record RespView {r} { bulk: ref {r} [ubyte] }\nlet mut pool = BumpArena.empty()\nlet raw = [65ubyte, 66ubyte]\nlet view = RespView { bulk: BumpArena.copy_slice (ref raw) (ref pool) }\nBumpArena.reset (ref mut pool)\nview.bulk.length",
    ] {
        let message = rejects(source, "E1014");
        assert!(
            message.starts_with("access conflicts with a live borrow"),
            "{source}\n{message}"
        );
    }

    // E1013: returning a slice or borrowed view out of BumpArena's scope.
    for source in [
        "def escape :: unit -> ref [ubyte]\nfn escape _ =\n    let pool = BumpArena.empty()\n    BumpArena.alloc_bytes 8 (ref pool)\n(escape ()).length",
        "let escaped = {\n    let pool = BumpArena.empty();\n    let data = [1i64, 2i64];\n    BumpArena.copy_slice (ref data) (ref pool)\n}\nescaped[0]",
        "record RespView {r} { bulk: ref {r} [ubyte] }\nlet escaped = {\n    let pool = BumpArena.empty();\n    let raw = [65ubyte];\n    RespView { bulk: BumpArena.copy_slice (ref raw) (ref pool) }\n}\nescaped.bulk.length",
        "(BumpArena.alloc_bytes 8 (BumpArena.with_capacity 16)).length",
    ] {
        rejects(source, "E1013");
    }

    // Named region `{r}` decouples the returned slice from a short-lived source or closure capture.
    emits(
        "let mut pool = BumpArena.empty()\n\
         let copied = {\n\
             let tmp = [10i64, 20i64, 30i64];\n\
             BumpArena.copy_slice (ref tmp) (ref pool)\n\
         }\n\
         let built = {\n\
             let bias = [1i64, 2i64, 3i64];\n\
             BumpArena.init_slice 3 (\\i -> bias[i] * 100) (ref pool)\n\
         }\n\
         let sum1 = copied[0] + built[2]\n\
         BumpArena.reset (ref mut pool)\n\
         let piped = ref pool |> BumpArena.alloc_bytes 8\n\
         let n = piped.length\n\
         ref mut pool |> BumpArena.reset\n\
         sum1 + n + BumpArena.allocated_bytes (ref pool)",
    );
}

#[test]
fn bump_arena_is_send_and_not_sync() {
    // Send: owned BumpArena moves cleanly into a tzroutine.
    emits(
        "let pool = BumpArena.with_capacity 128\n\
         let _t = tzroutine {\n\
             let s = BumpArena.init_slice 4 (\\i -> i) (ref pool);\n\
             assert (s[3] == 3)\n\
         }\n\
         0",
    );
    // !Sync: Routine.scope cannot share `ref BumpArena` across tzroutines.
    let message = rejects(
        "let pool = BumpArena.empty()\n\
         let _ = Routine.scope (ref pool) 2 (\\shared _i -> {\n\
             let s = BumpArena.alloc_bytes 8 shared;\n\
             s.length\n\
         })\n\
         0",
        "E1013",
    );
    assert!(message.contains("not Sync"), "{message}");
    // !Sync: Arc<BumpArena> cannot be sent or shared (Arc.new requires Send + Sync or Wait/Arc).
    let message = rejects(
        "let pool = Arc.new (BumpArena.empty())\n\
         let _t = tzroutine {\n\
             let s = BumpArena.alloc_bytes 8 (Arc.get (ref pool));\n\
             assert (s.length == 8)\n\
         }\n\
         0",
        "E1013",
    );
    assert!(
        message.contains("Arc") || message.contains("Sync") || message.contains("Send"),
        "{message}"
    );
    // !Sync: Parallel.for_each_chunk_with cannot share `ref BumpArena`.
    let message = rejects(
        "let pool = BumpArena.empty()\n\
         let mut data = [1i64, 2i64, 3i64, 4i64]\n\
         Parallel.for_each_chunk_with 2 (ref pool) (\\shared _offset chunk -> {\n\
             let _s = BumpArena.alloc_bytes chunk.length shared;\n\
             ()\n\
         }) (ref mut data[0..])\n\
         data[0]",
        "E1013",
    );
    assert!(message.contains("not Sync"), "{message}");
    // Borrowing `ref pool` across a tzroutine boundary is rejected with E1013.
    rejects(
        "let pool = BumpArena.empty()\n\
         let shared = ref pool\n\
         let _t = tzroutine {\n\
             let _s = BumpArena.alloc_bytes 8 shared;\n\
             ()\n\
         }\n\
         0",
        "E1013",
    );
}

#[test]
fn bump_arena_shared_ops_are_rejected_in_pure_def() {
    for body in [
        "    let _ = BumpArena.alloc_bytes 1 pool\n    BumpArena.allocated_bytes pool",
        "    BumpArena.allocated_bytes pool",
        "    BumpArena.capacity pool",
        "    let v = BumpArena.alloc 42i64 pool\n    deref v",
        "    let src = [1i64, 2i64]\n    let s = BumpArena.copy_slice (ref src) pool\n    s.length",
        "    let s = BumpArena.fill_slice 4 7i64 pool\n    s.length",
        "    let s = BumpArena.init_slice 4 (\\i -> i) pool\n    s.length",
    ] {
        let source = format!(
            "pure def f :: ref BumpArena -> i64\n\
             fn f pool =\n\
             {body}\n\
             let pool = BumpArena.empty()\n\
             f (ref pool)"
        );
        rejects(&source, "E1029");
    }
}

#[test]
fn bump_arena_ir_contains_inline_fast_path_and_cold_slow_path() {
    let source = "export def run :: i64 -> i64\n\
        fn run n =\n\
            let mut pool = BumpArena.with_capacity 256\n\
            let s = BumpArena.alloc_bytes n (ref pool)\n\
            let len = s.length\n\
            BumpArena.reset (ref mut pool)\n\
            len + BumpArena.allocated_bytes (ref pool)\n";
    for ir in emits(source) {
        assert_eq!(
            ir.matches("define internal i64 @tz.bump.new(i64 %capacity)")
                .count(),
            1
        );
        assert_eq!(
            ir.matches("define internal void @tz.bump.reset(ptr %state)")
                .count(),
            1
        );
        assert_eq!(
            ir.matches("define internal void @tz.bump.drop(ptr %state)")
                .count(),
            1
        );
        assert_eq!(
            ir.matches("define internal ptr @tz.bump.alloc_slow(ptr %state, i64 %bytes, i64 %align) cold noinline nounwind")
                .count(),
            1
        );
        assert!(ir.contains("call ptr @tz.bump.alloc_slow("));
    }
}

const RUNTIME_SUITE: &str = r#"
record Point { x: i64, y: f64, tag: ubyte }
record Empty {}
record RespView {r} { bulk: ref {r} [ubyte] }
union Value = None | Int of i64 | Pair of (ubyte * i32)

test "10000 slices x 100 batches have zero OS allocations after warmup" =
    let mut pool = BumpArena.empty()
    let source = new [ubyte](32, \i -> ((i * 7 + 3) % 251) as ubyte)
    // Batch 0: warmup from empty(), growing across multiple chunks.
    let mut warmup_sum = 0i64
    for i in 0i64 ..< 10000i64 do
        let len = (i % 32) + 1
        let part = ref source[0 ..< len]
        let copied = BumpArena.copy_slice part (ref pool)
        warmup_sum = warmup_sum + (copied[0] as i64) + (copied[len - 1] as i64)
    assert (warmup_sum > 0 && BumpArena.allocated_bytes (ref pool) > 100000)
    BumpArena.reset (ref mut pool)
    assert (BumpArena.allocated_bytes (ref pool) == 0)
    let start = Alloc.snapshot ()
    let mut total = 0i64
    for _batch in 1i64 ..< 100i64 do
        let mut batch_sum = 0i64
        for i in 0i64 ..< 10000i64 do
            let len = (i % 32) + 1
            let part = ref source[0 ..< len]
            let copied = BumpArena.copy_slice part (ref pool)
            batch_sum = batch_sum + (copied[0] as i64) + (copied[len - 1] as i64)
        assert (batch_sum == warmup_sum)
        total = total + batch_sum
        BumpArena.reset (ref mut pool)
        assert (BumpArena.allocated_bytes (ref pool) == 0)
    let used = Alloc.since start
    assert (used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && used.bytes == 0)
    assert (total == warmup_sum * 99)

test "chunk growth preserves pointer immutability for all earlier slices" =
    // Start with a tiny chunk so we cross many chunk boundaries (32 -> 64 -> 128 -> 256 -> ...).
    let mut pool = BumpArena.with_capacity 32
    let s0 = BumpArena.init_slice 17 (\i -> ((i + 1) * 3) as ubyte) (ref pool)
    let s1 = BumpArena.init_slice 29 (\i -> ((i + 5) * 7) as ubyte) (ref pool)
    let mut kept: Vec<RespView> = Vec.empty()
    let mut chunk_slices = 0i64
    for k in 0i64 ..< 128i64 do
        let len = (k % 37) + 13
        let slice = BumpArena.init_slice len (\i -> ((k * 13 + i * 5 + 1) % 251) as ubyte) (ref pool)
        kept = Vec.push_owned (RespView { bulk: slice }) kept
        chunk_slices = chunk_slices + 1
    assert (chunk_slices == 128)
    // Verify the earliest slices from chunk 0 were never moved or corrupted.
    for i in 0i64 ..< 17i64 do assert (s0[i] == (((i + 1) * 3) as ubyte))
    for i in 0i64 ..< 29i64 do assert (s1[i] == (((i + 5) * 7) as ubyte))
    // Verify every single byte of all 128 slices across every chunk.
    for k in 0i64 ..< 128i64 do
        let len = (k % 37) + 13
        let v = Vec.at k (ref kept)
        assert (v.bulk.length == len)
        for i in 0i64 ..< len do
            assert (v.bulk[i] == (((k * 13 + i * 5 + 1) % 251) as ubyte))
    assert (BumpArena.capacity (ref pool) > 2000)

test "alignment and heterogeneous flat Copy types stay exact" =
    let pool = BumpArena.with_capacity 48
    let b1 = BumpArena.alloc_bytes 1 (ref pool)
    let u16s = BumpArena.init_slice 5 (\i -> (1000 + i) as i16) (ref pool)
    let b2 = BumpArena.alloc_bytes 3 (ref pool)
    let i32s = BumpArena.fill_slice 4 (-77i32) (ref pool)
    let b3 = BumpArena.alloc_bytes 1 (ref pool)
    let i64s = BumpArena.init_slice 6 (\i -> i * 1_000_000_000i64) (ref pool)
    let b4 = BumpArena.alloc_bytes 1 (ref pool)
    let i128v = BumpArena.alloc 170141183460469231731687303715884105727i128 (ref pool)
    let b5 = BumpArena.alloc_bytes 1 (ref pool)
    let neg_zero = BumpArena.fill_slice 3 (-0.0) (ref pool)
    let pts = BumpArena.init_slice 4 (\i -> Point { x: i * 10, y: (i as f64) * 0.5, tag: (i + 1) as ubyte }) (ref pool)
    let pairs = BumpArena.init_slice 4 (\i -> ((i as ubyte), i * 11i64)) (ref pool)
    let enums = BumpArena.init_slice 3 (\i -> if i == 0 then Value.None elif i == 1 then Value.Int 99 else Value.Pair (7ubyte, 42i32)) (ref pool)
    let fa: [i32; 3] = [10i32, 20i32, 30i32]
    let fixed = BumpArena.alloc fa (ref pool)
    let v2: f64x2 = Simd.of_lanes2 1.0 2.0
    let vec2 = BumpArena.alloc v2 (ref pool)
    let b6 = BumpArena.alloc_bytes 1 (ref pool)
    let v4: f64x4 = Simd.of_lanes4 1.0 2.0 3.0 4.0
    let vec4 = BumpArena.alloc v4 (ref pool)
    assert (b1.length == 1 && b1[0] == 0ubyte)
    assert (b2.length == 3 && b2[2] == 0ubyte)
    assert (b3.length == 1 && b4.length == 1 && b5.length == 1 && b6.length == 1)
    assert (u16s[0] == 1000i16 && u16s[4] == 1004i16)
    assert (i32s[0] == -77i32 && i32s[3] == -77i32)
    assert (i64s[5] == 5_000_000_000i64)
    assert (deref i128v == 170141183460469231731687303715884105727i128)
    assert (Math.signbit neg_zero[0] && Math.signbit neg_zero[2])
    assert (pts[3].x == 30 && pts[3].y == 1.5 && pts[3].tag == 4ubyte)
    match pairs[3] with
    | (tag, num) -> assert (tag == 3ubyte && num == 33i64)
    match enums[2] with
    | Value.Pair (tag, n) -> assert (tag == 7ubyte && n == 42i32)
    | _ -> assert false
    let f = deref fixed
    assert (f[0] == 10i32 && f[1] == 20i32 && f[2] == 30i32)
    assert (Simd.sum_lanes (deref vec2) == 3.0)
    assert (Simd.sum_lanes (deref vec4) == 10.0)

test "edge cases, zero lengths, self-copy, reentrant init, and drop cleanup" =
    let start = Alloc.snapshot ()
    {
        let mut empty_pool = BumpArena.empty();
        assert (BumpArena.allocated_bytes (ref empty_pool) == 0 && BumpArena.capacity (ref empty_pool) == 0);
        BumpArena.reset (ref mut empty_pool);
        BumpArena.reset (ref mut empty_pool);
        let z0 = BumpArena.alloc_bytes 0 (ref empty_pool);
        let empty_arr: [i64] = [];
        let z1 = BumpArena.copy_slice (ref empty_arr) (ref empty_pool);
        let z2 = BumpArena.init_slice 0 (\_ -> { assert false; 0i64 }) (ref empty_pool);
        let z3 = BumpArena.fill_slice 0 42i64 (ref empty_pool);
        assert (z0.length == 0 && z1.length == 0 && z2.length == 0 && z3.length == 0);
        assert (BumpArena.allocated_bytes (ref empty_pool) == 0 && BumpArena.capacity (ref empty_pool) == 0);
        let _u = BumpArena.alloc (Empty {}) (ref empty_pool);
        assert (BumpArena.allocated_bytes (ref empty_pool) == 1);
        // Copy a slice that already lives inside the same BumpArena.
        let a = BumpArena.init_slice 5 (\i -> i * 2) (ref empty_pool);
        let b = BumpArena.copy_slice a (ref empty_pool);
        for i in 0i64 ..< 5i64 do assert (a[i] == i * 2 && b[i] == i * 2);
        // Re-entrant init_slice allocating from the same BumpArena does not corrupt the outer slice.
        let pool_ref = ref empty_pool;
        let outer = BumpArena.init_slice 8 (\i -> {
            let inner = BumpArena.fill_slice 64 ((i + 1) as ubyte) pool_ref;
            (inner[0] as i64) + (inner[63] as i64) + i
        }) pool_ref;
        for i in 0i64 ..< 8i64 do assert (outer[i] == (i + 1) * 2 + i);
        // Temporary BumpArena via BorrowOperand drops cleanly without leaking.
        let tmp_cap = BumpArena.capacity (BumpArena.with_capacity 64);
        assert (tmp_cap == 64);
        // Force multi-chunk growth then drop the arena at block exit.
        for _ in 0i64 ..< 30i64 do
            let _ = BumpArena.alloc_bytes 2048 (ref empty_pool)
            ()
        ()
    }
    let used = Alloc.since start
    assert (used.allocs > 0 && used.allocs == used.frees)

test "with_capacity serves first batch with zero extra allocations" =
    let pool = BumpArena.with_capacity 4096
    let start = Alloc.snapshot ()
    let mut sum = 0i64
    for i in 0i64 ..< 100i64 do
        let s = BumpArena.fill_slice 4 i (ref pool)
        sum = sum + s[0]
    let used = Alloc.since start
    assert (used.allocs == 0 && used.frees == 0 && sum == 4950)
"#;

#[test]
fn bump_arena_runtime_native_and_wasm_o0_and_o3() {
    let root = scratch_dir("runtime");
    fs::write(root.join("Main.tz"), RUNTIME_SUITE).unwrap();
    let cache = root.join("cache");
    let bin = env!("CARGO_BIN_EXE_tsuzuri");

    for (label, extra_args) in [
        ("native -O0", vec!["-O0"]),
        ("native -O3", vec!["-O3"]),
        ("wasm32 -O0", vec!["--target", "wasm32", "-O0"]),
        ("wasm32 -O3", vec!["--target", "wasm32", "-O3"]),
    ] {
        let mut cmd = Command::new(bin);
        cmd.arg("test")
            .arg(&root)
            .args(&extra_args)
            .env("TSUZURI_CACHE_DIR", &cache);
        let output = cmd.output().unwrap();
        assert!(
            output.status.success(),
            "{label} failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bump_arena_negative_sizes_trap() {
    let root = scratch_dir("traps");
    let cache = root.join("cache");
    let bin = env!("CARGO_BIN_EXE_tsuzuri");

    for (name, source) in [
        ("with_capacity", "let _p = BumpArena.with_capacity (-1)\n0"),
        (
            "alloc_bytes",
            "let p = BumpArena.empty()\nlet _s = BumpArena.alloc_bytes (-1) (ref p)\n0",
        ),
        (
            "init_slice",
            "let p = BumpArena.empty()\nlet _s = BumpArena.init_slice (-1) (\\i -> i) (ref p)\n0",
        ),
        (
            "fill_slice",
            "let p = BumpArena.empty()\nlet _s = BumpArena.fill_slice (-1) 0i64 (ref p)\n0",
        ),
    ] {
        let case_dir = root.join(name);
        fs::create_dir_all(&case_dir).unwrap();
        fs::write(case_dir.join("Main.tz"), source).unwrap();
        let output = Command::new(bin)
            .args(["run"])
            .arg(&case_dir)
            .arg("-O0")
            .env("TSUZURI_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "{name} should have trapped but succeeded"
        );
    }
    let _ = fs::remove_dir_all(&root);
}
