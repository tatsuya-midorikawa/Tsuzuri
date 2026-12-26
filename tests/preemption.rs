//! TZ10 Phase 1: the cooperative preemption checks of a native program that spawns tzroutines.
//! A check is the line `call void @tz.preempt.poll()` (src/llvm_preempt.rs): before the recursive
//! calls of a recursive function, and before the back edge of a loop that makes a heavy call (the
//! runtime, an extern, a recursive function), never in a loop whose calls are small functions,
//! lambdas or allocations. A program without `tzroutine` keeps its IR (S1), and a loop that
//! vectorizes without tzroutines still vectorizes with them (S2).
use std::process::Command;

use tsuzuri::{analyze, llvm};

const POLL: &str = "call void @tz.preempt.poll()";

fn emit(source: &str) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(
        ir,
        llvm::emit(&module, llvm::Entry::Library).unwrap(),
        "the IR is deterministic"
    );
    ir
}

/// The body of the function `symbol`, from its `define` line to its closing brace.
fn body<'a>(ir: &'a str, symbol: &str) -> &'a str {
    let header = ir
        .lines()
        .find(|line| line.starts_with("define ") && line.contains(&format!("{symbol}(")))
        .unwrap_or_else(|| panic!("no {symbol} in\n{ir}"));
    let start = ir.find(header).unwrap();
    let end = start + ir[start..].find("\n}\n").unwrap();
    &ir[start..end]
}

fn polls(ir: &str, symbol: &str) -> usize {
    body(ir, symbol).matches(POLL).count()
}

/// A spawning program: `go` starts a tzroutine that reaches the test kernels so TZ10's
/// within-function placement rules apply to them (PR36 scopes preemption checks to functions
/// conservatively reachable from `tzroutine` / `Routine.scope` / `Parallel.*` entries).
const SPAWN_KERNELS: &str = "export def go :: ref [i64] -> i64 -> i64
fn go xs n =
    tzroutine {
        let arr = Array.init n (\\i -> i)
        let _a = fibs n
        let _b = plain_sum (ref arr)
        let _c = sum_squares (ref arr)
        let _d = doubled_sum n
        let _e = folded (ref arr)
        let _f = yielding n
    }
    Array.len xs + n
";

const KERNELS: &str = "def square :: i64 -> i64
fn square x = x * x

def rec fib :: i64 -> i64
fn rec fib n = if n < 2 then n else fib (n - 1) + fib (n - 2)

export def fibs :: i64 -> i64
fn fibs n = fib n

export def plain_sum :: ref [i64] -> i64
fn plain_sum xs =
    let mut total = 0i64
    for x in xs do
        total = total + x
    total

export def sum_squares :: ref [i64] -> i64
fn sum_squares xs =
    let mut total = 0i64
    for x in xs do
        total = total + square x
    total

def doubled :: [i64] -> [i64]
fn doubled xs = Array.map (\\x -> x * 2) xs

export def doubled_sum :: i64 -> i64
fn doubled_sum n = Array.sum (ref (doubled (Array.init n (\\i -> i))))

export def folded :: ref [i64] -> i64
fn folded xs = Array.fold (\\acc x -> acc + x * 3) 0i64 xs

export def yielding :: i64 -> i64
fn yielding n =
    let mut i = 0i64
    while i < n do
        Routine.yield ()
        i = i + 1
    i
";

#[test]
fn a_program_without_tzroutines_has_no_check() {
    for source in [
        KERNELS.replace("        Routine.yield ()\n", ""),
        // A Channel without a spawn, and Parallel alone: no tzroutine waits for a P behind them.
        "export def channel :: i64 -> i64\nfn channel n =\n    let c: Channel<i64> = Channel.make 1\n    Channel.send c n\n    match Channel.recv c with\n        | Maybe.Some v -> v\n        | Maybe.None -> 0\n".to_owned(),
        "export def total :: i64 -> i64\nfn total n =\n    let values = Parallel.init 1000 (\\i -> i * n)\n    Parallel.sum (ref values)\n".to_owned(),
    ] {
        let ir = emit(&source);
        assert!(!ir.contains("tz.preempt") && !ir.contains("tsuzuri_tz_preempt"), "{source}\n{ir}");
    }
}

#[test]
fn checks_go_to_cycles_and_to_loops_that_call_and_never_to_leaves() {
    let ir = emit(&format!("{KERNELS}{SPAWN_KERNELS}"));
    // A recursive function checks before its recursive calls, not on the path of its base case.
    assert_eq!(polls(&ir, "@tz.fn.Main.fib"), 1);
    let fib = body(&ir, "@tz.fn.Main.fib");
    let site = fib.find(POLL).unwrap();
    assert!(
        fib[site..]
            .lines()
            .nth(1)
            .unwrap()
            .contains("call fastcc i64 @tz.fn.Main.fib("),
        "{fib}"
    );
    assert!(
        !fib[..fib
            .find("\nb0:\n")
            .or_else(|| fib.find("\nloop:\n"))
            .unwrap()]
            .contains(POLL),
        "{fib}"
    );
    // A loop that calls the runtime checks at its back edge; its function has no other check.
    assert_eq!(polls(&ir, "@tz.fn.Main.yielding"), 1);
    // A leaf and a call-free loop: none. A loop whose calls inline away (a small function, a lambda
    // that a loop calls through a constant closure): none in the loop.
    assert_eq!(polls(&ir, "@tz.fn.Main.square"), 0);
    assert_eq!(polls(&ir, "@tz.fn.Main.plain_sum"), 0);
    assert_eq!(polls(&ir, "@tz.fn.Main.sum_squares"), 0);
    assert_eq!(polls(&ir, "@tz.fn.Main.folded"), 0);
    // A function that calls the runtime once, outside any loop: none.
    assert_eq!(polls(&ir, "@tz.fn.Main.go"), 0);
    // The runtime's symbols, once.
    assert_eq!(
        ir.matches("@tsuzuri_tz_preempt_pending = external hidden global i32")
            .count(),
        1
    );
    assert_eq!(
        ir.matches("declare void @tsuzuri_tz_preempt_check(ptr) nounwind memory(argmem: readwrite, inaccessiblemem: readwrite)")
            .count(),
        1
    );
    assert!(ir.contains("call void @tsuzuri_tz_preempt_check(ptr @tsuzuri_tz_preempt_pending)"));
    assert_eq!(
        ir.matches("define internal void @tz.preempt.poll()")
            .count(),
        1
    );
    assert!(ir.contains("load atomic i32, ptr @tsuzuri_tz_preempt_pending monotonic"));
}

