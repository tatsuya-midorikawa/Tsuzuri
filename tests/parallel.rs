use tsuzuri::syntax::Edition;
use tsuzuri::{analyze, analyze_with_edition, llvm};

#[test]
fn parallel_apis_are_typed_and_keep_their_ownership_boundary() {
    for source in [
        "let values = Parallel.init 10 (index -> index + 1)\nParallel.sum (ref values)",
        "let values = [1, 2, 3]\nlet result = Parallel.map (value -> value + 1) (ref values[1..3])\nParallel.reduce 0 (left -> right -> left - right) (ref result)",
        "let values = [\"hello\", \"world\"]\nlet result = Parallel.map_ref (value -> value.length) (ref values)\nArray.sum (ref result)",
        "let result = Parallel.init 2 (index -> value -> index + value)\nresult.length",
        "def make :: i64 -> i64 -> i64 -> i64\nfn make offset index value = offset + index + value\nlet result = Parallel.init 2 (make 10)\nresult.length",
        "let functions = [value -> value + 1]\nlet result = Parallel.init 2 functions[0]\nresult.length",
        "let callback = if true then (value -> value + 1) else (value -> value + 2)\nlet result = Parallel.init 2 callback\nresult.length",
    ] {
        let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }
    for source in [
        "let number = 1\nlet borrowed = ref number\nParallel.init 2 (index -> deref borrowed + index)",
        "let values = [1, 2]\nParallel.map_ref (value -> ignored -> deref value + ignored) (ref values)",
        "def apply :: (i64 -> i64) -> [i64]\nfn apply callback = Parallel.init 2 callback",
        "let operation = Parallel.init\noperation 2 (index -> index)",
        "let number = 1\nlet borrowed = ref number\nlet callback = value -> value + deref borrowed\nlet functions = [callback]\nParallel.map (function -> function 1) (ref functions)",
        "def apply :: ref [i64 -> i64] -> [i64]\nfn apply functions = Parallel.map (function -> function 1) functions",
        "let values = [1, 2]\nParallel.map_ref (value -> new [i64 -> i64](2, index -> delta -> deref value + index + delta)) (ref values)",
        "let values = [1, 2]\nParallel.map_ref (value -> { let result = delta -> deref value + delta; if true then result else result }) (ref values)",
    ] {
        assert_eq!(analyze(source).unwrap_err().code, "E1013", "{source}");
    }
    assert_eq!(
        analyze("let values = [\"x\"]\nParallel.map (value -> value.length) (ref values)")
            .unwrap_err()
            .code,
        "E1005"
    );
    assert_eq!(
        analyze("let values = [\"x\"]\nParallel.sum (ref values)")
            .unwrap_err()
            .code,
        "E1005"
    );
}

#[test]
fn parallel_codegen_uses_fixed_chunks_and_the_existing_runtime() {
    let module = analyze("export def calculate :: i64 -> i64\nfn calculate length = { let offset = 3; let values = Parallel.init length (index -> index + offset); Parallel.sum (ref values) }").unwrap();
    let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    // Natively the chunks run on the tzroutine scheduler (TZ12).
    assert!(ir.contains("call i32 @tsuzuri_tz_parallel(ptr @tz.parallel.chunk."));
    assert!(ir.contains("@tz.parallel.chunk."));
    assert!(ir.contains("@tz.specialized."));
    assert!(ir.contains(", 4096") && ir.contains(", 1024"));
    assert!(
        !ir.lines()
            .any(|line| line.contains("call ") && line.contains("ptr @tz.alloc(i64 32)"))
    );
}

/// A borrowed temporary is the input of `Parallel.map`, `map_ref` and `reduce`: it lives in a slot
/// until the chunks finish and is dropped after them, as the shared value of `Routine.scope` is.
/// A27 made the direct form (`Array.get 0 rows` passed to `ref ['a]`) reach it without `ref`, so its
/// IR is the IR of the explicit `ref (...)` form.
#[test]
fn parallel_inputs_borrow_temporaries() {
    let program = |result: &str| {
        format!(
            "export def run :: i64 -> i64\nfn run n =\n    let rows = [[n, 1], [2]]\n    \
             let words = [\"a\", \"bc\"]\n    {result}\n"
        )
    };
    let operations = [
        ("Array.sum (Parallel.map (\\value -> value + 1) ", ")"),
        (
            "Array.sum (Parallel.map_ref (\\value -> deref value * 2) ",
            ")",
        ),
        ("Parallel.reduce 0 (\\left right -> left + right) ", ""),
    ];
    for edition in [Edition::E2026, Edition::E2027] {
        for (call, close) in operations {
            let explicit = program(&format!("{call}(ref (Array.get 0 rows)){close}"));
            let direct = program(&format!("{call}(Array.get 0 rows){close}"));
            let explicit = analyze_with_edition(&explicit, edition)
                .unwrap_or_else(|error| panic!("{explicit}\n{error:?}"));
            let direct = analyze_with_edition(&direct, edition)
                .unwrap_or_else(|error| panic!("{direct}\n{error:?}"));
            for wasm in [false, true] {
                let ir = llvm::emit_target(&explicit, llvm::Entry::Library, wasm).unwrap();
                assert_eq!(
                    ir,
                    llvm::emit_target(&direct, llvm::Entry::Library, wasm).unwrap(),
                    "{call}"
                );
                assert_eq!(
                    ir,
                    llvm::emit_target(&explicit, llvm::Entry::Library, wasm).unwrap()
                );
            }
        }
    }
    // A temporary that owns heap values, made by another call (2027: `Array.map` lends the strings).
    let source = program(
        "Array.sum (Parallel.map_ref (\\word -> word.length) (Array.map (\\word -> String.repeat 2 word) (ref words)))",
    );
    let module = analyze_with_edition(&source, Edition::E2027)
        .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    for wasm in [false, true] {
        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
    }
}

fn f22_emits(source: &str) -> [String; 2] {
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
            "{source}: duplicate declarations"
        );
        ir
    })
}

fn f22_rejects(source: &str, code: &str) -> String {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error.into_data().message
}

