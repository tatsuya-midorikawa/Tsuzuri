//! Owned values that a function gets and gives back go through the storage of its caller (PR64): an
//! internal function that takes `own S` and returns an `S` (or a tuple with an `S`) of more than 64
//! bytes that needs a drop, leaves the result in the storage of its argument. The convention follows
//! from the type of the function alone, so the direct callers, the adapters of function values and
//! classes, and the units of a split build agree with the definition.
use std::path::{Path, PathBuf};
use std::process::Command;

use tsuzuri::analyze_modules;
use tsuzuri::check::CheckedModule;
use tsuzuri::llvm::{self, DropPlanMode};

const FILES: [(&str, &str); 3] = [
    ("Types.tz", include_str!("fixtures/in_place_abi/Types.tz")),
    (
        "Stepper.tt",
        include_str!("fixtures/in_place_abi/Stepper.tt"),
    ),
    ("Main.tz", include_str!("fixtures/in_place_abi/Main.tz")),
];

fn module() -> CheckedModule {
    analyze_modules(&FILES).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message))
}

fn emit(module: &CheckedModule, wasm: bool, mode: DropPlanMode) -> String {
    let once = || {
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
    };
    let ir = once();
    assert_eq!(ir, once());
    ir
}

/// The text of the definition of `symbol` (without the `@`).
fn definition<'a>(ir: &'a str, symbol: &str) -> &'a str {
    let needle = format!("@{symbol}(");
    let mut start = 0;
    for line in ir.split_inclusive('\n') {
        if line.starts_with("define ") && line.contains(&needle) {
            return &ir[start..start + ir[start..].find("\n}\n").unwrap() + 3];
        }
        start += line.len();
    }
    panic!("no definition of @{symbol}")
}

fn header<'a>(ir: &'a str, symbol: &str) -> &'a str {
    definition(ir, symbol).lines().next().unwrap()
}