#[test]
fn an_extern_call_in_a_loop_is_checked() {
    let source = "extern def tick :: i64 -> i64\n\
         export def ticks :: i64 -> i64\nfn ticks n =\n    let mut total = 0i64\n    for i in 1 .. n do\n        total = total + tick i\n    total\n\
         export def go :: i64 -> i64\nfn go n =\n    tzroutine { let _ = ticks n }\n    n\n";
    let ir = emit(source);
    assert_eq!(
        polls(&ir, "@tz.fn.Main.ticks"),
        1,
        "{}",
        body(&ir, "@tz.fn.Main.ticks")
    );
    // TZ08 made the call blocking; no check is inside a blocking section, where the G has no P.
    let mut blocking = false;
    for line in ir.lines() {
        if line.contains("call void @tsuzuri_tz_blocking_enter()") {
            blocking = true;
        } else if line.contains("call void @tsuzuri_tz_blocking_exit()") {
            blocking = false;
        }
        assert!(!(blocking && line.contains(POLL)), "{ir}");
    }
    assert!(ir.contains("call void @tsuzuri_tz_blocking_exit()"));
}

#[test]
fn recursion_through_a_closure_is_checked() {
    let source = "def rec countdown :: i64 -> i64\nfn rec countdown n =\n    let step = \\k -> countdown k\n    if n == 0 then 0 else step (n - 1)\n\
         export def run :: i64 -> i64\nfn run n = countdown n\n\
         export def go :: i64 -> i64\nfn go n =\n    tzroutine { let _ = countdown n }\n    n\n";
    let ir = emit(source);
    assert!(
        polls(&ir, "@tz.fn.Main.countdown") >= 1,
        "{}",
        body(&ir, "@tz.fn.Main.countdown")
    );
}

#[test]
fn a_loop_that_only_allocates_is_not_checked() {
    let source = "export def built :: i64 -> i64\nfn built n =\n    let mut values: Vec<i64> = Vec.empty()\n    for i in 1 ..= n do\n        values = Vec.push (i * 2) values\n    Vec.len (ref values)\n\
         export def go :: i64 -> i64\nfn go n =\n    tzroutine { let _ = built n }\n    n\n";
    let ir = emit(source);
    assert_eq!(
        polls(&ir, "@tz.fn.Main.built"),
        0,
        "{}",
        body(&ir, "@tz.fn.Main.built")
    );
}