fn scratch_dir(label: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join(format!("f22-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// F22: `Parallel.init_with` shares `ref 's` (`Sync<'s>`) without copying the input, runs on
/// native (`tsuzuri_tz_parallel`) and standalone WASM (`tsuzuri_task_parallel`, zero imports) at
/// `-O0` and `-O3`, and matches sequential execution.
#[test]
fn parallel_init_with_shares_context_zero_copy_and_matches_sequential() {
    let [native_ir, wasm_ir] = f22_emits(
        r#"let data: [ubyte] = [1i8u, 2i8u, 3i8u, 4i8u, 5i8u, 6i8u]
let weights = [10i64, 20i64, 30i64]
let pair = (ref data, ref weights)
let base = 7i64
let a = Parallel.init_with 3 (ref data) (\src i -> (src[i * 2] as i64) + (src[i * 2 + 1] as i64))
let b = Parallel.init_with 3 (ref pair) (\p i -> match p with | (bs, ws) -> (bs[i] as i64) + ws[i])
let c = Parallel.init_with 3 (ref (\x -> x + base)) (\f i -> (deref f) i)
let empty = Parallel.init_with 0 (ref data) (\src i -> src[i] as i64)
let opaque: ref [ubyte] -> i64 -> i64 = if true then (\src i -> (src[i] as i64) + 1) else (\src i -> (src[i] as i64) + 2)
let d = Parallel.init_with 3 (ref data) opaque
let temp = Parallel.init_with 3 (ref [100i64, 200i64, 300i64]) (\src i -> src[i] + i)
a[0] + b[0] + c[0] + empty.length + d[0] + temp[0]"#,
    );
    assert!(native_ir.contains("call i32 @tsuzuri_tz_parallel(ptr @tz.parallel.chunk."));
    assert!(!native_ir.contains("@tsuzuri_task_parallel"));
    assert!(wasm_ir.contains("call void @tsuzuri_task_parallel(ptr @tz.parallel.chunk."));
    assert!(!wasm_ir.contains("@tsuzuri_tz_scope_run"));

    // Runtime verification: 100 chunks reading a 25,600-byte local `[ubyte]` with halo window,
    // verifying 0 input-copy allocations (only output array + chunk outputs), deterministic match
    // with sequential computation, empty count, opaque callback, and negative-count trap.
    let prog = r#"def chunk_hash :: ref [ubyte] -> i64 -> i64
fn chunk_hash src chunk =
    let start = chunk * 256
    let halo = if start >= 32 then start - 32 else 0
    let mut h = 0x1234567i64
    for pos in halo ..< (start + 256) do
        h = (h * 33 + (src[pos] as i64)) % 1000000007
    h

def main :: unit -> i32 = \() ->
    let input = new [ubyte](25600, \i -> ((i * 7 + 13) % 251) as ubyte)
    let expected = new [i64](100, \c -> chunk_hash (ref input) c)

    let s0 = Alloc.snapshot ()
    let hashes = Parallel.init_with 100 (ref input) (\src c -> chunk_hash src c)
    let u0 = Alloc.since s0
    for c in 0 ..< 100 do
        assert (hashes[c] == expected[c])

    // Variable-length byte chunk output (like parallel DEFLATE chunks) without copying `input`.
    let s1 = Alloc.snapshot ()
    let chunks = Parallel.init_with 100 (ref input) (\src c -> {
        let len = (c % 7) + 1;
        let base = c * 256;
        new [ubyte](len, \j -> src[base + j])
    })
    let u1 = Alloc.since s1
    assert (chunks.length == 100)
    for c in 0 ..< 100 do
        assert (chunks[c].length == (c % 7) + 1)
        assert (chunks[c][0] == input[c * 256])

    let empty = Parallel.init_with 0 (ref input) (\src i -> src[i] as i64)
    assert (empty.length == 0)

    // u0.allocs == 1 (only the 100-element [i64] output array = 800 bytes, 0 input copies).
    // u1.allocs == 101 (1 outer [[ubyte]] array + 100 per-chunk [ubyte] outputs, 0 input copies).
    do! IO.puts ($"{u0.allocs}:{u0.bytes}:{u1.allocs}")
    0
"#;
    let dir = scratch_dir("init-with");
    let native_dir = dir.join("native");
    let domain_dir = dir.join("domain");
    let wasm_dir = dir.join("wasm");
    std::fs::create_dir_all(&native_dir).unwrap();
    std::fs::create_dir_all(&domain_dir).unwrap();
    std::fs::create_dir_all(&wasm_dir).unwrap();
    let main_tz = native_dir.join("Main.tz");
    std::fs::write(&main_tz, prog).unwrap();
    for opt in ["-O0", "-O3"] {
        for procs in ["1", "4"] {
            let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(["run", "--no-cache", "--allocator", "counting", opt])
                .arg(&main_tz)
                .env("TSUZURI_MAXPROCS", procs)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "init_with {opt} P={procs}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                "1:800:101",
                "init_with {opt} P={procs}"
            );
        }
    }

    // Domain.run (system allocator) catches negative-count trap and runs pure Parallel.init_with.
    let domain_tz = domain_dir.join("Main.tz");
    std::fs::write(
        &domain_tz,
        r#"def main :: unit -> i32 = \() ->
    let input = [10i64, 20i64, 30i64, 40i64]
    let ok = match Domain.run (\() -> {
        let out = Parallel.init_with 4 (ref input) (\s i -> s[i] + i);
        Array.sum (ref out)
    }) with
    | Result.Ok v -> v == 106
    | Result.Error _ -> false
    assert ok
    let trapped = match Domain.run (\() -> {
        let _ = Parallel.init_with (-1) (ref input) (\_ i -> i);
        0i64
    }) with
    | Result.Ok _ -> false
    | Result.Error _ -> true
    assert trapped
    0
"#,
    )
    .unwrap();
    let dom_out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["run", "--no-cache", "-O0"])
        .arg(&domain_tz)
        .output()
        .unwrap();
    assert!(
        dom_out.status.success(),
        "init_with domain\n{}",
        String::from_utf8_lossy(&dom_out.stderr)
    );

    // Standalone WASM (zero host imports) at -O0 and -O3.
    let wasm_src = r#"export def run_init_with :: i64 -> i64
fn run_init_with count =
    let input = new [ubyte](400, \i -> ((i * 5 + 3) % 251) as ubyte)
    let parts = Parallel.init_with count (ref input) (\src i -> (src[i * 4] as i64) + (src[i * 4 + 3] as i64) + i)
    Array.sum (ref parts)
"#;
    let wasm_tz = wasm_dir.join("Main.tz");
    std::fs::write(&wasm_tz, wasm_src).unwrap();
    let expected_100: i64 = (0..100)
        .map(|i| ((i * 4 * 5 + 3) % 251) + (((i * 4 + 3) * 5 + 3) % 251) + i)
        .sum();
    for opt in ["-O0", "-O3"] {
        let wasm_out = dir.join(format!("init_with_{}.wasm", &opt[1..]));
        let build = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "--no-cache", "--target", "wasm32", opt, "-o"])
            .arg(&wasm_out)
            .arg(&wasm_tz)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm build {opt}\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let check_js = format!(
            "const fs = require('node:fs');\
             const bytes = fs.readFileSync({});\
             const mod = new WebAssembly.Module(bytes);\
             if (WebAssembly.Module.imports(mod).length !== 0) throw new Error('unexpected imports');\
             const inst = new WebAssembly.Instance(mod, {{}});\
             const r0 = inst.exports.tz_run_init_with(0n);\
             const r100 = inst.exports.tz_run_init_with(100n);\
             if (r0 !== 0n || r100 !== {}n) throw new Error(`bad result ${{r0}} ${{r100}}`);",
            serde_json::to_string(wasm_out.to_str().unwrap()).unwrap(),
            expected_100
        );
        let run = std::process::Command::new("node")
            .args(["-e", &check_js])
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "wasm run {opt}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// F22: `Parallel.init_with_worker` lazily initializes at most `min(count, worker_count)`
/// non-`Copy` worker states with user `Drop`, reuses them lock-free across `count = 1,000` tasks,
/// drops every created worker exactly once, and works on native + standalone WASM at `-O0`/`-O3`.
#[test]
fn parallel_init_with_worker_reuses_and_drops_worker_state() {
    let scratch_src = r#"record Scratch {
    buf: [i64],
    log: Vec<i64>,
    drops: Arc<Atomic<i64>>,
}
instance Drop<Scratch> {
    fn drop s =
        let _ = Atomic.fetch_add (Arc.get (ref s.drops)) 1
        ()
}
let drops = Arc.new (Atomic.create 0i64)
let d = Arc.share (ref drops)
let input = [1i64, 2i64, 3i64, 4i64]
let out = Parallel.init_with_worker 4 (ref input) (\() -> Scratch { buf: [0i64, 0i64], log: Vec.empty(), drops: Arc.share (ref d) }) (\src w i -> {
    Array.write 0 (src[i] * 2) (ref mut w.buf);
    Vec.push_mut i (ref mut w.log);
    w.buf[0]
})
out[0] + Atomic.load (Arc.get (ref drops))"#;
    let module = analyze_with_edition(scratch_src, Edition::E2027)
        .unwrap_or_else(|e| panic!("{scratch_src}\n{}: {}", e.code, e.message));
    let [native_ir, wasm_ir] = [false, true].map(|wasm| {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        assert!(llvm::duplicate_declarations(&ir).is_empty());
        ir
    });
    assert!(native_ir.contains("call i32 @tsuzuri_tz_parallel_worker(ptr @tz.parallel.chunk."));
    assert!(!native_ir.contains("@tsuzuri_task_parallel_worker"));
    assert!(wasm_ir.contains("call void @tsuzuri_task_parallel_worker(ptr @tz.parallel.chunk."));
    assert!(!wasm_ir.contains("@tsuzuri_tz_parallel_worker"));

    // Runtime execution: count = 1,000, non-Copy user Drop worker state, Atomic creation/drop
    // counters, opaque closures, count = 0, count = 1, Domain.run trap boundary, nested call, and
    // leak-free counting allocator verification.
    let prog = r#"record Compressor {
    buf: [i64],
    seen: Vec<i64>,
    uses: i64,
    drops: Arc<Atomic<i64>>,
}

