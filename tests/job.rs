//! `Job` (TZ17, D-68): single-result concurrent job handle on `tzroutine`, types, pipelines,
//! ownership, opacity, thread-bound confinement, target checks, and IR invariance when unused.

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use tsuzuri::{analyze, analyze_modules, llvm};

fn accepts(source: &str) -> tsuzuri::check::CheckedModule {
    let module = analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert_eq!(
        ir,
        llvm::emit(&module, llvm::Entry::Console).unwrap(),
        "{source}: IR is deterministic"
    );
    module
}

fn rejects(source: &str, code: &str) -> tsuzuri::diagnostic::Diagnostic {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error
}

#[test]
fn checks_types_pipelines_and_diverse_result_types() {
    let module = accepts(
        r#"
record Guard { counter: Arc<Atomic<i64>> }
instance Drop<Guard> {
    fn drop g =
        let _old = Atomic.fetch_add (Arc.get (ref g.counter)) 1i64
        ()
}

let drops = Arc.new (Atomic.create 0i64)
let child_drops = Arc.share (ref drops)

let n_job: Job<i64> = Job.spawn (Owned.function (\() -> 20 + 22))
let s_job: Job<string> = Owned.function (\() -> "alice") |> Job.spawn
let v_job: Job<Vec<i64>> = Job.spawn (Owned.function (\() -> Vec.push 10i64 (Vec.empty())))
let g_job: Job<Guard> = Job.spawn (Owned.function (\() -> Guard { counter: Arc.share (ref child_drops) }))
let fn_job: Job<i64 -> i64> = Job.spawn (Owned.function (\() -> (\x -> x + 5)))

let n: i64 = Job.wait n_job
let s: string = s_job |> Job.wait
let v: Vec<i64> = Job.wait v_job
let _g: Guard = Job.wait g_job
let f: i64 -> i64 = Job.wait fn_job

let pending_job: Job<i64> = Job.spawn (Owned.function (\() -> 9))
let polled: i64 = match Job.try_wait pending_job with
    | Result.Ok ready -> ready
    | Result.Error later -> Job.wait later

let rx: ReceiveOnly<string> = Job.spawn (Owned.function (\() -> "chan")) |> Job.into_channel
let from_rx = Maybe.default_value "" (ReceiveOnly.recv (ref rx))

$"{s}:{n}:{Vec.length (ref v)}:{f 3}:{polled}:{from_rx}"
"#,
    );
    assert!(llvm::spawns(&module));
}

#[test]
fn rejects_second_wait_capture_borrows_and_non_send() {
    // Waiting twice on the same Job is E1012.
    rejects(
        "let job = Job.spawn (Owned.function (\\() -> 1))\nlet _a = Job.wait job\nlet _b = Job.wait job\n0\n",
        "E1012",
    );
    // Waiting after into_channel consumed the Job is E1012.
    rejects(
        "let job = Job.spawn (Owned.function (\\() -> 1))\nlet _rx = Job.into_channel job\nlet _b = Job.wait job\n0\n",
        "E1012",
    );
    // Capturing a Job in a reusable lambda is E1005.
    let capture = rejects(
        "let job = Job.spawn (Owned.function (\\() -> 1))\nlet f = \\() -> Job.wait job\nf ()\n",
        "E1005",
    );
    assert!(capture.message.contains("Job"), "{}", capture.message);
    // Moving a Job into a one-shot Owned.function or tzroutine is allowed.
    accepts(
        "let job = Job.spawn (Owned.function (\\() -> 42))\ntzroutine {\n    let _v = Job.wait job\n    ()\n}\n0\n",
    );
    // Non-Send result (Rc<i64>) directly and via a generic function is E1013.
    rejects(
        "let _job = Job.spawn (Owned.function (\\() -> Rc.new 1i64))\n0\n",
        "E1013",
    );
    rejects(
        "def start :: Send<'a> => own Owned.Function<unit, 'a> -> Job<'a> = \\w -> Job.spawn w\nlet _job = start (Owned.function (\\() -> Rc.new 1i64))\n0\n",
        "E1013",
    );
    // Capturing a borrow in the spawned function or function value is E1013.
    rejects(
        "let local = \"borrowed\"\nlet view = ref local\nlet _job = Job.spawn (Owned.function (\\() -> String.length view))\n0\n",
        "E1013",
    );
    rejects(
        "let local = \"borrowed\"\nlet r = ref local\nlet fv: unit -> i64 = \\() -> String.length r\nlet _job = Job.spawn (Owned.function fv)\n0\n",
        "E1013",
    );
}