/// The functions of the optimized IR that hold a vector loop.
fn vectorized(ir: &str, name: &str) -> Vec<String> {
    let directory =
        std::env::temp_dir().join(format!("tsuzuri-preemption-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let input = directory.join("input.ll");
    let output = directory.join("output.ll");
    std::fs::write(&input, ir).unwrap();
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    let status = Command::new(clang)
        .args([
            "-O3",
            "-S",
            "-emit-llvm",
            "-Wno-override-module",
            "-x",
            "ir",
        ])
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .status()
        .expect("clang runs");
    assert!(status.success());
    let text = std::fs::read_to_string(&output).unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    let mut found = Vec::new();
    let mut function = String::new();
    for line in text.lines() {
        if line.starts_with("define ") {
            function = line
                .split('@')
                .nth(1)
                .unwrap()
                .split('(')
                .next()
                .unwrap()
                .to_owned();
        } else if line.starts_with("vector.body") && !found.contains(&function) {
            found.push(function.clone());
        }
    }
    found.sort();
    found
}

#[test]
fn a_loop_that_vectorizes_without_tzroutines_still_vectorizes_with_them() {
    let plain_go = "export def go :: ref [i64] -> i64 -> i64
fn go xs n =
    let arr = Array.init n (\\i -> i)
    let _a = fibs n
    let _b = plain_sum (ref arr)
    let _c = sum_squares (ref arr)
    let _d = doubled_sum n
    let _e = folded (ref arr)
    let _f = yielding n
    Array.len xs + n
";
    let plain = emit(&format!("{KERNELS}{plain_go}"));
    let spawning = emit(&format!("{KERNELS}{SPAWN_KERNELS}"));
    let without = vectorized(&plain, "plain");
    let with = vectorized(&spawning, "spawning");
    assert!(!without.is_empty(), "no vector loop at all");
    for name in &without {
        assert!(
            with.contains(name),
            "{name} lost its vector loop: {without:?} -> {with:?}"
        );
    }
}

#[test]
fn pr36_scopes_preemption_checks_to_tzroutine_reachable_functions() {
    let source = r#"
class Runner<'a> {
    def run :: ref 'a -> i64 -> i64
}

def rec pure_fib :: i64 -> i64
fn rec pure_fib n = if n < 2 then n else pure_fib (n - 1) + pure_fib (n - 2)

def rec pure_countdown :: i64 -> i64
fn rec pure_countdown n =
    let step = \k -> pure_countdown k
    if n == 0 then 0 else step (n - 1)

export def pure_calc :: i64 -> i64
fn pure_calc n = pure_fib n + pure_countdown n

export def pure_yielding :: i64 -> i64
fn pure_yielding n =
    let mut i = 0i64
    while i < n do
        Routine.yield ()
        i = i + 1
    i

def rec direct_fib :: i64 -> i64
fn rec direct_fib n = if n < 2 then n else direct_fib (n - 1) + direct_fib (n - 2)

def rec closure_fib :: i64 -> i64
fn rec closure_fib n = if n < 2 then n else closure_fib (n - 1) + closure_fib (n - 2)

def rec dyn_fib :: i64 -> i64
fn rec dyn_fib n = if n < 2 then n else dyn_fib (n - 1) + dyn_fib (n - 2)

def rec scope_fib :: i64 -> i64
fn rec scope_fib n = if n < 2 then n else scope_fib (n - 1) + scope_fib (n - 2)

def rec drop_fib :: i64 -> i64
fn rec drop_fib n = if n < 2 then n else drop_fib (n - 1) + drop_fib (n - 2)

record DynWorker { bias: i64 }
instance Runner<DynWorker> {
    fn run w n = dyn_fib (n + w.bias)
}

record DropGuard { n: i64 }
instance Drop<DropGuard> {
    fn drop g =
        let _ = drop_fib g.n
        ()
}

def invoke_fn :: (i64 -> i64) -> i64 -> i64
fn invoke_fn f n = f n

def run_dyn :: ref (dyn (Runner, Send)) -> i64 -> i64
fn run_dyn r n = Runner.run r n

export def spawn_all :: i64 -> i64
fn spawn_all n =
    let work: Owned.Function<i64, i64> = Owned.function (\k -> invoke_fn closure_fib k)
    let dyn_ch: Channel<dyn (Runner, Send)> = Channel.make 1
    let dyn_rx = Channel.share dyn_ch
    Channel.send dyn_ch (Dyn.of (DynWorker { bias: 0 }))
    let drop_item = DropGuard { n: n }
    tzroutine {
        let _a = direct_fib n
        let _b = Owned.call (ref work) n
        match Channel.recv dyn_rx with
        | Maybe.Some r ->
            let _c = run_dyn (ref r) n
            ()
        | Maybe.None -> ()
        Owned.drop drop_item
    }
    let scoped = Routine.scope (ref n) 2 (\shared idx -> scope_fib (deref shared + idx))
    scoped[0] + scoped[1]
"#;
    let ir = emit(source);
    // Unreachable pure recursive / loop functions get NO preemption checks and NO scope boundaries.
    assert_eq!(
        polls(&ir, "@tz.fn.Main.pure_fib"),
        0,
        "{}",
        body(&ir, "@tz.fn.Main.pure_fib")
    );
    assert_eq!(
        polls(&ir, "@tz.fn.Main.pure_countdown"),
        0,
        "{}",
        body(&ir, "@tz.fn.Main.pure_countdown")
    );
    assert_eq!(
        polls(&ir, "@tz.fn.Main.pure_yielding"),
        0,
        "{}",
        body(&ir, "@tz.fn.Main.pure_yielding")
    );
    assert!(
        !body(&ir, "@tz_pure_calc").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_pure_calc")
    );
    assert!(
        !body(&ir, "@tz_pure_yielding").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_pure_yielding")
    );
    // Reachable via direct call, closure/Owned.Function, dyn dispatch, Routine.scope, and Drop:
    // all retain `@tz.preempt.poll()`.
    for sym in [
        "@tz.fn.Main.direct_fib",
        "@tz.fn.Main.closure_fib",
        "@tz.fn.Main.dyn_fib",
        "@tz.fn.Main.scope_fib",
        "@tz.fn.Main.drop_fib",
    ] {
        assert!(polls(&ir, sym) >= 1, "{sym}\n{}", body(&ir, sym));
    }
    assert!(
        body(&ir, "@tz_spawn_all").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_spawn_all")
    );
}

#[test]
fn pr36_split_codegen_invalidates_unit_cache_when_reachability_changes() {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    // 1. Unit-level verification: editing another module (`Hook.tz` / `Main.tz`) alters
    //    reachability of unchanged `Worker.tz` / `Api.tz` while leaving unrelated `Pure.tz`
    //    byte-for-byte identical (both `unit.text` and `unit.reachability`).
    let worker_src = "def rec spin_fib :: i64 -> i64\nfn rec spin_fib n = if n < 2 then n else spin_fib (n - 1) + spin_fib (n - 2)\n";
    let pure_src = "def rec pure_only :: i64 -> i64\nfn rec pure_only n = if n < 2 then n else pure_only (n - 1) + pure_only (n - 2)\nexport def pure_api :: i64 -> i64\nfn pure_api n = pure_only n\n";
    let api_src = "export def api_call :: i64 -> i64\nfn api_call n = Hook.step n\n";

    let hook_plain = "def step :: i64 -> i64\nfn step n = n + 1\n";
    let hook_spawns = "def step :: i64 -> i64\nfn step n =\n    tzroutine { () }\n    n + 1\n";

    let main_v1 = "export def boot :: i64 -> i64\nfn boot n =\n    tzroutine { () }\n    Worker.spin_fib n + Api.api_call n\n";
    let main_v2 = "export def boot :: i64 -> i64\nfn boot n =\n    tzroutine { let _ = Worker.spin_fib n }\n    Api.api_call n\n";

    let emit_all_units = |hook: &str, main: &str| {
        let module = tsuzuri::analyze_modules(&[
            ("Worker.tz", worker_src),
            ("Pure.tz", pure_src),
            ("Hook.tz", hook),
            ("Api.tz", api_src),
            ("Main.tz", main),
        ])
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        llvm::emit_units(
            &module,
            llvm::EmitOptions {
                entry: llvm::Entry::Library,
                wasm: false,
                wasm_simd128: false,
                debug_output: false,
                runtime_objects: false,
                allocator: llvm::Allocator::System,
                f16: llvm::F16Path::Soft,
            },
            &["Worker", "Pure", "Hook", "Api", "Main"],
            llvm::split::SplitOptions::default(),
            true,
        )
        .unwrap()
        .expect("split succeeds")
    };

    let units_v1 = emit_all_units(hook_plain, main_v1);
    let units_v2 = emit_all_units(hook_spawns, main_v2);

    let find_unit = |units: &[llvm::split::Unit], name: &str| {
        units
            .iter()
            .find(|u| u.name == name)
            .unwrap_or_else(|| panic!("missing unit {name}"))
            .clone()
    };

    let worker_v1 = find_unit(&units_v1, "m.Worker");
    let worker_v2 = find_unit(&units_v2, "m.Worker");
    assert!(
        !worker_v1.text.contains(POLL)
            && !worker_v1
                .reachability
                .iter()
                .any(|(sym, bits)| sym == "tz.fn.Worker.spin_fib"
                    && (bits & llvm::split::REACH_PREEMPT) != 0),
        "v1 Worker should not have preemption instrumentation: {:?}\n{}",
        worker_v1.reachability,
        worker_v1.text
    );
    assert!(
        worker_v2.text.contains(POLL)
            && worker_v2
                .reachability
                .iter()
                .any(|(sym, bits)| sym == "tz.fn.Worker.spin_fib"
                    && (bits & llvm::split::REACH_PREEMPT) != 0),
        "v2 Worker must invalidate and gain preemption instrumentation: {:?}\n{}",
        worker_v2.reachability,
        worker_v2.text
    );
    assert_ne!(worker_v1.text, worker_v2.text);
    assert_ne!(worker_v1.reachability, worker_v2.reachability);

    // Export wrapper `tz_api_call` (unchanged `Api.tz`) gains scope boundary when `Hook.tz` spawns.
    let api_wrap_v1 = units_v1
        .iter()
        .find(|u| u.text.contains("define i64 @tz_api_call("))
        .unwrap();
    let api_wrap_v2 = units_v2
        .iter()
        .find(|u| u.text.contains("define i64 @tz_api_call("))
        .unwrap();
    assert!(
        !api_wrap_v1
            .reachability
            .iter()
            .any(|(sym, bits)| sym == "tz_api_call"
                && (bits & llvm::split::REACH_SCOPE_BOUNDARY) != 0),
        "{:?}",
        api_wrap_v1.reachability
    );
    assert!(
        api_wrap_v2
            .reachability
            .iter()
            .any(|(sym, bits)| sym == "tz_api_call"
                && (bits & llvm::split::REACH_SCOPE_BOUNDARY) != 0),
        "{:?}",
        api_wrap_v2.reachability
    );
    assert_ne!(api_wrap_v1.text, api_wrap_v2.text);

    // Unrelated `Pure.tz` remains completely untouched (cache hit preserved).
    let pure_v1 = find_unit(&units_v1, "m.Pure");
    let pure_v2 = find_unit(&units_v2, "m.Pure");
    assert_eq!(pure_v1.text, pure_v2.text);
    assert_eq!(pure_v1.reachability, pure_v2.reachability);
    assert!(pure_v1.reachability.is_empty());

    // 2. End-to-end `TSUZURI_CODEGEN_UNITS=split` rebuild sharing `TSUZURI_CACHE_DIR` with
    //    `TSUZURI_MAXPROCS=1` cooperative preemption verification (Stop Conditions S2 & S3).
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-pr36-split-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let project = root.join("project");
    let cache = root.join("cache");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&cache).unwrap();

    fs::write(project.join("Worker.tz"), worker_src).unwrap();
    // Build 1: `Worker.spin_fib` runs ONLY on the main thread (not reachable from tzroutine).
    let exe_main_v1 = "def main :: unit -> i32\nfn main _ =\n    tzroutine { () }\n    let v = Worker.spin_fib 15\n    do! IO.puts $\"v1={v}\"\n    0\n";
    fs::write(project.join("Main.tz"), exe_main_v1).unwrap();

    let compiler = env!("CARGO_BIN_EXE_tsuzuri");
    let exe_v1 = root.join(format!("v1{}", std::env::consts::EXE_SUFFIX));
    let b1 = Command::new(compiler)
        .args(["build", "-O0"])
        .arg(&project)
        .arg("-o")
        .arg(&exe_v1)
        .env("TSUZURI_CODEGEN_UNITS", "split")
        .env("TSUZURI_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert!(
        b1.status.success(),
        "split v1 build failed:\n{}",
        String::from_utf8_lossy(&b1.stderr)
    );
    let r1 = Command::new(&exe_v1).output().unwrap();
    assert!(r1.status.success());
    assert_eq!(String::from_utf8_lossy(&r1.stdout).trim(), "v1=610");

    // Build 2: ONLY edit `Main.tz` (leave `Worker.tz` completely untouched!). Now `Worker.spin_fib`
    // runs in a busy `tzroutine` alongside a Ticker `tzroutine` on `TSUZURI_MAXPROCS=1`. If the
    // stale uninstrumented `m.Worker` object from Build 1 were reused, Windows (cooperative Phase
    // 1 only) would starve the ticker and never finish.
    let exe_main_v2 = r#"
def main :: unit -> i32
fn main _ =
    let stop = Arc.new (Atomic.create 0i64)
    let ticks = Arc.new (Atomic.create 0i64)
    let done = Arc.new (Atomic.create 0i64)
    let busy_stop = Arc.share (ref stop)
    let busy_done = Arc.share (ref done)
    tzroutine {
        let mut total = Worker.spin_fib 24
        while Atomic.load (Arc.get (ref busy_stop)) == 0i64 do
            total = total + Worker.spin_fib 24
        Atomic.store (Arc.get (ref busy_done)) total
    }
    let tick_stop = Arc.share (ref stop)
    let tick_count = Arc.share (ref ticks)
    tzroutine {
        let ticker = Ticker.create (5 * Time.millisecond())
        let ch = Ticker.channel ticker
        for _ in 1 ..= 10 do
            match Channel.recv ch with
            | Maybe.Some _ ->
                let _ = Atomic.fetch_add (Arc.get (ref tick_count)) 1i64
            | Maybe.None -> ()
        Ticker.stop ticker
        Atomic.store (Arc.get (ref tick_stop)) 1i64
    }
    while Atomic.load (Arc.get (ref done)) == 0i64 do
        Routine.yield ()
    do! IO.puts $"ticks={Atomic.load (Arc.get (ref ticks))} ok={Atomic.load (Arc.get (ref done)) > 0}"
    0
"#;
    fs::write(project.join("Main.tz"), exe_main_v2).unwrap();

    let exe_v2_split = root.join(format!("v2-split{}", std::env::consts::EXE_SUFFIX));
    let exe_v2_single = root.join(format!("v2-single{}", std::env::consts::EXE_SUFFIX));
    for (mode, out) in [("split", &exe_v2_split), ("single", &exe_v2_single)] {
        let built = Command::new(compiler)
            .args(["build", "-O0"])
            .arg(&project)
            .arg("-o")
            .arg(out)
            .env("TSUZURI_CODEGEN_UNITS", mode)
            .env("TSUZURI_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{mode} v2 build failed:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let run = Command::new(out)
            .env("TSUZURI_MAXPROCS", "1")
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{mode} v2 run failed:\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run.stdout).trim(),
            "ticks=10 ok=true",
            "{mode}"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn pr36_conservative_reachability_covers_curried_ref_drops_anchor_pure_and_com() {
    // 1. Curried multi-argument indirect calls & curried Routine.scope callbacks.
    let curried_source = r#"
def rec curried_fib :: i64 -> i64 = \n -> if n < 2 then n else curried_fib (n - 1) + curried_fib (n - 2)
def rec scope_curried_fib :: i64 -> i64 = \n -> if n < 2 then n else scope_curried_fib (n - 1) + scope_curried_fib (n - 2)

def apply2 :: (i64 -> i64 -> unit) -> i64 -> i64 -> unit = \f a b -> f a b

export def curried_export :: i64 -> i64 = \n ->
    let factory = \a ->
        let leaf = \b -> tzroutine { let _ = a + b }
        leaf
    apply2 factory 1 n
    n

export def curried_preempt :: i64 -> i64 = \n ->
    tzroutine {
        let factory = \a ->
            let leaf = \b ->
                let _ = curried_fib (a + b)
                ()
            leaf
        apply2 factory 1 n
    }
    let _ = Routine.scope (ref n) 2 (\shared ->
        let step = \idx -> scope_curried_fib (deref shared + idx)
        step)
    n
"#;
    let ir = emit(curried_source);
    assert!(
        body(&ir, "@tz_curried_export").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_curried_export")
    );
    assert!(polls(&ir, "@tz.fn.Main.curried_fib") >= 1);
    assert!(polls(&ir, "@tz.fn.Main.scope_curried_fib") >= 1);

    // 2. In-place drops through `ref mut` and interior-mutable `ref` containers (`Mutex`, `Anchor`),
    //    plus untyped `Anchor.release_shared` token drops (while keeping read-only `ref` precise).
    let drop_and_anchor_source = r#"
def rec ref_drop_fib :: i64 -> i64 = \n -> if n < 2 then n else ref_drop_fib (n - 1) + ref_drop_fib (n - 2)
def rec anchor_drop_fib :: i64 -> i64 = \n -> if n < 2 then n else anchor_drop_fib (n - 1) + anchor_drop_fib (n - 2)

record DropSpawner { tag: i64 }
instance Drop<DropSpawner> {
    fn drop s =
        let v = s.tag
        tzroutine { let _ = v }
}

record DropBusy { n: i64 }
instance Drop<DropBusy> {
    fn drop d =
        let _ = ref_drop_fib d.n
        ()
}

record AnchorBusy { n: i64 }
instance Drop<AnchorBusy> {
    fn drop d =
        let _ = anchor_drop_fib d.n
        ()
}

export def read_anchor_plain :: i64 -> i64 = \token ->
    let reader: ref i64 -> i64 = \n -> deref n
    match Anchor.read_shared reader token with
    | Result.Ok v -> v
    | Result.Error _ -> 0

export def init_state :: i64 -> i64 = \tag ->
    Anchor.detach_shared (Anchor.create_shared (Mutex.create (Vec.of_array [DropSpawner { tag: tag }])))

export def clear_state :: i64 -> i64 = \token ->
    let clear: ref Mutex<Vec<DropSpawner>> -> unit = \m -> Mutex.with_lock m (\v -> Vec.clear_mut v)
    let _ = Anchor.read_shared clear token
    0

export def init_anchor :: i64 -> i64 = \tag ->
    Anchor.detach_shared (Anchor.create_shared (DropSpawner { tag: tag }))

export def shutdown_anchor :: i64 -> bool = \token ->
    Anchor.release_shared token

export def tzroutine_drops :: i64 -> i64 = \n ->
    let g = DropBusy { n: n }
    let boxed: Owned.Function<unit, unit> = Owned.function (\() -> { let _ = g.n; () })
    let m = Mutex.create (Vec.of_array [boxed])
    let _ = Routine.scope (ref m) 2 (\shared idx ->
        if idx == 0 then
            Mutex.with_lock shared (\v -> Vec.clear_mut v)
        else
            ())
    let tok = Anchor.detach_shared (Anchor.create_shared (AnchorBusy { n: n }))
    tzroutine {
        let _ = Anchor.release_shared tok
        ()
    }
    n
"#;
    let ir = emit(drop_and_anchor_source);
    assert!(
        !body(&ir, "@tz_read_anchor_plain").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_read_anchor_plain")
    );
    assert!(
        body(&ir, "@tz_clear_state").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_clear_state")
    );
    assert!(
        body(&ir, "@tz_shutdown_anchor").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_shutdown_anchor")
    );
    assert!(polls(&ir, "@tz.fn.Main.ref_drop_fib") >= 1);
    assert!(polls(&ir, "@tz.fn.Main.anchor_drop_fib") >= 1);

    // 3. `pure` curried function types normalize to the same flattened key as impure suffixes.
    let pure_source = r#"
pure def rec pure_curried_fib :: i64 -> i64 = \n ->
    if n < 2 then n else pure_curried_fib (n - 1) + pure_curried_fib (n - 2)

pure def make_step :: i64 -> (i64 -> unit) = \a ->
    let _ = pure_curried_fib a
    \_b -> ()

def call_outer :: pure (i64 -> (i64 -> unit)) -> i64 -> (i64 -> unit) = \f n -> f n

export def run_pure :: i64 -> i64 = \n ->
    tzroutine {
        let g = call_outer make_step n
        g 1
    }
    n
"#;
    let ir = emit(pure_source);
    assert!(polls(&ir, "@tz.fn.Main.pure_curried_fib") >= 1);

    // 4. COM interface method calls inside a `tzroutine` treat callbacks as reachable.
    let com_source = r#"
@trusted
extern interface ITicker : Com.IUnknown "1c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e03" {
    tick :: i32 -> i32
}

def rec com_fib :: i64 -> i64 = \n -> if n < 2 then n else com_fib (n - 1) + com_fib (n - 2)

def on_tick :: ref ITicker -> i64 -> i32 -> i32 = \_self _tok n ->
    let _ = com_fib (n as i64)
    n

export def run_com :: i32 -> i32 = \n ->
    let methods = ITicker.Methods { tick: FnPtr.of on_tick }
    tzroutine {
        Routine.with_locked_thread (\() ->
            let t: ITicker = Com.object 1 methods
            let _ = ITicker.tick (ref t) n
            ())
    }
    n
"#;
    let ir = emit(com_source);
    assert!(polls(&ir, "@tz.fn.Main.com_fib") >= 1);

    // 5. Synchronous higher-order builtin alias retains scope wait without forcing non-spawning
    //    sync callbacks into tzroutine preemption.
    let alias_source = r#"
export def aliased_sync_spawn :: i64 -> i64 = \n ->
    let run: (unit -> unit) -> unit = Routine.with_locked_thread
    run (\() -> tzroutine { let _ = n })
    n
"#;
    let ir = emit(alias_source);
    assert!(
        body(&ir, "@tz_aliased_sync_spawn").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_aliased_sync_spawn")
    );

    // 6. Deeply nested (> 64 levels) wrapper records around a spawning `Drop` retain destructor
    //    reachability across `Anchor.create_shared` / `Anchor.release_shared`.
    let mut deep_source = String::from(
        "record DeepLeaf { tag: i64 }\n\
         instance Drop<DeepLeaf> {\n\
             fn drop s =\n\
                 let v = s.tag\n\
                 tzroutine { let _ = v }\n\
         }\n",
    );
    for level in 1..=70 {
        let inner = if level == 1 {
            "DeepLeaf".to_owned()
        } else {
            format!("Wrap{}", level - 1)
        };
        deep_source.push_str(&format!("record Wrap{level} {{ inner: {inner} }}\n"));
    }
    let mut expr = String::from("DeepLeaf { tag: tag }");
    for level in 1..=70 {
        expr = format!("Wrap{level} {{ inner: {expr} }}");
    }
    deep_source.push_str(&format!(
        "export def init_deep :: i64 -> i64 = \\tag -> Anchor.detach_shared (Anchor.create_shared ({expr}))\n\
         export def release_deep :: i64 -> bool = \\token -> Anchor.release_shared token\n"
    ));
    let ir = emit(&deep_source);
    assert!(
        body(&ir, "@tz_release_deep").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_release_deep")
    );

    // 7. Top-level `IO { ... }` entry implicitly executes its `work` thunk inside `@tsuzuri_main`,
    //    retaining the scope boundary wait on `@tsuzuri_main`.
    let io_entry_source = r#"
IO {
    tzroutine { () }
    return 0i32
}
"#;
    let io_module = analyze(io_entry_source).unwrap();
    let io_ir = llvm::emit(&io_module, llvm::Entry::Console).unwrap();
    assert!(
        body(&io_ir, "@tsuzuri_main").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&io_ir, "@tsuzuri_main")
    );
    assert!(
        body(&io_ir, "@tsuzuri_main").contains("@tsuzuri_tz_boundary_leave"),
        "{}",
        body(&io_ir, "@tsuzuri_main")
    );

    // 8. Escaped builtin stored across exports in a detached shared Anchor propagates callback
    //    invocation effects to the invoking export without polluting the storing export.
    let stored_builtin_source = r#"
record Runner { run: (unit -> unit) -> unit }

export def init_runner :: i64 -> i64 = \_tag ->
    Anchor.detach_shared (Anchor.create_shared (Runner { run: Routine.with_locked_thread }))

export def invoke_runner :: i64 -> i64 = \token ->
    let reader: ref Runner -> unit = \r -> r.run (\() -> tzroutine { () })
    let _ = Anchor.read_shared reader token
    0
"#;
    let ir = emit(stored_builtin_source);
    assert!(
        !body(&ir, "@tz_init_runner").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_init_runner")
    );
    assert!(
        body(&ir, "@tz_invoke_runner").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_invoke_runner")
    );

    // 9. Implicit COM `Release` via an `Anchor` container triggers scope waits when a registered
    //    callback spawns, and implicit Objective-C `objc_release` inside a `tzroutine` keeps
    //    registered recursive callbacks instrumented for cooperative preemption.
    let com_release_source = r#"
@trusted
extern interface IFoo : Com.IUnknown "2c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e04" {
    ping :: i32 -> i32
}

def on_ping :: ref IFoo -> i64 -> i32 -> i32 = \_self _tok n ->
    tzroutine { let _ = n }
    n

export def clear_foo :: i64 -> i64 = \token ->
    let _cb = FnPtr.of on_ping
    let _ = Anchor.update (\_prev -> { let next: Maybe<IFoo> = Maybe.None; next }) token
    0
"#;
    let ir = emit(com_release_source);
    assert!(
        body(&ir, "@tz_clear_foo").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_clear_foo")
    );

    let objc_scope_source = r#"
@trusted
extern class NSObject : ObjC.Object

@trusted
extern class sync TzShared : NSObject

@trusted
extern def make_shared :: unit -> TzShared

def on_dealloc_spawn :: i64 -> i64 = \n ->
    tzroutine { let _ = n }
    n

export def store_objc :: i64 -> i64 = \_tag ->
    let _cb = FnPtr.of on_dealloc_spawn
    Anchor.detach_shared (Anchor.create_shared (make_shared ()))

export def release_objc_anchor :: i64 -> bool = \token ->
    Anchor.release_shared token
"#;
    let emit_darwin = |source: &str| {
        let _scope = tsuzuri::target::PlatformScope::enter(tsuzuri::target::Platform::new(Some(
            tsuzuri::target::Triple::Aarch64AppleDarwin,
        )));
        emit(source)
    };
    let ir = emit_darwin(objc_scope_source);
    assert!(
        body(&ir, "@tz_release_objc_anchor").contains("@tsuzuri_tz_scope_enter"),
        "{}",
        body(&ir, "@tz_release_objc_anchor")
    );

    let objc_preempt_source = r#"
@trusted
extern class NSObject : ObjC.Object

@trusted
extern class sync TzShared : NSObject

@trusted
extern def make_shared :: unit -> TzShared

def rec dealloc_fib :: i64 -> i64 = \n -> if n < 2 then n else dealloc_fib (n - 1) + dealloc_fib (n - 2)

def on_dealloc_rec :: i64 -> i64 = \n -> dealloc_fib n

export def drop_objc_in_tzroutine :: i64 -> i64 = \n ->
    let _cb = FnPtr.of on_dealloc_rec
    let obj = make_shared ()
    tzroutine {
        Owned.drop obj
    }
    n
"#;
    let ir = emit_darwin(objc_preempt_source);
    assert!(polls(&ir, "@tz.fn.Main.dealloc_fib") >= 1);

    // 10. Closure apply adapters (`@tz.apply.<name>.<count>`) dispatching directly into
    //     `@tz.specialized.<id>` keep POSIX `"probe-stack"="inline-asm"` (tested under Linux
    //     PlatformScope so Windows hosts also verify POSIX stack-probe propagation).
    let specialized_probe_source = "def go :: i64 -> i64\nfn go n =\n    tzroutine { () }\n    n\ndo! IO.puts (str 'x')\ngo 41\n";
    let _linux = tsuzuri::target::PlatformScope::enter(tsuzuri::target::Platform::new(Some(
        tsuzuri::target::Triple::X86_64LinuxGnu,
    )));
    let specialized_module = analyze(specialized_probe_source).unwrap();
    for entry in [llvm::Entry::Library, llvm::Entry::Console] {
        let ir = llvm::emit_with_options(
            &specialized_module,
            llvm::EmitOptions {
                entry,
                wasm: false,
                debug_output: false,
                runtime_objects: false,
                wasm_simd128: false,
                allocator: llvm::Allocator::System,
                f16: llvm::F16Path::Soft,
            },
        )
        .unwrap();
        let mut saw_specialized = false;
        for line in ir.lines().filter(|line| line.starts_with("define ")) {
            if line.contains("@tz.preempt.poll(") || line.contains("@tz.trap.") {
                continue;
            }
            if line.contains("@tz.specialized.") {
                saw_specialized = true;
            }
            assert!(
                line.contains(" \"probe-stack\"=\"inline-asm\" "),
                "{entry:?}: {line}"
            );
        }
        assert!(saw_specialized, "expected @tz.specialized.* in IR");
    }
}

#[test]
fn gb04_seq_state_callbacks_stay_in_concurrency_callgraph() {
    fn body<'a>(ir: &'a str, symbol: &str) -> &'a str {
        let needle = format!("{symbol}(");
        let start = ir
            .lines()
            .position(|line| line.starts_with("define ") && line.contains(&needle))
            .unwrap_or_else(|| panic!("missing {symbol} in\n{ir}"));
        let offset: usize = ir.lines().take(start).map(|line| line.len() + 1).sum();
        let rest = &ir[offset..];
        &rest[..rest.find("\n}\n").map_or(rest.len(), |end| end + 2)]
    }
    fn def_line<'a>(ir: &'a str, symbol: &str) -> &'a str {
        let needle = format!("{symbol}(");
        ir.lines()
            .find(|line| line.starts_with("define ") && line.contains(&needle))
            .unwrap_or_else(|| panic!("missing {symbol} in\n{ir}"))
    }
    fn polls(ir: &str, symbol: &str) -> usize {
        body(ir, symbol).matches("@tz.preempt.poll(").count()
    }
    fn emit_lib(source: &str) -> String {
        let module = analyze(source).unwrap();
        llvm::emit(&module, llvm::Entry::Library).unwrap()
    }

    // 1. Every Seq.__state consumer (map, filter, unfold, of_iter, for, next) and unread Seq drop
    //    via a shared Anchor must enter and leave a tzroutine scope on its export wrapper.
    let scope_source = r#"
