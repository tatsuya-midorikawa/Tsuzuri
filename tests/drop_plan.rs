//! The drop plan (PR62): a local whose value has moved whatever the path gets no zero store and no
//! drop, every other local keeps both, and no mode changes what drops, when, or how often.
use std::process::Command;

use tsuzuri::check::CheckedModule;
use tsuzuri::llvm::{self, DropPlanMode};
use tsuzuri::syntax::Edition;
use tsuzuri::{analyze, analyze_with_edition};

const MODES: [DropPlanMode; 3] = [DropPlanMode::Off, DropPlanMode::Static, DropPlanMode::Audit];

const PRELUDE: &str = "\
record Two { left: Vec<i64>, right: Vec<i64>, size: i64 }
@inline(never)
def sink :: own Vec<i64> -> i64 = \\taken -> Vec.len (ref taken)
def make :: i64 -> Vec<i64> = \\n -> Vec.push_owned n (Vec.empty())
def both :: i64 -> (Vec<i64> * Vec<i64>) = \\n -> (make n, make (n + 1))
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

/// The body of `Main.f` of `source`, which follows `PRELUDE`.
fn body(source: &str, wasm: bool, mode: DropPlanMode) -> String {
    let source = format!("{PRELUDE}{source}\n");
    let module = analyze(&source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = emit(&module, wasm, mode);
    assert_eq!(ir, emit(&module, wasm, mode));
    let start = ir.find("@tz.fn.Main.f(").unwrap();
    let start = ir[..start].rfind("define internal ").unwrap();
    ir[start..start + ir[start..].find("\n}\n").unwrap() + 3].to_owned()
}

fn frees(body: &str) -> usize {
    body.matches("call void @tz.free(").count()
}

fn zeroes(body: &str) -> usize {
    body.matches(" zeroinitializer, ptr %").count()
}

/// `v` moves before the branches that end the body.
const MOVED: &str =
    "def f :: own Vec<i64> -> i64 = \\v ->\n    let n = sink v\n    if n > 0 then n else 0";

/// The frees and zero stores of `f` without and with the plan. The audit keeps both and traps.
fn counts(source: &str) -> [(usize, usize); 2] {
    let [native, wasm] = [false, true].map(|wasm| {
        let [off, planned, audit] = MODES.map(|mode| body(source, wasm, mode));
        assert!(frees(&audit) >= frees(&off), "{off}\n{audit}");
        assert!(zeroes(&audit) >= zeroes(&off), "{off}\n{audit}");
        if frees(&planned) < frees(&off) {
            let traps = |body: &str| body.matches("call void @llvm.trap()").count();
            assert!(traps(&audit) > traps(&off), "{off}\n{audit}");
            assert_eq!(traps(&planned), traps(&off), "{off}\n{planned}");
        }
        [&off, &planned].map(|body| (frees(body), zeroes(body)))
    });
    assert_eq!(native, wasm);
    native
}

#[test]
fn a_moved_local_has_no_zero_store_and_no_drop() {
    assert_eq!(counts(MOVED), [(2, 2 + 1), (0, 0)]);
    assert_eq!(
        counts(
            "def f :: i64 -> own Vec<i64> -> i64 = \\n v ->\n    if n < 0 then return 0\n    sink v + n"
        )[1],
        (1, 0)
    );
}

#[test]
fn a_local_that_one_branch_moves_keeps_the_zero_store_and_the_drop() {
    let source = "def f :: bool -> own Vec<i64> -> i64 = \\c v ->\n    let n = if c then sink v else 1\n    if n > 0 then n else 0";
    let [off, planned] = counts(source);
    assert_eq!(off, planned);
    for wasm in [false, true] {
        assert_eq!(
            body(source, wasm, DropPlanMode::Off),
            body(source, wasm, DropPlanMode::Static)
        );
    }
}

#[test]
fn a_self_tail_call_drops_nothing_that_it_passes_on() {
    let source = "def rec f :: own Two -> i64 -> Two = \\s n ->\n    if n == 0 then s\n    else f ({ s with left = Vec.push_owned n s.left; size = n }) (n - 1)";
    let [off, planned] = counts(source);
    assert!(off.0 > 0 && off.1 > 0, "{off:?}");
    assert_eq!(planned, (0, 0));
    let body = body(source, false, DropPlanMode::Static);
    assert!(body.contains("br label %loop"), "{body}");
    assert!(!body.contains("call fastcc void @tz.fn.Main.f("), "{body}");
}

#[test]
fn the_parts_of_a_pair_leave_nothing_to_drop() {
    let [off, planned] = counts(
        "def f :: i64 -> i64 = \\n ->\n    let (left, right) = both n\n    sink left + sink right",
    );
    assert!(off.0 >= 2 && off.1 >= 2, "{off:?}");
    assert_eq!(planned, (0, 0));
    // A part that no binding takes stays in the pair, whose drop frees it and nothing else.
    let [_, planned] =
        counts("def f :: i64 -> i64 = \\n ->\n    let (left, _) = both n\n    sink left");
    assert_eq!(planned, (1, 0));
}

#[test]
fn an_update_drops_what_its_new_values_did_not_take() {
    let [_, planned] = counts(
        "def f :: own Two -> Two = \\s -> { s with left = Vec.push_owned 1 s.left; right = make 2 }",
    );
    // The old `right`.
    assert_eq!(planned, (1, 0));
}

/// A wrong plan may keep the drop of a value that has moved, so the audit notes each move when the
/// body comes to it, and each exit tests for the moves that the plan does not expect there.
#[test]
fn the_audit_checks_the_drops_that_stay_too() {
    let source = "def f :: i64 -> own Vec<i64> -> i64 = \\n v ->\n    if n < 0 then return 0\n    let m = sink v\n    if m > n then m else n";
    for wasm in [false, true] {
        let [off, planned, audit] = MODES.map(|mode| body(source, wasm, mode));
        let count = |body: &str, start: &str, end: &str| {
            body.lines()
                .filter(|line| line.contains(start) && line.ends_with(end))
                .count()
        };
        // One move. The early return expects none, and each end of the body that one.
        for (start, end, times) in [
            (" = or i64 ", ", 1", 1),
            (" = and i64 ", ", -1", 1),
            (" = and i64 ", ", -2", 2),
        ] {
            assert_eq!(count(&audit, start, end), times, "{start}{end}\n{audit}");
            assert_eq!(count(&off, start, end) + count(&planned, start, end), 0);
        }
    }
}

#[test]
fn the_modes_have_names_and_the_default_is_static() {
    assert_eq!(DropPlanMode::DEFAULT, DropPlanMode::Static);
    assert_eq!(DropPlanMode::default(), DropPlanMode::DEFAULT);
    for mode in MODES {
        assert_eq!(DropPlanMode::parse(mode.name()), Some(mode));
    }
    for name in ["", "on", "Static", "off ", "true", "1"] {
        assert_eq!(DropPlanMode::parse(name), None, "{name:?}");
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

#[test]
fn the_environment_chooses_the_mode_and_a_wrong_name_is_an_error() {
    let root = Scratch::new("drop-plan-mode");
    std::fs::write(
        root.0.join("Main.tz"),
        format!("{PRELUDE}{MOVED}\nf (make 3)\n"),
    )
    .unwrap();
    let build = |value: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        command
            .args(["build", "--emit", "llvm", "-O0", "-o"])
            .arg(root.0.join("out.ll"))
            .arg(root.0.join("Main.tz"))
            .env("TSUZURI_CACHE_DIR", root.0.join("cache"))
            .env_remove("TSUZURI_DROP_PLAN");
        if let Some(value) = value {
            command.env("TSUZURI_DROP_PLAN", value);
        }
        let output = command.output().unwrap();
        let ir = std::fs::read_to_string(root.0.join("out.ll")).ok();
        let _ = std::fs::remove_file(root.0.join("out.ll"));
        (output, ir)
    };
    // One cache directory serves every build: the mode belongs to the cache key.
    let [planned, off, audit] = ["static", "off", "audit"].map(|mode| {
        let (output, ir) = build(Some(mode));
        assert!(output.status.success(), "{mode}");
        ir.unwrap()
    });
    assert!(frees(&planned) < frees(&off) && zeroes(&planned) < zeroes(&off));
    assert!(audit != off && frees(&audit) >= frees(&off));
    for value in [None, Some("")] {
        assert_eq!(build(value).1.unwrap(), planned, "{value:?}");
    }
    assert_eq!(build(Some("off")).1.unwrap(), off);
    let (output, ir) = build(Some("fast"));
    assert_eq!(output.status.code(), Some(1));
    assert!(ir.is_none());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("E2000")
            && stderr.contains("TSUZURI_DROP_PLAN must be off, static or audit, not 'fast'"),
        "{stderr}"
    );
}

/// The fixtures compare the blocks that they allocate and free, and one writes down the order of its
/// drops; their expected values follow from the rules of the language, worked out by hand.
#[test]
fn every_mode_drops_the_same_values_in_the_same_order() {
    for (name, source, passed) in [
        (
            "drop-plan-run",
            include_str!("fixtures/drop_plan/Main.tz"),
            "11 passed; 0 failed",
        ),
        // Calls that consume a function value, and arguments that take what their call borrows (PR65).
        (
            "consuming-calls",
            include_str!("fixtures/consuming_calls/Main.tz"),
            "13 passed; 0 failed",
        ),
    ] {
        let root = Scratch::new(name);
        std::fs::write(root.0.join("Main.tz"), source).unwrap();
        for mode in MODES {
            for target in ["native", "wasm32"] {
                for level in ["-O0", "-O3"] {
                    let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                        .args(["test", level, "--target", target])
                        .arg(&root.0)
                        .env("TSUZURI_CACHE_DIR", root.0.join("cache"))
                        .env("TSUZURI_DROP_PLAN", mode.name())
                        .output()
                        .unwrap();
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    assert!(
                        output.status.success() && stdout.contains(passed),
                        "{name} {mode:?} {target} {level}\n{stdout}\n{}",
                        String::from_utf8_lossy(&output.stderr)
                    );
                }
            }
        }
    }
}

/// The run above says nothing about the plan unless the plan finds something in the fixture.
#[test]
fn the_fixture_has_static_locals() {
    let source = include_str!("fixtures/drop_plan/Main.tz");
    let module = analyze_with_edition(source, Edition::E2028).unwrap();
    let [off, planned] =
        [DropPlanMode::Off, DropPlanMode::Static].map(|mode| emit(&module, false, mode));
    assert!(zeroes(&planned) * 2 < zeroes(&off));
}