/// The parameters of a header: what comes between the parentheses, split at the commas of the top
/// level.
fn parameters(header: &str) -> Vec<&str> {
    let open = header.find('(').unwrap();
    let mut depth = 0;
    let mut start = open + 1;
    let mut found = Vec::new();
    for (at, character) in header.char_indices().skip(open) {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    found.push(header[start..at].trim());
                    break;
                }
            }
            ',' if depth == 1 => {
                found.push(header[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    found
}

/// The pointers of the parameters that the caller gives the storage of: `ptr noalias ... %argN`,
/// by the numbers of the parameters, and the parameters that are storage for a part of the result,
/// `%tz.outN`.
fn storage(header: &str) -> (Vec<String>, Vec<String>) {
    let (mut arguments, mut outputs) = (Vec::new(), Vec::new());
    for parameter in parameters(header) {
        let name = parameter.rsplit(' ').next().unwrap();
        if !parameter.starts_with("ptr noalias noundef nonnull align ") {
            continue;
        }
        if let Some(number) = name.strip_prefix("%arg") {
            arguments.push(number.to_owned());
        } else if let Some(number) = name.strip_prefix("%tz.out") {
            outputs.push(number.to_owned());
        }
    }
    (arguments, outputs)
}

/// Each function of the fixture that gives a large value back: the pointers of the arguments that
/// come back in their own storage, the storage that the caller makes for the other large parts of
/// the result, and what the function returns beside them.
fn the_functions_of_the_fixture(ir: &str, wasm: bool) {
    let cases: [(&str, &[&str], &[&str], &str); 27] = [
        ("same", &["0"], &[], "void"),
        ("bump", &["0"], &[], "void"),
        ("other", &["1"], &[], "void"),
        ("swap", &["0"], &[], "void"),
        ("trade", &["0", "1"], &[], "void"),
        ("second", &["0", "1"], &[], "void"),
        ("stamp", &["0"], &[], "i64"),
        ("tally", &["0"], &[], "i64"),
        ("spare", &["1"], &["1"], "void"),
        ("made", &[], &["0", "2"], "i64"),
        ("stamp_pit", &["0"], &[], "i64"),
        ("count_up", &["0"], &[], "void"),
        ("trade_places", &["0", "1"], &[], "void"),
        ("rebuild", &["0"], &[], "i64"),
        ("regroup", &["0"], &[], "i64"),
        ("vh", &["0"], &[], "i64"),
        // The functions whose results are made in a `try` or beside a `return`.
        ("parts_made", &[], &["0"], "i64"),
        ("all_made", &[], &["0", "1"], "i64"),
        ("kept_made", &["1"], &["1"], "i64"),
        ("kept_self", &["1"], &["1"], "i64"),
        ("kept_one", &["1"], &[], "void"),
        ("traded_try", &["1", "2"], &[], "void"),
        ("parts_nested", &[], &["0"], "i64"),
        ("parts_loop", &[], &["0"], "i64"),
        ("parts_arm", &[], &["0"], "i64"),
        ("parts_return", &[], &["0"], "i64"),
        ("parts_leave", &[], &["0"], "i64"),
    ];
    for (name, arguments, outputs, returned) in cases {
        let header = header(ir, &format!("tz.fn.Main.{name}"));
        let (found, made) = storage(header);
        assert_eq!(found, arguments, "wasm={wasm} {name}\n{header}");
        assert_eq!(made, outputs, "wasm={wasm} {name}\n{header}");
        assert!(
            header.starts_with(&format!(
                "define internal fastcc {returned} @tz.fn.Main.{name}("
            )),
            "wasm={wasm} {name}\n{header}"
        );
    }
}

#[test]
fn every_function_that_gives_back_a_large_value_has_the_convention_of_its_type() {
    let module = module();
    for wasm in [false, true] {
        the_functions_of_the_fixture(&emit(&module, wasm, DropPlanMode::Static), wasm);
    }
}

/// A new value is made in the storage of an argument that comes back only where that argument has
/// moved as a whole: where the fields that own something have moved one by one, its Copy fields can
/// still be read, and the new value would write over them.
#[test]
fn a_new_value_takes_the_storage_of_an_old_one_only_where_it_has_moved_as_a_whole() {
    let module = module();
    let ir = emit(&module, false, DropPlanMode::Static);
    let slot = "alloca %tz.record.Main.Wide";
    assert!(!definition(&ir, "tz.fn.Main.regroup").contains(slot));
    for name in ["rebuild", "step", "vb", "vc", "vd", "vh"] {
        let body = definition(&ir, &format!("tz.fn.Main.{name}"));
        assert!(body.contains(slot), "{name}\n{body}");
    }
}

/// `off` writes what was written before PR62, and `audit` the code of `static` with its checks: the
/// convention is the one of the static mode only, which keeps every owned aggregate in its slot.
#[test]
fn the_other_modes_keep_the_convention_of_a_value() {
    let module = module();
    for mode in [DropPlanMode::Off, DropPlanMode::Audit] {
        let ir = emit(&module, false, mode);
        let trade = header(&ir, "tz.fn.Main.trade");
        assert!(
            trade.starts_with("define internal fastcc void @tz.fn.Main.trade(ptr noalias nonnull sret({ %tz.record.Main.Duo, %tz.record.Main.Duo }) align 8 %tz.sret, "),
            "{mode:?}\n{trade}"
        );
        let same = header(&ir, "tz.fn.Main.same");
        assert!(
            same.starts_with(
                "define internal fastcc void @tz.fn.Main.same(ptr noalias nonnull sret(%tz.record.Main.Duo) align 8 %tz.sret, ptr noalias noundef nonnull align 8 dereferenceable("
            ),
            "{mode:?}\n{same}"
        );
    }
}

/// The adapters of function values and classes take their arguments and give their results as
/// values, as every caller of a function value expects, and call the function with slots.
#[test]
fn the_adapters_of_function_values_and_classes_convert_to_the_convention_and_back() {
    let module = module();
    for wasm in [false, true] {
        let ir = emit(&module, wasm, DropPlanMode::Static);
        // A closure of `same` (which `by_value` makes) and of the lambdas that call `bump`.
        let adapters: Vec<_> = ir
            .lines()
            .filter(|line| line.starts_with("define internal %tz.record.Main.Duo @tz.apply."))
            .collect();
        assert!(!adapters.is_empty(), "wasm={wasm}");
        for adapter in adapters {
            let name = adapter
                .split_once('@')
                .and_then(|(_, rest)| rest.split_once('('))
                .unwrap()
                .0;
            let body = definition(&ir, name);
            assert!(
                body.lines().any(
                    |line| line.contains("call fastcc void @tz.fn.") && line.contains("ptr %v")
                ),
                "wasm={wasm}\n{body}"
            );
            assert!(
                body.contains("\n  ret %tz.record.Main.Duo %v"),
                "wasm={wasm}\n{body}"
            );
        }
        // The slot adapters of the instances of `Stepper` take a `Frame` and return one (or a tuple
        // with one) by value, and call the method with a slot.
        for method in ["step", "pair"] {
            let slots: Vec<_> = ir
                .lines()
                .filter(|line| {
                    line.starts_with("define internal ")
                        && line.contains("@\"tz.dyn.slot.Main.$instance.")
                        && line.contains(&format!(".{method}\"("))
                })
                .collect();
            assert_eq!(slots.len(), 2, "wasm={wasm} {method}");
            for slot in slots {
                assert!(
                    slot.contains("%tz.record.Types.Frame %a1)"),
                    "wasm={wasm}\n{slot}"
                );
                let name = slot
                    .split_once("@\"")
                    .unwrap()
                    .1
                    .split_once("\"(")
                    .unwrap()
                    .0;
                let body = definition(&ir, &format!("\"{name}\""));
                assert!(
                    body.lines().any(|line| line.contains("call fastcc ")
                        && line.contains("@tz.fn.Main.$instance.")
                        && line.contains(", ptr %v")),
                    "wasm={wasm}\n{body}"
                );
            }
        }
    }
}

/// A directory of this process that goes away with the test.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("tsuzuri-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The fixture writes down the order of its drops and compares the blocks that it allocates and
/// frees, for the four shapes of a function that gives its argument back, for the arguments of every
/// kind, function values, a class, an exception, and for up to 100,000 rounds of a self tail call. It
/// also runs the bodies of `IO` blocks that are called directly (PR66), closures that own what they
/// capture (PR65) and callbacks of `Array.fold` around such functions, the new values that are made in
/// the storage of an argument (the Copy fields of the old value stay readable), and the exceptions
/// that a `try` catches between the parts of a result, and a raise, a `return`, a `break` or a
/// `continue` in a later argument of a call, which drops the arguments that are finished in the
/// reverse order of their making whether they wait in a slot, are values or are locals that the call
/// takes whole. Its expected values were worked out by hand and, for the long loops, the blocks, the
/// new values and the exceptions, with a model of the functions in another language; none of them is
/// the output of a compiler. The same run in the other modes of the drop plan, which pass values as
/// before, has the same results.
#[test]
fn the_same_values_come_back_and_drop_in_the_same_order() {
    let root = Scratch::new("in-place-abi-run");
    for (name, text) in FILES {
        std::fs::write(root.path().join(name), text).unwrap();
    }
    let fast = cfg!(any(target_os = "macos", target_os = "linux"));
    let mut runs = vec![
        ("static", "-O0", vec!["--target", "native"]),
        ("static", "-O3", vec!["--target", "native"]),
        ("static", "-O0", vec!["--target", "wasm32"]),
        ("static", "-O3", vec!["--target", "wasm32"]),
        ("off", "-O0", vec!["--target", "native"]),
        ("audit", "-O3", vec!["--target", "native"]),
    ];
    if fast {
        runs.push(("static", "-O0", vec!["--backend", "fast"]));
    }
    for (mode, level, target) in runs {
        let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["test", level])
            .args(&target)
            .arg(root.path())
            .env("TSUZURI_CACHE_DIR", root.path().join("cache"))
            .env("TSUZURI_DROP_PLAN", mode)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("28 passed; 0 failed"),
            "{mode} {level} {target:?}\n{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