def start_i64 :: i64 -> i64 = \n ->
    tzroutine { let _ = n }
    n

export def by_map :: i64 -> i64 = \n ->
    let xs = [n, n + 1]
    let ys = Array.to_seq (ref xs) |> Seq.map start_i64 |> Seq.to_array
    ys.length

export def by_filter :: i64 -> i64 = \n ->
    let xs = [n, n + 1]
    let ys = Array.to_seq (ref xs) |> Seq.filter (\x -> start_i64 (deref x) > 0) |> Seq.to_array
    ys.length

export def by_unfold :: i64 -> i64 = \n ->
    let ys = Seq.unfold (\k -> if k < n then Maybe.Some (start_i64 k, k + 1) else Maybe.None) 0i64 |> Seq.to_array
    ys.length

export def by_iter :: i64 -> i64 = \n ->
    let ys = Iter.range 0 n |> Iter.map start_i64 |> Seq.of_iter |> Seq.to_array
    ys.length

export def by_for :: i64 -> i64 = \n ->
    let xs = [n, n + 1]
    let mut count = 0i64
    for _ in Seq.map start_i64 (Array.to_seq (ref xs)) do count = count + 1
    count

export def by_next :: i64 -> i64 = \n ->
    let xs = [n]
    match Seq.next (Seq.map start_i64 (Array.to_seq (ref xs))) with
    | (_, Maybe.Some v) -> v
    | (_, Maybe.None) -> 0