#[test]
fn enforces_opacity_reserved_module_and_effect_contracts() {
    // Opaque record construction, field projection, pattern destructuring, and record update are E1022.
    rejects(
        "let ch: Channel<i64> = Channel.make 1\nlet rx = Channel.receive_only ch\nlet _j = Job { rx: rx }\n0\n",
        "E1022",
    );
    rejects(
        "def peek :: ref Job<i64> -> i64\nfn peek job = ReceiveOnly.length (ref job.rx)\n0\n",
        "E1022",
    );
    rejects(
        "def unpack :: own Job<i64> -> ReceiveOnly<i64>\nfn unpack job =\n    match job with\n    | Job { rx: rx } -> rx\n0\n",
        "E1022",
    );
    rejects(
        "def swap :: own Job<i64> -> own ReceiveOnly<i64> -> Job<i64>\nfn swap job other = { job with rx = other }\n0\n",
        "E1022",
    );
    // Public C/WASM ABI (export def) is E1008; const initializer is E1026.
    rejects(
        "export def make_job :: unit -> Job<i64>\nfn make_job _ = Job.spawn (Owned.function (\\() -> 1))\n",
        "E1008",
    );
    rejects(
        "const GLOBAL_JOB: Job<i64> = Job.spawn (Owned.function (\\() -> 1))\n0\n",
        "E1026",
    );
    // User file named Job.tz is E1011.
    let mod_err = analyze_modules(&[("Job.tz", "def helper :: i64 = 1\n"), ("Main.tz", "0\n")])
        .expect_err("Job.tz is reserved");
    assert_eq!(mod_err.code, "E1011", "{}", mod_err.message);
    // pure def rejects Job.spawn and Job.wait (E1029); @no_alloc rejects Job.spawn (E1031).
    rejects(
        "pure def bad :: unit -> Job<i64> = \\() -> Job.spawn (Owned.function (\\() -> 1))\n0\n",
        "E1029",
    );
    rejects(
        "pure def bad :: own Job<i64> -> i64 = \\job -> Job.wait job\n0\n",
        "E1029",
    );
    rejects(
        "@no_alloc\ndef bad :: unit -> Job<i64> = \\() -> Job.spawn (Owned.function (\\() -> 1))\n0\n",
        "E1031",
    );
}

#[test]
fn rejects_unsupported_targets_and_options() {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tsuzuri-job-targets-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Main.tz"),
        "export def run_job :: i64\nfn run_job =\n    let j = Job.spawn (Owned.function (\\() -> 42i64))\n    Job.wait j\n",
    )
    .unwrap();
    let bin = env!("CARGO_BIN_EXE_tsuzuri");
    let out = dir.join("out.bin");
    for extra in [
        &["--target", "wasm32"][..],
        &["--target", "wasm32", "--wasm-feature", "threads"][..],
        &["--freestanding", "--emit", "object"][..],
        &["--emit", "shared", "--trap-mode", "return"][..],
    ] {
        let result = Command::new(bin)
            .arg("build")
            .arg(&dir)
            .args(extra)
            .arg("-o")
            .arg(&out)
            .arg("--json")
            .output()
            .unwrap();
        assert!(
            !result.status.success(),
            "expected failure for {extra:?}, stdout={}, stderr={}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("\"code\":\"E2000\""),
            "expected E2000 for {extra:?}, got: {stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn keeps_ir_unchanged_when_job_is_not_named_and_allows_local_job_types() {
    let named = |text: &str| -> Vec<&'static str> {
        tsuzuri::stdlib::sources_for([text])
            .iter()
            .filter_map(|(path, _)| tsuzuri::stdlib::module_name(path))
            .collect()
    };
    let without = named("let x = 20 + 22\nx\n");
    assert!(!without.contains(&"Job"), "{without:?}");
    assert!(!without.contains(&"Channel"), "{without:?}");

    let with_job = named("Job.spawn\n");
    for expected in ["Job", "Channel", "SendOnly", "ReceiveOnly"] {
        assert!(with_job.contains(&expected), "{expected}: {with_job:?}");
    }

    // A user-declared `record Job` or `union Job` in `Main.tz` continues to take priority over std::Job.
    accepts("record Job { id: i64 }\nlet j = Job { id: 7 }\nj.id\n");
    accepts("union Job = Ready of i64 | Empty\nmatch Ready 5 with | Ready n -> n | Empty -> 0\n");

    // Two sources without `Job` emit identical IR before and after (no `Job` symbols leak in).
    let module = analyze("export def add :: i64 -> i64 -> i64 = \\a b -> a + b\n").unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(!ir.contains("Job"), "{ir}");
    assert!(!ir.contains("tsuzuri_tz"), "{ir}");
}