instance Drop<Compressor> {
    fn drop c =
        let _ = Atomic.fetch_add (Arc.get (ref c.drops)) 1
        ()
}

def main :: unit -> i32 = \() ->
    let input = new [ubyte](4000, \i -> ((i * 11 + 5) % 251) as ubyte)
    let created = Arc.new (Atomic.create 0i64)
    let dropped = Arc.new (Atomic.create 0i64)
    let max_p = Routine.max_procs ()

    // 1. count = 1,000 with direct callbacks: 1 <= K <= max_p and drops == K.
    let c1 = Arc.share (ref created)
    let d1 = Arc.share (ref dropped)
    let mk1 = \() -> {
        let _ = Atomic.fetch_add (Arc.get (ref c1)) 1;
        Compressor { buf: new [i64](4, \_ -> 0), seen: Vec.with_cap 8, uses: 0, drops: Arc.share (ref d1) }
    }
    let res = Parallel.init_with_worker 1000 (ref input) mk1 (\src w i -> {
        let base = i * 4;
        Array.write 0 (src[base] as i64) (ref mut w.buf);
        Array.write 1 (src[base + 1] as i64) (ref mut w.buf);
        Array.write 2 (src[base + 2] as i64) (ref mut w.buf);
        Array.write 3 (src[base + 3] as i64) (ref mut w.buf);
        Vec.push_mut i (ref mut w.seen);
        w.uses = w.uses + 1;
        w.buf[0] + w.buf[1] * 2 + w.buf[2] * 3 + w.buf[3] * 4 + i
    })
    let k1 = Atomic.load (Arc.get (ref created))
    let dr1 = Atomic.load (Arc.get (ref dropped))
    assert (k1 >= 1 && k1 <= max_p)
    assert (dr1 == k1)
    assert (res.length == 1000)
    for i in 0 ..< 1000 do
        let base = i * 4
        let exp = (input[base] as i64) + (input[base + 1] as i64) * 2 + (input[base + 2] as i64) * 3 + (input[base + 3] as i64) * 4 + i
        assert (res[i] == exp)

    // 2. count = 0: make_worker and Drop run 0 times.
    let c0 = Arc.new (Atomic.create 0i64)
    let d0 = Arc.new (Atomic.create 0i64)
    let c0s = Arc.share (ref c0)
    let d0s = Arc.share (ref d0)
    let mk0 = \() -> {
        let _ = Atomic.fetch_add (Arc.get (ref c0s)) 1;
        Compressor { buf: [0i64], seen: Vec.empty(), uses: 0, drops: Arc.share (ref d0s) }
    }
    let empty = Parallel.init_with_worker 0 (ref input) mk0 (\_ _ i -> i)
    assert (empty.length == 0)
    assert (Atomic.load (Arc.get (ref c0)) == 0)
    assert (Atomic.load (Arc.get (ref d0)) == 0)

    // 3. Opaque closures (snapshot path) + mutating worker state.
    let co = Arc.new (Atomic.create 0i64)
    let do_ = Arc.new (Atomic.create 0i64)
    let cos = Arc.share (ref co)
    let dos = Arc.share (ref do_)
    let mk_opaque: unit -> Compressor = if max_p > 0 then (\() -> {
        let _ = Atomic.fetch_add (Arc.get (ref cos)) 1;
        Compressor { buf: [0i64], seen: Vec.empty(), uses: 10, drops: Arc.share (ref dos) }
    }) else (\() -> Compressor { buf: [0i64], seen: Vec.empty(), uses: 20, drops: Arc.share (ref dos) })
    let st_opaque: ref [ubyte] -> ref mut Compressor -> i64 -> i64 = if max_p > 0 then (\src w i -> (src[i] as i64) + i + (if w.uses >= 10 then 1 else 0)) else (\src _w i -> src[i] as i64)
    let op_res = Parallel.init_with_worker 64 (ref input) mk_opaque st_opaque
    let ko = Atomic.load (Arc.get (ref co))
    let dro = Atomic.load (Arc.get (ref do_))
    assert (ko >= 1 && ko <= max_p)
    assert (dro == ko)
    for i in 0 ..< 64 do
        assert (op_res[i] == (input[i] as i64) + i + 1)

    // 4. Nested Parallel.init_with_worker.
    let cn = Arc.new (Atomic.create 0i64)
    let dn = Arc.new (Atomic.create 0i64)
    let cns = Arc.share (ref cn)
    let dns = Arc.share (ref dn)
    let mkn = \() -> {
        let _ = Atomic.fetch_add (Arc.get (ref cns)) 1;
        Compressor { buf: [0i64], seen: Vec.empty(), uses: 0, drops: Arc.share (ref dns) }
    }
    let nested = Parallel.init_with_worker 8 (ref input) mkn (\src _w outer -> {
        let inner = Parallel.init_with_worker 4 src (\() -> 0i64) (\s iw j -> {
            deref iw = (s[outer * 4 + j] as i64) + j;
            deref iw
        });
        Array.sum (ref inner)
    })
    assert (nested.length == 8)
    assert (Atomic.load (Arc.get (ref cn)) == Atomic.load (Arc.get (ref dn)))
    assert (Atomic.load (Arc.get (ref cn)) >= 1 && Atomic.load (Arc.get (ref cn)) <= max_p)

    // 5. Counting allocator verifies live == 0 after Parallel.init_with_worker completes.
    let s_live = Alloc.snapshot ()
    let _ = {
        let lres = Parallel.init_with_worker 128 (ref input) (\() -> new [i64](16, \_ -> 0)) (\src w i -> {
            Array.write 0 (src[i] as i64) (ref mut (deref w));
            (deref w)[0]
        });
        assert (lres.length == 128);
        0i64
    }
    let u_live = Alloc.since s_live
    let leaked = u_live.allocs - u_live.frees
    assert (leaked == 0)

    do! IO.puts ($"{k1 == dr1}:{k1 <= max_p}:{nested[0] > 0}:{leaked}")
    0