record Job { n: i64 }
instance Drop<Job> {
    fn drop job =
        let n = job.n
        tzroutine { let _ = n }
}

export def hold :: i64 -> i64 = \n ->
    let jobs = Seq.unfold (\job -> Maybe.Some (0i64, job)) (Arc.new (Job { n: n }))
    Anchor.detach_shared (Anchor.create_shared (Mutex.create (Vec.of_array [jobs])))

export def release :: i64 -> i64 = \held ->
    if Anchor.release_shared held then 1 else 0
"#;
    let scope_ir = emit_lib(scope_source);
    for export in [
        "@tz_by_map",
        "@tz_by_filter",
        "@tz_by_unfold",
        "@tz_by_iter",
        "@tz_by_for",
        "@tz_by_next",
        "@tz_release",
    ] {
        let fn_body = body(&scope_ir, export);
        assert!(
            fn_body.contains("@tsuzuri_tz_scope_enter"),
            "{export} missing scope enter:\n{fn_body}"
        );
        assert!(
            fn_body.contains("@tsuzuri_tz_boundary_leave"),
            "{export} missing boundary leave:\n{fn_body}"
        );
    }

    // 2. A recursive function reachable only through Seq.map inside a tzroutine keeps both
    //    preemption polls and POSIX stack probes.
    let reach_source = r#"
