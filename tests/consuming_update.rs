use tsuzuri::{analyze, llvm};

#[test]
fn consuming_update_signatures_preserve_ownership() {
    for source in [
        "Array.__set 1 9 [1, 2, 3]",
        "Array.update 1 (text -> text + \"x\") (new [string](2, index -> \"a\"))",
        "Array.swap 0 1 [\"first\", \"second\"]",
        "List.tail (List.cons \"first\" (new [|string|](2, index -> \"rest\")))",
        "let values = [1, 2]\nlet updated = Array.__set 0 9 values\nvalues[0] + updated[0]",
        "let values = [1, 2]\nlet old = ref values[0]\nlet updated = Array.__set 0 9 values\nderef old + updated[0]",
        "let set = Array.__set 0 9\nset [1, 2]",
        "let owned = [1, 2]\nlet set = \\value -> Array.__set 0 value owned\nset 9",
        "let tail = List.tail\ntail [|1, 2|]",
    ] {
        let module = analyze(source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }
    for (source, code) in [
        ("Array.__set true 9 [1, 2]", "E1003"),
        (
            "let values: [i64] = [1, 2]\nArray.__set 0 true values",
            "E1003",
        ),
        (
            "let values = [\"owned\"]\nlet updated = Array.__set 0 \"next\" values\nvalues.length",
            "E1012",
        ),
        (
            "let values = [\"owned\"]\nlet old = ref values[0]\nlet updated = Array.__set 0 \"next\" values\nold.length",
            "E1014",
        ),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
    }
}

#[test]
fn update_builtins_do_not_clone_their_input_buffers() {
    let module =
        analyze("def update :: [i64] -> [i64]\nfn update values = Array.__set 0 42 values")
            .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    let body = ir
        .split("define internal %tz.array @tz.builtin.Array.__set.i64")
        .nth(1)
        .unwrap()
        .split("}\n\n")
        .next()
        .unwrap();
    assert!(body.find("icmp ult").unwrap() < body.find("getelementptr").unwrap());
    assert!(!body.contains("@tz.alloc"));
    assert!(!body.contains("phi"));
}

#[test]
fn partial_move_record_updates_drop_unmoved_fields_once_on_native_and_wasm() {
    use std::path::PathBuf;
    use std::process::Command;

    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/scratch/a43_partial_move");
    let _ = std::fs::remove_dir_all(&dir);
    let native_dir = dir.join("native");
    let wasm_dir = dir.join("wasm");
    std::fs::create_dir_all(&native_dir).unwrap();
    std::fs::create_dir_all(&wasm_dir).unwrap();

    let shared_lib = r#"record Resource { id: i64, text: string, log: Rc<Atomic<i64>> }

instance Drop<Resource> {
    fn drop value =
        let atom = Rc.get (ref value.log)
        let prev = Atomic.load atom
        Atomic.store atom (prev * 100 + value.id)
}

def make_res :: i64 -> string -> ref Rc<Atomic<i64>> -> Resource
fn make_res id prefix log =
    Resource { id: id, text: prefix + "_payload", log: Rc.share log }

record State {
    moved_res: Resource,
    overwritten_res: Resource,
    kept_res: Resource,
    stack: Vec<i64>,
    offset: i64
}

record ConstPair { x: i64, y: i64 }

const def const_step :: (i64 * i64) -> i64
fn const_step pair =
    let (a, b) = pair
    let p = ConstPair { x: a, y: b }
    let p2 = { p with x = p.x + p.y, y = p.y * 2 }
    p2.x * 100 + p2.y

const ConstStepCheck: i64 = const_step (3, 4)

def run_scope :: ref Rc<Atomic<i64>> -> i64 -> i64
fn run_scope log seed =
    let s0 = State {
        moved_res: make_res 11 "m" log,
        overwritten_res: make_res 22 "o" log,
        kept_res: make_res 33 "k" log,
        stack: Vec.with_capacity 4,
        offset: seed + 5
    }
    let extracted_res = s0.moved_res
    let mut stack = s0.stack
    Vec.push 10 (ref mut stack)
    Vec.push 20 (ref mut stack)
    let before_update_log = Atomic.load (Rc.get log)
    let mut s1 = {
        s0 with
        moved_res = make_res 44 "m2" log;
        overwritten_res = make_res 55 "o2" log;
        stack = stack;
        offset = s0.offset + extracted_res.id
    }
    let after_update_log = Atomic.load (Rc.get log)
    let mut iter = 0
    while iter < 3 do
        let mut cur_stack = s1.stack
        Vec.push (iter + 1) (ref mut cur_stack)
        s1 = { s1 with stack = cur_stack, offset = s1.offset + 1 }
        iter = iter + 1
    let sum = s1.offset + Vec.length (ref s1.stack) + extracted_res.text.length
    if before_update_log == 0 && after_update_log == 22 then sum else -1

export def verify_partial_move_update :: i64 -> i64
fn verify_partial_move_update seed =
    let log = Rc.new (Atomic.create 0)
    let inner_result = run_scope (ref log) seed
    let final_log = Atomic.load (Rc.get (ref log))
    // Expected drop sequence: 22 (at update) -> 44, 55, 33 (s1 fields) -> 11 (extracted_res) => 2244553311
    if inner_result == (seed + 5 + 11 + 3 + 5 + 9) && final_log == 2244553311 && ConstStepCheck == 708 then
        1
    else
        0
"#;

    let native_src = format!(
        "{shared_lib}\n\
def main :: unit -> i32\n\
fn main _unit =\n\
    let mark = Alloc.snapshot ()\n\
    let ok = verify_partial_move_update 10\n\
    let stats = Alloc.since mark\n\
    if ok == 1 && stats.allocs > 0 && stats.allocs == stats.frees then 0i32 else 1i32\n"
    );

    std::fs::write(native_dir.join("Main.tz"), &native_src).unwrap();
    std::fs::write(wasm_dir.join("Main.tz"), shared_lib).unwrap();
    let bin = env!("CARGO_BIN_EXE_tsuzuri");

    for opt in ["-O0", "-O3"] {
        let exe = dir.join(if cfg!(windows) {
            format!("a43{opt}.exe")
        } else {
            format!("a43{opt}")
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

        let wasm = dir.join(format!("a43{opt}.wasm"));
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
             const r=new WebAssembly.Instance(m).exports.tz_verify_partial_move_update(10n);\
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

    if cfg!(any(target_os = "macos", target_os = "linux")) {
        let ir_path = dir.join("a43_asan.ll");
        let asan_exe = dir.join("a43_asan");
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
}