"#;
    let dir = scratch_dir("init-with-worker");
    let native_dir = dir.join("native");
    let neg_dir = dir.join("neg");
    let wasm_dir = dir.join("wasm");
    std::fs::create_dir_all(&native_dir).unwrap();
    std::fs::create_dir_all(&neg_dir).unwrap();
    std::fs::create_dir_all(&wasm_dir).unwrap();
    let main_tz = native_dir.join("Main.tz");
    std::fs::write(&main_tz, prog).unwrap();
    for opt in ["-O0", "-O3"] {
        for procs in ["1", "4"] {
            let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(["run", "--no-cache", "--allocator", "counting", opt])
                .arg(&main_tz)
                .env("TSUZURI_MAXPROCS", procs)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "init_with_worker {opt} P={procs}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                "true:true:true:0",
                "init_with_worker {opt} P={procs}"
            );
        }
    }

    // Negative count traps at runtime (matching Parallel.init).
    let neg_tz = neg_dir.join("Main.tz");
    std::fs::write(
        &neg_tz,
        r#"def main :: unit -> i32 = \() ->
    let input = [1i64, 2i64]
    let _ = Parallel.init_with_worker (-5) (ref input) (\() -> 0i64) (\_ _ i -> i)
    0
"#,
    )
    .unwrap();
    let neg_out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["run", "--no-cache", "-O0"])
        .arg(&neg_tz)
        .output()
        .unwrap();
    assert!(
        !neg_out.status.success(),
        "negative count must trap, got success"
    );

    // Standalone WASM (zero host imports, single worker reused across all 1,000 tasks) at -O0/-O3.
    let wasm_src = r#"record Worker {
    buf: [i64],
    log: Vec<i64>,
    drops: Arc<Atomic<i64>>,
}
instance Drop<Worker> {
    fn drop w =
        let _ = Atomic.fetch_add (Arc.get (ref w.drops)) 1
        ()
}
export def run_worker :: i64 -> i64
fn run_worker count =
    let input = new [ubyte](4000, \i -> ((i * 3 + 7) % 251) as ubyte)
    let created = Arc.new (Atomic.create 0i64)
    let dropped = Arc.new (Atomic.create 0i64)
    let c = Arc.share (ref created)
    let d = Arc.share (ref dropped)
    let mk = \() -> {
        let _ = Atomic.fetch_add (Arc.get (ref c)) 1;
        Worker { buf: [0i64], log: Vec.empty(), drops: Arc.share (ref d) }
    }
    let out = Parallel.init_with_worker count (ref input) mk (\src w i -> {
        Array.write 0 ((src[i] as i64) + i) (ref mut w.buf);
        Vec.push_mut i (ref mut w.log);
        w.buf[0]
    })
    let k = Atomic.load (Arc.get (ref created))
    let dr = Atomic.load (Arc.get (ref dropped))
    let total = Array.sum (ref out)
    k * 10000000000 + dr * 100000000 + total