def rec work :: i64 -> i64 = \n -> if n < 2 then n else work (n - 1) + work (n - 2)

export def run :: i64 -> i64 = \n ->
    let done: Channel<i64> = Channel.make 1
    let out = Channel.share done
    tzroutine {
        let xs = [n]
        let ys = Array.to_seq (ref xs) |> Seq.map work |> Seq.to_array
        Channel.send out ys[0]
    }
    Maybe.or 0 (Channel.recv done)
"#;
    {
        let _linux = tsuzuri::target::PlatformScope::enter(tsuzuri::target::Platform::new(Some(
            tsuzuri::target::Triple::X86_64LinuxGnu,
        )));
        let reach_ir = emit_lib(reach_source);
        assert!(
            polls(&reach_ir, "@tz.fn.Main.work") >= 1,
            "{}",
            body(&reach_ir, "@tz.fn.Main.work")
        );
        assert!(
            def_line(&reach_ir, "@tz.fn.Main.work").contains("\"probe-stack\""),
            "{}",
            def_line(&reach_ir, "@tz.fn.Main.work")
        );
    }

    // 3. An unrelated export using Seq.map with a pure callback does not gain a scope boundary.
    let unrelated_source = r#"
def start :: i64 -> unit = \n -> tzroutine { let _ = n }