"#;
    let wasm_tz = wasm_dir.join("Main.tz");
    std::fs::write(&wasm_tz, wasm_src).unwrap();
    let expected_sum_1000: i64 = (0..1000).map(|i| ((i * 3 + 7) % 251) + i).sum();
    let expected_1000 = 10_000_000_000i64 + 100_000_000i64 + expected_sum_1000;
    for opt in ["-O0", "-O3"] {
        let wasm_out = dir.join(format!("worker_{}.wasm", &opt[1..]));
        let build = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "--no-cache", "--target", "wasm32", opt, "-o"])
            .arg(&wasm_out)
            .arg(&wasm_tz)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm worker build {opt}\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let check_js = format!(
            "const fs = require('node:fs');\
             const bytes = fs.readFileSync({});\
             const mod = new WebAssembly.Module(bytes);\
             if (WebAssembly.Module.imports(mod).length !== 0) throw new Error('unexpected imports');\
             const inst = new WebAssembly.Instance(mod, {{}});\
             const r0 = inst.exports.tz_run_worker(0n);\
             const r1000 = inst.exports.tz_run_worker(1000n);\
             if (r0 !== 0n || r1000 !== {}n) throw new Error(`bad result ${{r0}} ${{r1000}}`);",
            serde_json::to_string(wasm_out.to_str().unwrap()).unwrap(),
            expected_1000
        );
        let run = std::process::Command::new("node")
            .args(["-e", &check_js])
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "wasm worker run {opt}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// GA25: a top-level console program returning a scalar value in a module that uses `Parallel.*`
/// or has an unused spawning/parallel `def` must not crash with SIGBUS on Apple clang 21 at
/// `-O1`/`-O3` (its `@main` display `alloca`s stay at the top of `entry:`).
#[test]
fn top_level_value_with_parallel_or_unused_concurrency_runs_at_o0_o1_o3() {
    let cases = [
        (
            "intro",
            "let totals = Parallel.init 3 (\\index -> (index + 1) * 7)\nArray.sum totals\n",
            "42",
        ),
        (
            "char",
            "let totals = Parallel.init 3 (\\index -> (index + 1) * 7)\nif Array.sum totals > 0 then 'y' else 'n'\n",
            "y",
        ),
        (
            "f64",
            "let totals = Parallel.init 3 (\\index -> ((index + 1) * 7) as f64)\nArray.sum totals\n",
            "42",
        ),
        (
            "parallel_map",
            "let doubled = Parallel.map (\\x -> x * 2) (ref [1, 2, 3])\nArray.sum (ref doubled)\n",
            "12",
        ),
        (
            "p4",
            "def helper :: unit -> i64 = \\() ->\n    tzroutine { () }\n    0\n\nlet mut n = 27\nlet mut steps = 0\nwhile n != 1 do\n    n = if n % 2 == 0 then n / 2 else 3 * n + 1\n    steps = steps + 1\nsteps\n",
            "111",
        ),
        (
            "p6",
            "def helper :: unit -> i64 = \\() ->\n    let t = Parallel.init 3 (\\i -> i)\n    Array.sum t\n\nlet mut n = 27\nlet mut steps = 0\nwhile n != 1 do\n    n = if n % 2 == 0 then n / 2 else 3 * n + 1\n    steps = steps + 1\nsteps\n",
            "111",
        ),
    ];
    let dir = scratch_dir("ga25-top-level");
    for (name, source, expected) in cases {
        let case_dir = dir.join(name);
        std::fs::create_dir_all(&case_dir).unwrap();
        let main_tz = case_dir.join("Main.tz");
        std::fs::write(&main_tz, source).unwrap();
        for opt in ["-O0", "-O1", "-O3"] {
            let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(["run", "--no-cache", opt])
                .arg(&main_tz)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{name} {opt}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                expected,
                "{name} {opt}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// F22: borrow escape, non-Sync shared, non-Send worker/result, A31 in-place store escape,
/// thread-pinned calls, purity, and partial application are all rejected.
#[test]
fn parallel_init_with_and_worker_enforce_safety_boundaries() {
    // 1. Direct borrow escape from `shared` or `ref mut 'w` into result `'a`.
    for source in [
        "let x = 1i64\nParallel.init_with 4 (ref x) (\\s _ -> s)",
        "let x = 1i64\nParallel.init_with_worker 4 (ref x) (\\() -> 0i64) (\\s _ _ -> s)",
        "let x = 1i64\nParallel.init_with_worker 4 (ref x) (\\() -> 0i64) (\\_ w _ -> w)",
        "let x = 1i64\nParallel.init_with_worker 4 (ref x) (\\() -> 0i64) (\\_ w _ -> ref (deref w))",
        "record RefBox { r } { p: ref { r } i64 }\nlet x = 1i64\nParallel.init_with 4 (ref x) (\\s _ -> RefBox { p: s })",
        "record RefBox { r } { p: ref { r } i64 }\nlet x = 1i64\nParallel.init_with_worker 4 (ref x) (\\() -> 0i64) (\\_ w _ -> RefBox { p: ref (deref w) })",
    ] {
        f22_rejects(source, "E1013");
    }

    // 2. Closure borrow escape: returning a closure capturing `shared` or `worker`.
    for source in [
        "let xs = [1i64, 2i64]\nParallel.init_with 2 (ref xs) (\\s i -> \\k -> s[i + k])",
        "let xs = [1i64, 2i64]\nParallel.init_with_worker 2 (ref xs) (\\() -> [10i64, 20i64]) (\\s _ _ -> \\k -> s[k])",
        "let xs = [1i64, 2i64]\nParallel.init_with_worker 2 (ref xs) (\\() -> [10i64, 20i64]) (\\_ w _ -> { let r = ref (deref w); \\k -> r[k] })",
        "def hold_ref :: ref [i64] -> i64 -> i64 -> i64\nfn hold_ref s i k = s[i] + k\nlet xs = [1i64, 2i64]\nParallel.init_with 2 (ref xs) hold_ref",
        "def hold_worker :: ref [i64] -> ref mut i64 -> i64 -> i64 -> i64\nfn hold_worker _ w i k = deref w + i + k\nlet xs = [1i64, 2i64]\nParallel.init_with_worker 2 (ref xs) (\\() -> 0i64) hold_worker",
    ] {
        f22_rejects(source, "E1013");
    }
    f22_rejects(
        "let xs = [1i64, 2i64]\nParallel.init_with_worker 2 (ref xs) (\\() -> [10i64, 20i64]) (\\_ w _ -> \\k -> (deref w)[k])",
        "E1005",
    );

    // 3. A31 in-place store escape: storing a borrow of `worker` into a shared `Mutex` or into `worker` itself.
    for source in [
        r#"let cell = Mutex.create [\() -> 0i64]
let _ = Parallel.init_with_worker 2 (ref cell) (\() -> [10i64]) (\s w _ -> {
    let r = ref (deref w);
    Mutex.with_lock s (\slot -> Array.write 0 (\() -> r[0]) slot);
    0i64
})
0"#,
        r#"let x = 1i64
let _ = Parallel.init_with_worker 2 (ref x) (\() -> [\() -> 0i64]) (\_ w _ -> {
    let r = ref (deref w);
    Array.write 0 (\() -> r.length) (ref mut (deref w));
    0i64
})
0"#,
    ] {
        f22_rejects(source, "E1013");
    }

    // 4. Outer borrow captured by `body`, `make_worker`, or `step`.
    for source in [
        "let y = 5i64\nlet r = ref y\nlet s = 1i64\nParallel.init_with 2 (ref s) (\\_ i -> deref r + i)",
        "let y = 5i64\nlet r = ref y\nlet s = 1i64\nParallel.init_with_worker 2 (ref s) (\\() -> deref r) (\\_ w i -> deref w + i)",
        "let y = 5i64\nlet r = ref y\nlet s = 1i64\nParallel.init_with_worker 2 (ref s) (\\() -> 0i64) (\\_ w i -> deref r + deref w + i)",
    ] {
        f22_rejects(source, "E1013");
    }

    // 5. Non-`Sync` `shared` (`Rc`, `Owned.Function`, `ref mut`) and non-`Send` `'w` / `'a`.
    for source in [
        "let rc = Rc.new 1i64\nParallel.init_with 2 (ref rc) (\\_ i -> i)",
        "let rc = Rc.new 1i64\nParallel.init_with_worker 2 (ref rc) (\\() -> 0i64) (\\_ _ i -> i)",
        "let pending = Owned.function (\\() -> 1i64)\nParallel.init_with_worker 2 (ref pending) (\\() -> 0i64) (\\_ _ i -> i)",
        "let s = 1i64\nParallel.init_with 2 (ref s) (\\_ i -> Rc.new i)",
        "let s = 1i64\nParallel.init_with_worker 2 (ref s) (\\() -> Rc.new 1i64) (\\_ _ i -> i)",
        "let s = 1i64\nParallel.init_with_worker 2 (ref s) (\\() -> 0i64) (\\_ _ i -> Rc.new i)",
        "let s = 1i64\nlet y = 2i64\nParallel.init_with_worker 2 (ref s) (\\() -> ref y) (\\_ _ i -> i)",
    ] {
        f22_rejects(source, "E1013");
    }

    // 6. Unproven borrowed closure in `shared` is rejected with diagnostic naming the builtin.
    let prelude = "let rc = Rc.new 5i64\nlet r = ref rc\nlet f = \\x -> { let again = Rc.share r; deref (Rc.get (ref again)) + x }\n";
    let msg1 = f22_rejects(
        &format!("{prelude}Parallel.init_with 2 (ref f) (\\fn_ref i -> (deref fn_ref) i)"),
        "E1013",
    );
    assert!(msg1.contains("Parallel.init_with"), "{msg1}");
    let msg2 = f22_rejects(
        &format!(
            "{prelude}Parallel.init_with_worker 2 (ref f) (\\() -> 0i64) (\\fn_ref _ i -> (deref fn_ref) i)"
        ),
        "E1013",
    );
    assert!(msg2.contains("Parallel.init_with_worker"), "{msg2}");

    // 7. Thread-pinned `extern type local` is rejected in `body`, `make_worker`, and `step`.
    let pinned_prelude = "extern type local Handle\nextern \"h_use\" def use_h :: Handle -> i64\nextern \"h_mk\" def mk_h :: unit -> Handle\nlet s = 1i64\n";
    for source in [
        format!("{pinned_prelude}Parallel.init_with 2 (ref s) (\\_ _ -> use_h (mk_h ()))"),
        format!(
            "{pinned_prelude}Parallel.init_with_worker 2 (ref s) (\\() -> use_h (mk_h ())) (\\_ w i -> deref w + i)"
        ),
        format!(
            "{pinned_prelude}Parallel.init_with_worker 2 (ref s) (\\() -> 0i64) (\\_ _ _ -> use_h (mk_h ()))"
        ),
    ] {
        f22_rejects(&source, "E1013");
    }

    // 8. `pure def`: `Parallel.init_with` accepts pure bodies and rejects impure bodies;
    // `Parallel.init_with_worker` is never pure (`E1029`).
    f22_emits(
        r#"pure def par_init_with :: ref [i64] -> [i64]
fn par_init_with xs = Parallel.init_with xs.length xs (\s i -> s[i] * 2)
par_init_with [1, 2]"#,
    );
    f22_rejects(
        r#"pure def bad :: ref [i64] -> [i64]
fn bad xs = Parallel.init_with xs.length xs (\s i -> { Debug.print s; s[i] })
0"#,
        "E1029",
    );
    f22_rejects(
        r#"pure def bad_worker :: ref [i64] -> [i64]
fn bad_worker xs = Parallel.init_with_worker xs.length xs (\() -> 0i64) (\s w i -> { deref w = deref w + 1; s[i] + deref w })
0"#,
        "E1029",
    );

    // 9. Partial application and first-class function values are rejected (`E1013`).
    for source in [
        "let s = [1i64, 2i64]\nlet f: (ref [i64] -> i64 -> i64) -> [i64] = Parallel.init_with 2 (ref s)\n0",
        "let f: i64 -> ref [i64] -> (ref [i64] -> i64 -> i64) -> [i64] = Parallel.init_with\n0",
        "let s = [1i64, 2i64]\nlet f: (ref [i64] -> ref mut i64 -> i64 -> i64) -> [i64] = Parallel.init_with_worker 2 (ref s) (\\() -> 0i64)\n0",
        "let f: i64 -> ref [i64] -> (unit -> i64) -> (ref [i64] -> ref mut i64 -> i64 -> i64) -> [i64] = Parallel.init_with_worker\n0",
    ] {
        f22_rejects(source, "E1013");
    }
}

/// F22: F15 `--report parallel` reports `Parallel.init_with` purity while distinguishing
/// `Parallel.init_with_worker` (mutable per-worker state is not part of F15's pure sites).
#[test]
fn parallel_init_with_report_and_worker_distinction() {
    let dir = scratch_dir("report");
    let main_tz = dir.join("Main.tz");
    std::fs::write(
        &main_tz,
        r#"def main :: unit -> i32 = \() ->
    let xs = [1i64, 2i64, 3i64, 4i64]
    let a = Parallel.init_with 4 (ref xs) (\s i -> s[i] + i)
    let b = Parallel.init_with 4 (ref xs) (\s i -> { Debug.print i; s[i] })
    let c = Parallel.init_with_worker 4 (ref xs) (\() -> 0i64) (\s w i -> { deref w = deref w + 1; s[i] + deref w })
    assert (a[0] + b[0] + c[0] > 0)
    0
"#,
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .current_dir(&dir)
        .args(["check", "Main.tz", "--report", "parallel"])
        .env("TSUZURI_KG", "0")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("Parallel.init_with callback is pure (parallel_safe: true)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Parallel.init_with callback is not pure (parallel_safe: false)"),
        "{stdout}"
    );
    assert!(!stdout.contains("Parallel.init_with_worker"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn llvm_function_body<'a>(ir: &'a str, header_needle: &str) -> &'a str {
    let start = ir
        .find(header_needle)
        .unwrap_or_else(|| panic!("missing {header_needle} in IR:\n{ir}"));
    let rest = &ir[start..];
    let end = rest.find("\n}\n").expect("closing brace") + 3;
    &rest[..end]
}

/// PR42: `ParallelReduce` keeps `Copy` accumulators in SSA `phi` registers without `alloca` spills
/// (preserving strict IEEE-754 `fadd` without fast-math), pure callbacks emit a native `<= 512`
/// inline sequential cutoff matching sequential/WASM across `0, 1, 64, 511, 512, 513, 8193`, and
/// impure callbacks (`Atomic`, `Mutex`, `Channel`, `Debug`, user `Drop`) never emit the cutoff.
#[test]
fn pr42_ssa_reduce_and_inline_cutoff_boundaries_and_impure_scheduler() {
    let [pure_native, pure_wasm] = f22_emits(
        r#"export def sum_i64 :: ref [i64] -> i64
fn sum_i64 xs = Parallel.sum xs

export def sum_ubyte :: ref [ubyte] -> i64
fn sum_ubyte xs = (Parallel.sum xs) as i64

export def sum_f64 :: ref [f64] -> f64
fn sum_f64 xs = Parallel.sum xs

export def init_i64 :: i64 -> i64
fn init_i64 n = (Parallel.init n (\i -> i * 3 + 1)).length

export def map_i64 :: ref [i64] -> i64
fn map_i64 xs = (Parallel.map (\x -> x + 7) xs).length
"#,
    );
    for idx in 0..5 {
        let header = format!("define internal void @tz.parallel.chunk.{idx}(");
        let chunk_ir = llvm_function_body(&pure_native, &header);
        assert!(
            !chunk_ir.contains("alloca"),
            "chunk {idx} must not spill to alloca:\n{chunk_ir}"
        );
        if idx >= 2 {
            assert!(
                chunk_ir.lines().filter(|l| l.contains(" = phi ")).count() >= 2,
                "Copy ParallelReduce chunk {idx} must carry index and accumulator in SSA phi:\n{chunk_ir}"
            );
        }
        let wasm_chunk = llvm_function_body(&pure_wasm, &header);
        assert!(!wasm_chunk.contains("alloca"), "{wasm_chunk}");
    }
    assert!(
        pure_native.matches("icmp ule i64 ").any(|_| true) && pure_native.contains(", 512\n"),
        "native pure Parallel.* must emit <= 512 cutoff:\n{pure_native}"
    );
    let [gb19_native, _] = f22_emits(
        r#"pure def pure_inc :: i64 -> i64 = \x -> x + 1
pure def pure_add :: i64 -> i64 -> i64 = \a b -> a + b
pure def pure_len :: ref i64 -> i64 = \x -> deref x + 1

export def pure_init_i64 :: i64 -> i64
fn pure_init_i64 n = (Parallel.init n pure_inc).length

export def pure_map_i64 :: ref [i64] -> i64
fn pure_map_i64 xs = (Parallel.map pure_inc xs).length

export def pure_map_ref_i64 :: ref [i64] -> i64
fn pure_map_ref_i64 xs = (Parallel.map_ref pure_len xs).length

export def pure_reduce_i64 :: ref [i64] -> i64
fn pure_reduce_i64 xs = Parallel.reduce 0 pure_add xs

export def pure_local_map_i64 :: ref [i64] -> i64
fn pure_local_map_i64 xs =
    let f: pure (i64 -> i64) = \x -> x + 1
    (Parallel.map f xs).length
"#,
    );
    for fn_name in [
        "pure_init_i64",
        "pure_map_i64",
        "pure_map_ref_i64",
        "pure_reduce_i64",
        "pure_local_map_i64",
    ] {
        let body = llvm_function_body(&gb19_native, &format!("@tz.fn.Main.{fn_name}("));
        assert!(
            body.contains("icmp ule i64 ") && body.contains(", 512\n"),
            "{fn_name} must emit <= 512 cutoff:\n{body}"
        );
    }
    assert!(
        !pure_wasm.contains(", 512\n"),
        "WASM Parallel.* must preserve runtime entry without native cutoff:\n{pure_wasm}"
    );
    for forbidden in ["fadd fast", "fadd reassoc", "fadd contract", "fadd nsz"] {
        assert!(
            !pure_native.contains(forbidden) && !pure_wasm.contains(forbidden),
            "floating-point reduction must not enable {forbidden}"
        );
    }

    // S1: impure callbacks (Atomic, Mutex, Channel, Debug, user Drop, unknown fn) must NOT emit
    // the `<= 512` inline cutoff.
    let [impure_native, _] = {
        let source = r#"record Tracked { flag: Arc<Atomic<i64>> }
instance Drop<Tracked> {
    fn drop t =
        let _ = Atomic.fetch_add (Arc.get (ref t.flag)) 1
        ()
}
export def atomic_init :: i64 -> i64
fn atomic_init n =
    let hits = Arc.new (Atomic.create 0i64)
    let h = Arc.share (ref hits)
    let xs = Parallel.init n (\i -> Atomic.fetch_add (Arc.get (ref h)) (i + 1))
    Atomic.load (Arc.get (ref hits)) + xs.length

export def debug_map :: ref [i64] -> i64
fn debug_map xs = (Parallel.map (\x -> Debug.trace x) xs).length

export def mutex_reduce :: ref [i64] -> i64
fn mutex_reduce xs =
    let lock = Arc.new (Mutex.create 0i64)
    let l = Arc.share (ref lock)
    Parallel.reduce 0 (\a b -> {
        Mutex.with_lock (Arc.get (ref l)) (\v -> { deref v = deref v + 1 });
        a + b
    }) xs

export def drop_init :: i64 -> i64
fn drop_init n =
    let flag = Arc.new (Atomic.create 0i64)
    let f = Arc.share (ref flag)
    let xs = Parallel.init n (\i -> {
        let _t = Tracked { flag: Arc.share (ref f) };
        i
    })
    Atomic.load (Arc.get (ref flag)) + xs.length
"#;
        let module = analyze_with_edition(source, Edition::E2027)
            .unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
        let native = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
        assert_eq!(
            native,
            llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
        );
        assert!(llvm::duplicate_declarations(&native).is_empty());
        [native, String::new()]
    };
    assert!(
        !impure_native.contains(", 512"),
        "impure Parallel.* callbacks must never emit sequential cutoff:\n{impure_native}"
    );

    let dir = scratch_dir("pr42");
    let native_dir = dir.join("native");
    let sync_dir = dir.join("sync");
    let domain_dir = dir.join("domain");
    let wasm_dir = dir.join("wasm");
    for sub in [&native_dir, &sync_dir, &domain_dir, &wasm_dir] {
        std::fs::create_dir_all(sub).unwrap();
    }

    // Boundary sizes 0, 1, 64, 511, 512, 513, 8193 across init, map, map_ref, reduce, sum, fold,
    // wrapping integers, heap-owning Copy arrays (leak-checked via counting allocator), and IEEE-754
    // `-0.0` / `+0.0` / `NaN`.
    let boundary_prog = r#"def check_size :: own i64 -> own i64 -> unit
fn check_size n bias =
    let a = bias + 11
    let b = bias * 3 - 5
    let c = bias + 29
    let d = bias - 17
    let seq_init = new [i64](n, \i -> (i * a + b) - (c - d))
    let par_init = Parallel.init n (\i -> (i * a + b) - (c - d))
    assert (par_init.length == n)
    for i in 0 ..< n do
        assert (par_init[i] == seq_init[i])

    let seq_map = Array.map_owned (\x -> x * 5 - a + c) (ref seq_init)
    let par_map = Parallel.map (\x -> x * 5 - a + c) (ref seq_init)
    assert (par_map.length == n)
    for i in 0 ..< n do
        assert (par_map[i] == seq_map[i])

    let words = new [string](n, \i -> if i % 2 == 0 then "alpha" else "bravo_charlie")
    let par_lens = Parallel.map_ref (\w -> w.length) (ref words)
    let seq_lens = new [i64](n, \i -> words[i].length)
    assert (Parallel.sum (ref par_lens) == Array.sum (ref seq_lens))

    assert (Parallel.sum (ref seq_init) == Array.sum (ref seq_init))

    let bytes = new [i8](n, \i -> (if i % 4 == 0 then 120i8 else if i % 4 == 1 then 127i8 else if i % 4 == 2 then -128i8 else -55i8))
    assert (Parallel.sum (ref bytes) == Array.sum (ref bytes))

    let ubytes = new [ubyte](n, \i -> ((i * 73 + 251) % 256) as ubyte)
    assert (Parallel.sum (ref ubytes) == Array.sum (ref ubytes))

    let monoids = new [Monoids.Sum<i64>](n, \i -> Monoids.Sum { value: i * 2 - 7 })
    assert ((Parallel.fold (ref monoids)).value == (Array.fold_monoid (ref monoids)).value)

    // Non-commutative subtraction: verify <= 512 inline path matches single-chunk semantics.
    let small_vals = new [i64](n, \i -> (i % 13) - 6)
    let sub_res = Parallel.reduce 10 (\l r -> l - r) (ref small_vals)
    let expected_sub = if n == 0 then 10 else {
        let mut chunk_acc = 10i64;
        for i in 0 ..< n do
            chunk_acc = chunk_acc - small_vals[i];
        10 - chunk_acc
    }
    assert (n > 4096 || sub_res == expected_sub)

    // Heap-owning Copy `[i64]` accumulator: must not leak or double-drop on any branch.
    let snap = Alloc.snapshot ()
    let boxed_sum = {
        let rows = new [[i64]](n, \i -> [i + 1]);
        let folded = Parallel.reduce [3i64] (\l r -> [l[0] + r[0]]) (ref rows);
        folded[0]
    }
    let usage = Alloc.since snap
    assert (usage.allocs == usage.frees)
    let expected_tri = (n * (n + 1)) / 2
    let expected_boxed = if n == 0 then 3 else if n <= 4096 then 6 + expected_tri else 12 + expected_tri
    assert (boxed_sum == expected_boxed)

    // IEEE-754 `-0.0`, `+0.0`, and `NaN` preservation (S2).
    let neg_zeros = new [f64](n, \_ -> -0.0)
    let kept_neg_zero = Parallel.reduce (-0.0) (\l r -> l + r) (ref neg_zeros)
    assert (kept_neg_zero == 0.0 && 1.0 / kept_neg_zero < 0.0)
    let sum_pos_zero = Parallel.sum (ref neg_zeros)
    assert (sum_pos_zero == 0.0 && 1.0 / sum_pos_zero > 0.0)
    let _ = if n > 0 then {
        let nan_at = n / 2;
        let with_nan = new [f64](n, \i -> if i == nan_at then 0.0 / 0.0 else 1.5);
        let nan_sum = Parallel.sum (ref with_nan);
        assert (nan_sum != nan_sum);
        0
    } else 0
    ()

def main :: unit -> i32 = \() ->
    let sizes = [0i64, 1, 64, 511, 512, 513, 8193]
    for idx in 0 ..< sizes.length do
        check_size sizes[idx] (idx + 3)
    do! IO.puts "boundaries-ok"
    0
"#;
    let boundary_tz = native_dir.join("Main.tz");
    std::fs::write(&boundary_tz, boundary_prog).unwrap();
    for opt in ["-O0", "-O3"] {
        for procs in ["1", "4"] {
            let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(["run", "--no-cache", "--allocator", "counting", opt])
                .arg(&boundary_tz)
                .env("TSUZURI_MAXPROCS", procs)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "PR42 boundaries {opt} P={procs}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "boundaries-ok");
        }
    }

    // Runtime verification of S1: small impure callbacks (n = 0, 1, 16, 64) with Atomic, Mutex,
    // and unbuffered Channel rendezvous against a concurrent tzroutine complete without deadlock.
    let sync_prog = r#"def run_impure :: own i64 -> i64
fn run_impure n =
    let req: Arc<Channel<i64>> = Arc.new (Channel.make 0)
    let rep: Arc<Channel<i64>> = Arc.new (Channel.make 0)
    let req_worker = Arc.share (ref req)
    let rep_worker = Arc.share (ref rep)
    tzroutine {
        for _step in 0 ..< n do
            match Channel.recv (Arc.get (ref req_worker)) with
            | Maybe.Some v -> Channel.send (Arc.get (ref rep_worker)) (v + 100)
            | Maybe.None -> ()
    }
    let counter = Arc.new (Atomic.create 0i64)
    let c_init = Arc.share (ref counter)
    let req_cb = Arc.share (ref req)
    let rep_cb = Arc.share (ref rep)
    let built = Parallel.init n (\i -> {
        let _ = Atomic.fetch_add (Arc.get (ref c_init)) 1;
        Channel.send (Arc.get (ref req_cb)) i;
        match Channel.recv (Arc.get (ref rep_cb)) with
        | Maybe.Some v -> v
        | Maybe.None -> -1
    })
    let lock = Arc.new (Mutex.create 0i64)
    let l_red = Arc.share (ref lock)
    let reduced = Parallel.reduce 0 (\a b -> {
        Mutex.with_lock (Arc.get (ref l_red)) (\v -> { deref v = deref v + 1 });
        a + b
    }) (ref built)
    let hits = Atomic.load (Arc.get (ref counter))
    let calls = Mutex.with_lock (Arc.get (ref lock)) (\v -> deref v)
    assert (hits == n)
    assert (calls == (if n == 0 then 0 else n + 1))
    reduced

def main :: unit -> i32 = \() ->
    assert (run_impure 0 == 0)
    assert (run_impure 1 == 100)
    assert (run_impure 16 == 16 * 100 + (15 * 16) / 2)
    assert (run_impure 64 == 64 * 100 + (63 * 64) / 2)
    do! IO.puts "impure-sync-ok"
    0
"#;
    let sync_tz = sync_dir.join("Main.tz");
    std::fs::write(&sync_tz, sync_prog).unwrap();
    for opt in ["-O0", "-O3"] {
        for procs in ["1", "4"] {
            let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(["run", "--no-cache", opt])
                .arg(&sync_tz)
                .env("TSUZURI_MAXPROCS", procs)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "PR42 impure sync {opt} P={procs}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                "impure-sync-ok"
            );
        }
    }

    // Negative length on Parallel.init still traps cleanly inside Domain.run.
    let domain_tz = domain_dir.join("Main.tz");
    std::fs::write(
        &domain_tz,
        r#"def main :: unit -> i32 = \() ->
    let trapped = match Domain.run (\() -> (Parallel.init (-1) (\i -> i)).length) with
    | Result.Ok _ -> false
    | Result.Error _ -> true
    assert trapped
    0
"#,
    )
    .unwrap();
    let dom_out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["run", "--no-cache", "-O3"])
        .arg(&domain_tz)
        .output()
        .unwrap();
    assert!(
        dom_out.status.success(),
        "{}",
        String::from_utf8_lossy(&dom_out.stderr)
    );

    // Standalone WASM parity at -O0 and -O3 across 0, 1, 64, 511, 512, 513, 8193.
    let wasm_tz = wasm_dir.join("Main.tz");
    std::fs::write(
        &wasm_tz,
        r#"export def wasm_check :: i64 -> i64
fn wasm_check n =
    let xs = Parallel.init n (\i -> (i * 7) - 3)
    let ys = Parallel.map (\x -> x * 2 + 1) (ref xs)
    let sub = Parallel.reduce 10 (\l r -> l - r) (ref xs)
    let neg0 = new [f64](n, \_ -> -0.0)
    let z = Parallel.reduce (-0.0) (\l r -> l + r) (ref neg0)
    let sign_ok = if z == 0.0 && 1.0 / z < 0.0 then 1i64 else 0i64
    Parallel.sum (ref ys) + sub + sign_ok
"#,
    )
    .unwrap();
    let expected_for = |n: i64| -> i64 {
        let xs: Vec<i64> = (0..n).map(|i| i * 7 - 3).collect();
        let ys_sum: i64 = xs.iter().map(|x| x * 2 + 1).sum();
        let sub = if n == 0 {
            10
        } else if n <= 4096 {
            let chunk = xs.iter().fold(10i64, |acc, &x| acc - x);
            10 - chunk
        } else {
            let chunks = 3i64;
            let mut partials = Vec::new();
            for c in 0..chunks {
                let first = ((n / chunks) * c + ((n % chunks) * c) / chunks) as usize;
                let last = ((n / chunks) * (c + 1) + ((n % chunks) * (c + 1)) / chunks) as usize;
                partials.push(xs[first..last].iter().fold(10i64, |acc, &x| acc - x));
            }
            partials.into_iter().fold(10i64, |acc, p| acc - p)
        };
        ys_sum + sub + 1
    };
    let checks: Vec<String> = [0i64, 1, 64, 511, 512, 513, 8193]
        .into_iter()
        .map(|n| {
            format!(
                "if (inst.exports.tz_wasm_check({n}n) !== {}n) throw new Error('mismatch at {n}');",
                expected_for(n)
            )
        })
        .collect();
    for opt in ["-O0", "-O3"] {
        let wasm_out = dir.join(format!("pr42_{}.wasm", &opt[1..]));
        let build = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "--no-cache", "--target", "wasm32", opt, "-o"])
            .arg(&wasm_out)
            .arg(&wasm_tz)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm build {opt}\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let js = format!(
            "const fs = require('node:fs');\
             const mod = new WebAssembly.Module(fs.readFileSync({}));\
             if (WebAssembly.Module.imports(mod).length !== 0) throw new Error('imports');\
             const inst = new WebAssembly.Instance(mod, {{}});\
             {}",
            serde_json::to_string(wasm_out.to_str().unwrap()).unwrap(),
            checks.join("")
        );
        let run = std::process::Command::new("node")
            .args(["-e", &js])
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "wasm run {opt}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ga64_pipe_and_new_impure_parallel_callbacks_skip_cutoff() {
    let source = r#"def impure_fn :: i64 -> i64 = \x -> { Debug.print (ref x); x + 1 }

export def pipe_debug_map :: ref [i64] -> i64
fn pipe_debug_map xs = (Parallel.map (\x -> x |> Debug.trace) xs).length

export def pipe_impure_init :: i64 -> i64
fn pipe_impure_init n = (Parallel.init n (\i -> i |> impure_fn)).length

export def new_array_impure_init :: i64 -> i64
fn new_array_impure_init n = (Parallel.init n (\i -> (new [i64](1, \_ -> impure_fn i))[0])).length
"#;
    let module = analyze_with_edition(source, Edition::E2027)
        .unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
    let native = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    assert_eq!(
        native,
        llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
    );
    assert!(llvm::duplicate_declarations(&native).is_empty());
    assert!(
        !native.contains(", 512"),
        "impure Parallel.* callbacks via pipe/new must never emit sequential cutoff:\n{native}"
    );
}