export def spawning :: i64 -> i64 = \n ->
    start n
    n

export def doubled :: i64 -> i64 = \n ->
    let xs = [1i64, 2, n]
    let ys = Array.to_seq (ref xs) |> Seq.map (\x -> x * 2) |> Seq.to_array
    Array.sum ys
"#;
    let unrelated_ir = emit_lib(unrelated_source);
    assert!(body(&unrelated_ir, "@tz_spawning").contains("@tsuzuri_tz_scope_enter"));
    assert!(!body(&unrelated_ir, "@tz_doubled").contains("@tsuzuri_tz_scope_enter"));
}

#[test]
fn gc21_bulk_copies_fills_interp_and_array_zero_loops_are_checked() {
    let source = r#"
def copy_it :: ref [i64] -> [i64]
fn copy_it xs = Array.copy xs

def clone_it :: ref Vec<i64> -> Vec<i64>
fn clone_it xs = Vec.clone xs

def fill_it :: ref mut [i64..] -> i64 -> unit
fn fill_it xs n = Array.fill 0 n 3i64 xs

def create_it :: i64 -> [i64]
fn create_it n = Array.create n 0i64

def interp_it :: ref string -> ref string -> string
fn interp_it a b = $"{a}-{b}"

def zero_it :: i64 -> [i64]
fn zero_it n =
    let mut arr = Array.create n 0i64
    for i in 0i64 ..< n do
        arr[i] = 0
    arr

export def go :: i64 -> i64
fn go n =
    let a = String.repeat 10 "a"
    let b = String.repeat 10 "b"
    tzroutine {
        let mut arr = create_it n
        let _copied = copy_it (ref arr)
        fill_it (ref mut arr) n
        let _zeroed = zero_it n
        let vec = Vec.of_array arr
        let _cloned = clone_it (ref vec)
        let _text = interp_it (ref a) (ref b)
        ()
    }
    n
"#;
    let module = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::E2027)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    let has_poll = |needle: &str| -> bool {
        let header = ir
            .lines()
            .find(|line| line.starts_with("define ") && line.contains(needle))
            .unwrap_or_else(|| panic!("no {needle} in\n{ir}"));
        let start = ir.find(header).unwrap();
        let end = start + ir[start..].find("\n}\n").unwrap();
        ir[start..end].contains(POLL)
    };
    for needle in [
        "@tz.fn.Array.copy.",
        "@tz.fn.$builtin.Vec.clone.",
        "@tz.fn.$builtin.Array.__fill.",
        "@tz.fn.Array.create.",
        "@tz.fn.Main.interp_it(",
        "@tz.fn.Main.zero_it(",
    ] {
        assert!(has_poll(needle), "missing poll in {needle}");
    }
}
