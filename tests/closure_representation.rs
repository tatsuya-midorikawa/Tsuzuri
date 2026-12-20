//! Function values (PM02): the shape of their IR and the size model behind the layout limit.
use std::collections::BTreeSet;
use tsuzuri::driver::{BuildOptions, Emit, OptLevel, Project, Target};
use tsuzuri::{analyze, analyze_modules, llvm};

use crate::common::{CODE, platform};

/// Four kinds of function values: a function used as a value, a capture that fits a pointer, an
/// environment on the heap, and a partial application.
const MIX: &str = "def inc :: i64 -> i64
fn inc x = x + 1

def add3 :: i64 -> i64 -> i64 -> i64
fn add3 a b c = a + b + c

export def closure_mix :: i64 -> i64
fn closure_mix seed =
    let prefix = \"abc\"
    let plain: i64 -> i64 = inc
    let immediate: i64 -> i64 = \\x -> x + seed
    let heap: i64 -> i64 = \\x -> x + prefix.length
    let partial: i64 -> i64 = add3 seed 2
    let functions = [plain, immediate, heap, partial]
    let copy = functions
    let mut total: i64 = 0
    for f in copy do total = total + f 10
    total + functions[1] 0
";

/// The IR of the `Mix` program for a native or a wasm32 target, emitted twice to see that it is
/// deterministic.
fn mix_ir(wasm: bool) -> String {
    let module = analyze_modules(&[("Mix.tz", MIX), ("Main.tz", "Mix.closure_mix 5")]).unwrap();
    let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
    assert_eq!(
        ir,
        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
    );
    ir
}

/// The static descriptor `@tz.desc.<name>` with any Mach-O `section "__DATA_CONST,__const"`
/// suffix stripped (GA15), or `None`.
fn descriptor<'a>(ir: &'a str, name: &str) -> Option<&'a str> {
    let head = format!("@tz.desc.{name} = ");
    ir.lines().find(|line| line.starts_with(&head)).map(|line| {
        line.strip_suffix(", section \"__DATA_CONST,__const\"")
            .unwrap_or(line)
    })
}

/// The suffixes of the names after `prefix` of the lines that `lines` selects.
fn names<'a>(
    ir: &'a str,
    lines: impl Fn(&str) -> bool,
    prefix: &str,
    end: &str,
) -> BTreeSet<&'a str> {
    ir.lines()
        .filter(|line| lines(line))
        .filter_map(|line| line.split(prefix).nth(1))
        .map(|rest| &rest[..rest.find(end).unwrap()])
        .collect()
}

/// A record with `count` function-valued fields.
fn handlers(count: usize) -> String {
    let fields = (0..count)
        .map(|index| format!("f{index}: i64 -> i64"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("record Handlers {{ {fields} }}\nexport def probe :: i64 -> i64\nfn probe n = n\n")
}

/// The limit on an inline value (E1010) counts a function value as 32 bytes, an upper bound of the
/// size LLVM gives it. Shrinking the value does not lower the estimate: that would change which
/// programs are accepted (PM01 D4, PM02 P2-c), so 2,048 function values still fill the limit.
#[test]
fn the_layout_limit_counts_a_function_value_as_32_bytes() {
    analyze(&handlers(2048)).expect("2048 function values fit in 64 KiB");
    let error = analyze(&handlers(2049)).expect_err("one more does not");
    assert_eq!(error.code, "E1010", "{}", error.message);
}

#[test]
fn nested_fixed_arrays_of_function_values_count_the_same_estimate() {
    let table = |rows: usize| {
        format!(
            "record Tables {{ rows: [[i64 -> i64; 1024]; {rows}] }}\nexport def probe :: i64 -> i64\nfn probe n = n\n"
        )
    };
    analyze(&table(2)).expect("2 * 1024 * 32 bytes is exactly the limit");
    let error = analyze(&table(3)).expect_err("3 * 1024 * 32 bytes is over it");
    assert_eq!(error.code, "E1010", "{}", error.message);
}

/// Every adapter `@tz.apply.*` has one static descriptor, in its own block, and the descriptor
/// starts with it: the closure of each `(function, captures)` pair is built from it.
#[test]
fn closure_descriptors_pair_with_apply_functions() {
    for wasm in [false, true] {
        let ir = mix_ir(wasm);
        let applies = names(
            &ir,
            |line| line.starts_with("define internal "),
            "@tz.apply.",
            "(",
        );
        let descriptors = names(
            &ir,
            |line| line.starts_with("@tz.desc."),
            "@tz.desc.",
            " = ",
        );
        assert!(!applies.is_empty());
        assert_eq!(applies, descriptors, "wasm: {wasm}");
        for name in &descriptors {
            let head = format!(
                "@tz.desc.{name} = internal unnamed_addr constant %tz.closure.desc {{ ptr @tz.apply.{name}, "
            );
            assert!(ir.contains(&head), "{name}");
        }
        // A descriptor is a block of its own: the readers that split at blank lines find each
        // function at the start of a block.
        for block in ir.split("\n\n").filter(|block| block.contains("@tz.desc.")) {
            assert!(
                block.starts_with("@tz.desc.") || block.starts_with("define "),
                "{block}"
            );
            assert!(
                !block.starts_with("define ") || !block.contains("\n@tz.desc."),
                "{block}"
            );
        }
        assert!(ir.contains("%tz.closure.desc = type { ptr, ptr, ptr }\n"));
    }
}

/// A function value is a descriptor and an environment (PM02): it is built from `@tz.desc.*` and
/// its code is the first entry of the descriptor, which every reader loads right after taking the
/// descriptor out of the value. No instruction names a third or fourth field.
#[test]
fn closure_values_are_a_descriptor_and_an_environment() {
    for wasm in [false, true] {
        let ir = mix_ir(wasm);
        assert!(ir.contains("\n%tz.closure = type { ptr, ptr }\n"), "{ir}");
        let lines: Vec<&str> = ir.lines().collect();
        let (mut built, mut read) = (0, 0);
        for (position, line) in lines.iter().enumerate() {
            let line = line.trim();
            if line.contains("insertvalue %tz.closure ")
                || line.contains("extractvalue %tz.closure ")
            {
                let index: usize = line.rsplit(", ").next().unwrap().parse().unwrap();
                assert!(index < 2, "{line}");
            }
            if let Some((_, value)) =
                line.split_once("insertvalue %tz.closure zeroinitializer, ptr ")
            {
                let target = value.split(',').next().unwrap();
                let head = format!("{target} = internal unnamed_addr constant %tz.closure.desc ");
                assert!(ir.lines().any(|line| line.starts_with(&head)), "{line}");
                assert!(line.ends_with(", 0"), "{line}");
                built += 1;
            }
            if let Some((result, _)) = line.split_once(" = extractvalue %tz.closure ")
                && line.ends_with(", 0")
            {
                let next = lines[position + 1].trim();
                assert!(
                    next.ends_with(&format!(" = load ptr, ptr {result}"))
                        || next.contains(&format!(
                            " = getelementptr inbounds %tz.closure.desc, ptr {result}, i32 0, i32 "
                        )),
                    "{line}\n{next}"
                );
                read += 1;
            }
        }
        assert!(
            built > 0 && read > 0,
            "wasm: {wasm}: {built} built, {read} read"
        );
    }
}

/// A descriptor keeps its adapter alive, which takes away LLVM's bonus for inlining the last call of a
/// local function; so that a known closure still folds, native code inlines the adapter and the worker
/// of a lambda into the call (PM02). Specialized workers, tzroutine bodies, and ordinary functions are
/// left to LLVM, and so is every function on WebAssembly, where the attribute made programs 30 to 50 %
/// larger.
/// A worker that several calls name is left to LLVM too (`a_lambda_that_several_calls_name_...`).
#[test]
fn native_adapters_and_lambda_workers_inline_into_known_calls() {
    for wasm in [false, true] {
        let ir = mix_ir(wasm);
        let defined = |marker: &'static str| {
            ir.lines()
                .filter(move |line| line.starts_with("define internal ") && line.contains(marker))
                .collect::<Vec<_>>()
        };
        let adapters = defined("@tz.apply.");
        let lambdas = defined("@tz.fn.$lambda.");
        assert!(adapters.len() > 3 && lambdas.len() >= 2, "wasm: {wasm}");
        for line in adapters {
            assert_eq!(line.contains(" nounwind alwaysinline {"), !wasm, "{line}");
        }
        for line in lambdas {
            assert_eq!(line.contains(" alwaysinline"), !wasm, "{line}");
        }
        for line in defined("@tz.fn.Mix.") {
            assert!(!line.contains("alwaysinline"), "{line}");
        }
    }
}

/// What a descriptor names depends on the kind of closure, and on the target: a capture that
/// fits a pointer is stored in the environment slot itself, which a wasm32 `i64` does not.
#[test]
fn closure_descriptors_name_what_each_kind_of_closure_needs() {
    let native = mix_ir(false);
    let wasm = mix_ir(true);
    let expect = |ir: &str, name: &str, clone: &str, drop: &str| {
        let line = descriptor(ir, name).unwrap_or_else(|| panic!("{name}\n{ir}"));
        assert!(
            line.ends_with(&format!("ptr {clone}, ptr {drop} }}")),
            "{name}: {line}"
        );
    };
    // A function used as a value owns nothing.
    expect(&native, "Mix.inc.0", "null", "null");
    expect(&wasm, "Mix.inc.0", "null", "null");
    // One captured `i64` is its own copy on a 64-bit target, which owns nothing, and a heap
    // environment on wasm32.
    expect(&native, "Mix.add3.1", "null", "null");
    expect(
        &wasm,
        "Mix.add3.1",
        "@tz.env.clone.Mix.add3.1",
        "@tz.env.drop.Mix.add3.1",
    );
    // Two captures are always a heap environment.
    for ir in [&native, &wasm] {
        expect(
            ir,
            "Mix.add3.2",
            "@tz.env.clone.Mix.add3.2",
            "@tz.env.drop.Mix.add3.2",
        );
    }
}

/// The number of closures built with a capture stored in the environment slot itself, and with an
/// environment on the heap, in `ir`. A closure whose descriptor has no drop entry is left alone by
/// `@tz.closure.clone` and `@tz.closure.drop` (PM02 P2-b), so it must own nothing: the only ones
/// without a drop entry are a closure with no captures (its environment is null) and a capture
/// stored in the slot.
fn closures_built(ir: &str) -> (usize, usize) {
    let lines: Vec<&str> = ir.lines().collect();
    let (mut immediate, mut owned) = (0, 0);
    for (position, line) in lines.iter().enumerate() {
        let Some((_, target)) =
            line.split_once("insertvalue %tz.closure zeroinitializer, ptr @tz.desc.")
        else {
            continue;
        };
        let name = target.split(',').next().unwrap();
        let count: usize = name.rsplit('.').next().unwrap().parse().unwrap();
        let without_drop = descriptor(ir, name).unwrap().ends_with(", ptr null }");
        let environment = lines[position + 1]
            .split(", ptr ")
            .nth(1)
            .and_then(|rest| rest.split(',').next())
            .unwrap_or_else(|| panic!("{}", lines[position + 1]));
        if count == 0 {
            assert_eq!(environment, "null", "{line}");
            assert!(without_drop, "{name}");
            continue;
        }
        let made = lines[..position]
            .iter()
            .rev()
            .take_while(|line| !line.starts_with("define "))
            .find(|line| line.trim_start().starts_with(&format!("{environment} = ")))
            .unwrap_or_else(|| panic!("{environment} in {line}"));
        let stored_in_the_slot = made.contains(" = inttoptr ");
        assert_eq!(stored_in_the_slot, without_drop, "{name}: {made}");
        if without_drop {
            immediate += 1;
        } else {
            owned += 1;
        }
    }
    (immediate, owned)
}

#[test]
fn only_immediate_closures_have_an_environment_without_a_drop_entry() {
    for wasm in [false, true] {
        let (immediate, owned) = closures_built(&mix_ir(wasm));
        assert!(owned > 0, "wasm: {wasm}");
        // A 64-bit capture fits the environment slot of a native pointer, not of wasm32's.
        assert_eq!(immediate > 0, !wasm, "wasm: {wasm}");
    }
}

/// An option of a function value stores no tag (PM02): it is the function value, `None` is the zero
/// value, and the case is read from the descriptor, which only `None` leaves null. This holds on
/// every target, because a descriptor is static data and never at address 0.
#[test]
fn an_option_of_a_function_value_is_the_function_value() {
    let source = "export def optional :: i64 -> i64
fn optional n =
    let callback: Maybe<i64 -> i64> = if n > 0 then Maybe.Some (\\x -> x + n) else Maybe.None
    match callback with
    | Some f -> f 1
    | None -> -1
";
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        let body = ir
            .split("\n\n")
            .flat_map(|block| block.split("\n}\n"))
            .find(|block| block.contains("define internal fastcc i64 @tz.fn.Main.optional("))
            .unwrap();
        assert!(
            body.contains("phi %tz.closure [") && body.contains("[ zeroinitializer, %"),
            "wasm: {wasm}\n{body}"
        );
        assert!(
            body.contains(" = icmp eq ptr ") && body.contains(", null"),
            "{body}"
        );
        assert!(!body.contains("tz.union"), "{body}");
        assert!(
            !ir.contains("tz.union.Maybe.Maybe[fn["),
            "no union type of its own"
        );
    }
}

/// A tzroutine body is never cloned, and a function that borrows owned captures is not cloned
/// either: neither descriptor names a clone function, which does not exist.
#[test]
fn tzroutine_bodies_and_owned_captures_have_no_clone_entry() {
    let source = "extern def drop_log :: i64 -> unit
record Resource { id: i64, name: string }
instance Drop<Resource> { fn drop value = drop_log value.id }
def make :: i64 -> Resource = \\id -> Resource { id: id, name: \"r\" }
export def owned :: i64 -> i64
fn owned n =
    let held = make n
    let add = Owned.function (\\amount -> amount + held.id)
    tzroutine { drop_log (n + 1) }
    Owned.call (ref add) 1
";
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        let (_, owned) = closures_built(&ir);
        assert!(owned > 0, "wasm: {wasm}");
        assert!(!ir.contains("@tz.env.clone.$once."), "{ir}");
        assert!(!ir.contains("@tz.env.clone.$lambda."), "{ir}");
        let mut seen = (false, false);
        for line in ir.lines().filter(|line| line.starts_with("@tz.desc.")) {
            let name = line["@tz.desc.".len()..].split(' ').next().unwrap();
            if name.starts_with("$once.") && !name.ends_with(".0") {
                seen.0 = true;
                assert!(
                    line.contains(", ptr null, ptr @tz.env.drop.$once."),
                    "{line}"
                );
            }
            if name.starts_with("$lambda.") && line.contains("@tz.env.drop.") {
                seen.1 = true;
                assert!(
                    line.contains(", ptr null, ptr @tz.env.drop.$lambda."),
                    "{line}"
                );
            }
        }
        assert_eq!(seen, (true, true), "wasm: {wasm}\n{ir}");
    }
}

/// A lambda without captures and a body that LLVM cannot fold (each step divides by the argument),
/// called from `calls` places: a known closure of that kind is called by name.
fn many_calls(calls: usize) -> String {
    let mut body = String::from("    let f: i64 -> i64 = \\x ->\n        let v0 = x * 3 + 1\n");
    for index in 1..40 {
        body += &format!(
            "        let v{index} = v{} / (x + {}) + v{} % (x + {})\n",
            index - 1,
            index + 1,
            index - 1,
            index + 4
        );
    }
    body += "        v39\n";
    let sum = (0..calls)
        .map(|call| format!("f (seed + {call})"))
        .collect::<Vec<_>>()
        .join(" + ");
    format!("export def many :: i64 -> i64\nfn many seed =\n{body}    {sum}\n")
}

/// The `define` lines of the closure functions: adapters and the workers of lambdas.
fn closure_definitions(ir: &str) -> Vec<&str> {
    ir.lines()
        .filter(|line| {
            line.starts_with("define internal ")
                && (line.contains("@tz.apply.") || line.contains("@tz.fn.$lambda."))
        })
        .collect()
}

/// `alwaysinline` copies the body of a worker into every call that names it. A lambda that the program
/// calls from several places keeps its worker out of that rule, so that the code does not grow with the
/// number of calls; the adapters, which hold no body, keep it.
#[test]
fn a_lambda_that_several_calls_name_is_not_forced_inline() {
    for wasm in [false, true] {
        for (calls, forced) in [(1, true), (2, false), (24, false)] {
            let module = analyze(&many_calls(calls))
                .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            let definitions = closure_definitions(&ir);
            let (workers, adapters): (Vec<&str>, Vec<&str>) = definitions
                .into_iter()
                .partition(|line| line.contains("@tz.fn.$lambda."));
            let context = format!("wasm: {wasm}, calls: {calls}");
            assert_eq!(workers.len(), 1, "{context}\n{ir}");
            assert!(!adapters.is_empty(), "{context}");
            assert_eq!(
                workers[0].contains(" alwaysinline"),
                forced && !wasm,
                "{context}: {}",
                workers[0]
            );
            for adapter in adapters {
                assert_eq!(
                    adapter.contains(" alwaysinline"),
                    !wasm,
                    "{context}: {adapter}"
                );
            }
        }
    }
}

fn scratch(name: &str) -> std::path::PathBuf {
    let directory =
        std::env::temp_dir().join(format!("tsuzuri-closure-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn build_with(
    project: &Project,
    output: &std::path::Path,
    target: Target,
    emit: Emit,
    level: OptLevel,
) {
    let module = project.analyze().unwrap();
    tsuzuri::driver::build(
        &module,
        project,
        output,
        BuildOptions {
            target,
            emit,
            optimization: level,
            cache: false,
            ..BuildOptions::default()
        },
    )
    .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
}

/// The attribute belongs to the speed levels `-O1` to `-O3` of a native build: `-O0` and the size
/// levels leave the inlining of known closures to the compiler (PM02), and WebAssembly never has it.
#[test]
fn closures_are_forced_inline_at_the_speed_levels_of_a_native_build_only() {
    let directory = scratch("levels");
    // Pass `f` through an `@inline(never)` helper so the closure adapter stays emitted even when
    // typed-AST simplification resolves the two direct calls to `f`.
    let source = format!(
        "@inline(never)\ndef call_dyn :: (i64 -> i64) -> i64 -> i64 = \\g x -> g x\n{}",
        many_calls(2).replace(
            "    f (seed + 0) + f (seed + 1)\n",
            "    f (seed + 0) + f (seed + 1) + call_dyn f seed\n"
        )
    );
    std::fs::write(directory.join("Main.tz"), source).unwrap();
    let project = Project::load(&directory).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for level in [
            OptLevel::O0,
            OptLevel::O1,
            OptLevel::O2,
            OptLevel::O3,
            OptLevel::Os,
            OptLevel::Oz,
        ] {
            let output = directory.join("levels.ll");
            build_with(&project, &output, target, Emit::Llvm, level);
            let ir = std::fs::read_to_string(&output).unwrap();
            let definitions = closure_definitions(&ir);
            assert!(definitions.len() >= 2, "{ir}");
            let forced = definitions
                .iter()
                .filter(|line| line.contains(" alwaysinline"))
                .count();
            let expected = target == Target::Native
                && matches!(level, OptLevel::O1 | OptLevel::O2 | OptLevel::O3);
            // The adapters keep it; the worker of this lambda has two calls and loses it.
            assert_eq!(
                forced,
                if expected { definitions.len() - 1 } else { 0 },
                "{target:?} {level:?}\n{definitions:#?}"
            );
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// What the attribute cost: a lambda of 40 steps called from 24 places was 24 copies of the body, 4.5 times
/// the code at `-O3` and `-Oz` and 16 times at `-O0`. The object must grow with the calls only, whichever
/// the level.
#[test]
fn the_object_of_a_lambda_called_from_many_places_grows_with_the_calls_only() {
    let directory = scratch("growth");
    let mut sizes = Vec::new();
    for (calls, name) in [(2, "few"), (24, "many")] {
        let source = directory.join(name);
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("Main.tz"), many_calls(calls)).unwrap();
        let project = Project::load(&source).unwrap();
        for level in [OptLevel::O0, OptLevel::O3, OptLevel::Oz] {
            let object = source.join(format!("{level:?}.o"));
            build_with(&project, &object, Target::Native, Emit::Object, level);
            sizes.push((calls, level, std::fs::metadata(&object).unwrap().len()));
        }
    }
    for level in [OptLevel::O0, OptLevel::O3, OptLevel::Oz] {
        let size = |calls: usize| {
            sizes
                .iter()
                .find(|(c, l, _)| *c == calls && *l == level)
                .unwrap()
                .2
        };
        // Twenty-two more calls cost a call and its relocation each, not a copy of the body.
        assert!(
            size(24) < size(2) + 4096,
            "{level:?}: {} bytes with 2 calls, {} with 24",
            size(2),
            size(24)
        );
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// PB33: functions that are only called directly emit no `@tz.apply.*`, `@tz.env.*`, or
/// `@tz.desc.*` adapters; partially applying or passing a function as a value emits them on demand.
#[test]
fn direct_only_functions_omit_closure_adapters() {
    let direct_only = "\
private def mix3 :: i64 -> i64 -> i64 -> i64
fn mix3 a b c = a * 3 + b * 2 + c

def pub3 :: i64 -> i64 -> i64 -> i64
fn pub3 a b c = mix3 a b c + 1

def rec fact :: i64 -> i64 -> i64
fn rec fact n acc = if n <= 1 then acc else fact (n - 1) (acc * n)

export def run :: i64 -> i64
fn run x =
    let arr = new [i64](4, \\i -> i * x)
    pub3 x 2 3 + fact 5 1 + arr[1]
";
    let direct_module = analyze(direct_only).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&direct_module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&direct_module, llvm::Entry::Library, wasm).unwrap(),
            "deterministic IR (wasm: {wasm})"
        );
        assert!(
            ir.lines()
                .any(|line| line.starts_with("define ") && line.contains("@tz.fn.Main.mix3("))
        );
        assert!(
            ir.lines()
                .any(|line| line.starts_with("define ") && line.contains("@tz.fn.Main.pub3("))
        );
        assert!(
            ir.lines()
                .any(|line| line.starts_with("define ") && line.contains("@tz.fn.Main.fact("))
        );
        assert!(
            ir.lines()
                .any(|line| line.starts_with("define ") && line.contains("@tz_run("))
        );
        assert!(!ir.contains("@tz.apply."), "wasm: {wasm}\n{ir}");
        assert!(!ir.contains("@tz.env."), "wasm: {wasm}\n{ir}");
        assert!(!ir.contains("@tz.desc."), "wasm: {wasm}\n{ir}");
    }

    let with_values = "\
private def mix3 :: i64 -> i64 -> i64 -> i64
fn mix3 a b c = a * 3 + b * 2 + c

def pub3 :: i64 -> i64 -> i64 -> i64
fn pub3 a b c = mix3 a b c + 1

def rec fact :: i64 -> i64 -> i64
fn rec fact n acc = if n <= 1 then acc else fact (n - 1) (acc * n)

def apply3 :: (i64 -> i64 -> i64 -> i64) -> i64 -> i64 -> i64 -> i64
fn apply3 f a b c = f a b c

export def run :: i64 -> i64
fn run x =
    let partial = pub3 x 2
    partial 3 + apply3 mix3 x 2 3 + fact 5 1
";
    let values_module = analyze(with_values).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&values_module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&values_module, llvm::Entry::Library, wasm).unwrap(),
            "deterministic IR (wasm: {wasm})"
        );
        assert!(ir.contains("@tz.apply.Main.pub3.2("), "wasm: {wasm}");
        assert!(ir.contains("@tz.desc.Main.pub3.2 = "), "wasm: {wasm}");
        assert!(ir.contains("@tz.apply.Main.mix3.0("), "wasm: {wasm}");
        assert!(ir.contains("@tz.desc.Main.mix3.0 = "), "wasm: {wasm}");
        assert!(!ir.contains("@tz.apply.Main.fact."), "wasm: {wasm}");
        assert!(!ir.contains("@tz.desc.Main.fact."), "wasm: {wasm}");
        assert!(!ir.contains("@tz.apply.Main.apply3."), "wasm: {wasm}");
        assert!(!ir.contains("@tz.apply.Main.run."), "wasm: {wasm}");
    }
}

/// PB33 + PB07: split codegen units emit cross-module closure adapters on demand without perturbing
/// unrelated module units.
#[test]
fn split_units_handle_on_demand_adapters_across_modules() {
    let helper = "def add3 :: i64 -> i64 -> i64 -> i64\nfn add3 a b c = a + b + c\n";
    let other = "def keep :: i64 -> i64\nfn keep x = x * 7\n";
    let main_direct = "Helper.add3 1 2 3 + Other.keep 4\n";
    let main_partial = "let f = Helper.add3 1 2\nf 3 + Other.keep 4\n";
    let options = llvm::EmitOptions {
        entry: llvm::Entry::Console,
        wasm: false,
        wasm_simd128: false,
        debug_output: false,
        runtime_objects: true,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    };
    let module_names = &["Helper", "Main", "Other"];
    let direct_mod = analyze_modules(&[
        ("Helper.tz", helper),
        ("Other.tz", other),
        ("Main.tz", main_direct),
    ])
    .unwrap();
    let partial_mod = analyze_modules(&[
        ("Helper.tz", helper),
        ("Other.tz", other),
        ("Main.tz", main_partial),
    ])
    .unwrap();
    let direct_units = llvm::emit_units(
        &direct_mod,
        options,
        module_names,
        llvm::split::SplitOptions::default(),
        true,
    )
    .unwrap()
    .unwrap();
    let partial_units = llvm::emit_units(
        &partial_mod,
        options,
        module_names,
        llvm::split::SplitOptions::default(),
        true,
    )
    .unwrap()
    .unwrap();
    assert!(
        direct_units
            .iter()
            .all(|unit| !unit.text.contains("tz.apply.Helper.add3")),
        "direct-only build must not emit adapters for Helper.add3"
    );
    let helper_partial = partial_units
        .iter()
        .find(|unit| unit.name == "m.Helper")
        .unwrap();
    assert!(
        helper_partial
            .text
            .contains("define hidden i64 @tz.apply.Helper.add3.2("),
        "{}",
        helper_partial.text
    );
    let other_direct = direct_units
        .iter()
        .find(|unit| unit.name == "m.Other")
        .unwrap();
    let other_partial = partial_units
        .iter()
        .find(|unit| unit.name == "m.Other")
        .unwrap();
    assert_eq!(
        other_direct.text, other_partial.text,
        "unrelated module unit stays byte-for-byte identical"
    );
}

#[test]
fn pr55_drop_captures_and_escaping_partial_applications() {
    use tsuzuri::driver::{TestOptions, run_tests};

    let source = r#"
record Tracked {
    id: i64,
    counter: Arc<Atomic<i64>>
}

instance Drop<Tracked> {
    fn drop value =
        let _ = Atomic.fetch_add (Arc.get (ref value.counter)) value.id
        ()
}

def apply2 :: (i64 -> i64 -> i64) -> i64 -> i64 -> i64
fn apply2 f a b = f a b

def make_partial :: i64 -> i64 -> (i64 -> i64)
fn make_partial base scale =
    let xs = [base, scale]
    \x -> x * xs[1] + xs[0]

def add_three :: i64 -> i64 -> i64 -> i64
fn add_three a b c = a * 100 + b * 10 + c

def escape_partial :: i64 -> (i64 -> i64)
fn escape_partial a = add_three a 2

test "owned and Drop captures in piped HOF drop exactly once" =
    let drops = Arc.new (Atomic.create 0)
    let res = {
        let t = Arc.new (Tracked { id: 17, counter: Arc.share (ref drops) });
        let v = Vec.of_array [10, 20, 30];
        let out =
            Iter.range 0 3
            |> Iter.fold (\acc i -> Vec.push_owned (i * 10 + (Arc.get (ref t)).id) acc) v;
        out[0] + out[1] + out[2] + out[3] + out[4] + out[5]
    }
    // [10, 20, 30, 17, 27, 37] => sum = 141
    assert (res == 141)
    assert (Atomic.load (Arc.get (ref drops)) == 17)

test "escaping partial applications keep valid heap closures" =
    let f = make_partial 5 3
    let g = escape_partial 4
    let r1 = 10 |> f
    let r2 = 7 |> g
    let r3 = 2 |> apply2 (\a b -> f a + g b) 4
    assert (r1 == 35)
    assert (r2 == 427)
    assert (r3 == (4 * 3 + 5) + (400 + 20 + 2))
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
}

/// Calls of function values that own what they captured. The bodies of `pushes` and `sums` consume it.
const CALLS: &str = "record Work { run: i64 -> Vec<i64>, data: [i64] }
record Named { run: i64 -> Vec<i64>, name: string }
def pushes :: i64 -> (i64 -> Vec<i64>) = \\n ->
    let items = Vec.of_array [n]
    \\x -> Vec.push_owned x items
def sums :: i64 -> (i64 -> i64 -> Vec<i64>) = \\n ->
    let items = Vec.of_array [n]
    \\x y -> Vec.push_owned (x + y) items
def once :: own (i64 -> Vec<i64>) -> Vec<i64> = \\f -> f 1
def piped :: own (i64 -> Vec<i64>) -> Vec<i64> = \\f -> 1 |> f
def curried :: own (i64 -> i64 -> Vec<i64>) -> Vec<i64> = \\f -> f 1 2
def twice :: own (i64 -> Vec<i64>) -> (Vec<i64> * Vec<i64>) = \\f -> (f 1, f 2)
def looped :: own (i64 -> Vec<i64>) -> i64 -> i64 = \\f n ->
    let mut sum = 0
    for i in 0 ..< n do sum = sum + Vec.len (ref (f i))
    sum
def after_loop :: own (i64 -> Vec<i64>) -> i64 -> Vec<i64> = \\f n ->
    let mut sum = 0
    for i in 0 ..< n do sum = sum + Vec.len (ref (f i))
    f sum
def field :: own Work -> Vec<i64> = \\w -> w.run 1
def last_field :: own Work -> Vec<i64> = \\w -> w.run w.data[0]
def named_field :: own Named -> Vec<i64> = \\w -> w.run 1
def lent :: ref Work -> Vec<i64> = \\w -> w.run 1
def framed :: i64 -> bool -> i64 = \\n up ->
    let m = n * n
    let f = if up then \\x -> x + m * n else \\x -> x * m - n
    f 10
";

/// The body of `Main.<name>`, and for each call of a function value in it whether it borrows the
/// value.
fn calls(ir: &str, name: &str) -> (String, Vec<bool>) {
    let start = ir.find(&format!("@tz.fn.Main.{name}(")).unwrap();
    let start = ir[..start].rfind("define internal ").unwrap();
    let body = &ir[start..start + ir[start..].find("\n}\n").unwrap()];
    let borrows = body
        .lines()
        .filter_map(|line| line.split_once(", i1 ")?.1.strip_suffix(')'))
        .map(|borrow| borrow == "true")
        .collect();
    (body.to_owned(), borrows)
}

/// A call consumes the function value that it reads for the last time (PR65): the adapter moves the
/// captures into the body, nothing copies the environment, and the caller has nothing left to drop.
/// Any earlier call, and a call in a loop of a value from outside of it, borrows the value.
#[test]
fn a_call_consumes_a_function_value_at_its_last_use() {
    let module = analyze(CALLS).unwrap();
    // Whoever holds an owner of an `Arc` sees when the environment that captured another one goes.
    let watched = analyze(&format!(
        "{CALLS}def owners :: ref Arc<i64> -> i64 = \\a -> Arc.strong_count a\n"
    ))
    .unwrap();
    for (wasm, windows) in CODE {
        let _platform = platform(windows);
        let kind = format!("wasm={wasm} windows={windows}");
        // The audit of the drop plan keeps the drops that this test counts.
        let emit = |module| {
            let options = llvm::EmitOptions {
                entry: llvm::Entry::Library,
                wasm,
                wasm_simd128: false,
                debug_output: false,
                runtime_objects: false,
                allocator: llvm::Allocator::System,
                f16: llvm::F16Path::Soft,
            };
            llvm::emit_with_drop_plan(module, options, llvm::DropPlanMode::Static).unwrap()
        };
        let (ir, watched) = (emit(&module), emit(&watched));
        assert_eq!(ir, emit(&module));
        for (name, borrows) in [
            ("once", &[false][..]),
            ("piped", &[false]),
            ("curried", &[false, false]),
            ("twice", &[true, false]),
            ("after_loop", &[true, false]),
            ("field", &[false]),
        ] {
            let (body, calls) = self::calls(&ir, name);
            assert_eq!(calls, borrows, "{name} {kind}\n{body}");
            for copy_or_drop in ["@tz.env.clone.", "@tz.closure.clone", "@tz.closure.drop"] {
                assert!(!body.contains(copy_or_drop), "{name} {kind}\n{body}");
            }
        }
        // The rest of the record still drops.
        assert_eq!(calls(&ir, "field").0.matches("@tz.free(").count(), 1);
        for name in ["looped", "last_field", "named_field", "lent"] {
            let (body, calls) = calls(&ir, name);
            assert_eq!(calls, [true], "{name} {kind}\n{body}");
        }
        // The environment of a closure that only reads is in the frame, and the call lends it. A heap
        // environment has the call to itself: it consumes the environment, and nothing is left to drop.
        let (body, calls) = calls(&ir, "framed");
        assert_eq!(calls, [!windows], "framed {kind}\n{body}");
        assert_eq!(
            body.contains("@tz.alloc("),
            windows,
            "framed {kind}\n{body}"
        );
        let mut absent = vec!["@tz.env.clone.", "@tz.closure.clone"];
        if windows {
            absent.push("@tz.closure.drop");
        }
        for name in absent {
            assert!(!body.contains(name), "framed {kind}\n{body}");
        }
        for (name, borrows) in [
            ("once", &[true][..]),
            ("piped", &[true]),
            ("curried", &[true, false]),
            ("twice", &[true, true]),
            ("after_loop", &[true, true]),
            ("field", &[true]),
        ] {
            let (body, calls) = self::calls(&watched, name);
            assert_eq!(calls, borrows, "watched {name} {kind}\n{body}");
        }
    }
}

/// A call reads its function before the arguments and applies it after the first one. If that argument
/// moves what holds the function, or a later argument what a callback argument borrows, one of them is
/// a copy.
#[test]
fn an_argument_does_not_free_the_function_of_its_call() {
    let prelude = "record Named { run: i64 -> i64, name: string, data: [i64] }
def apply :: own (i64 -> i64) -> i64 -> i64 = \\f x -> f x
def wrap :: own (i64 -> i64) -> (i64 -> i64) = \\f -> \\x -> f (x + 1)
def length :: own Named -> i64 = \\n -> n.name.length
def shared :: own Arc<Named> -> i64 = \\n -> n.name.length
def first :: own [i64 -> i64] -> i64 = \\fs -> fs[0] 1
def scaled :: own [i64] -> i64 -> i64 = \\items x -> items[x]
def same :: ref Named -> ref Named = \\n -> n
record Stage { step: i64 -> i64 -> i64, data: [i64] }
def size :: own Stage -> i64 = \\s -> s.data.length
def second :: own (i64 -> i64 -> i64) -> i64 = \\f -> f 1 2
def both :: own (i64 -> i64) -> own (i64 -> i64) -> i64 = \\f g -> f 1 + g 2
";
    for (source, copied) in [
        // The argument gets the copy, and the function stays where it is.
        (
            "own (i64 -> i64) -> i64 = \\f -> f ((wrap f) 1)",
            "@tz.closure.clone(",
        ),
        (
            "own [i64 -> i64] -> i64 = \\fs -> fs[0] (first fs)",
            "@tz.alloc(",
        ),
        // A value that is not Copy moves, so the call copies the function out of it.
        (
            "own Named -> i64 = \\n -> n.run (length n)",
            "@tz.closure.clone(",
        ),
        (
            "own Named -> i64 = \\n -> (same (ref n)).run (length n)",
            "@tz.closure.clone(",
        ),
        (
            "own Arc<Named> -> i64 = \\n -> n.run (shared n)",
            "@tz.closure.clone(",
        ),
        (
            "own Named -> i64 = \\n -> (scaled n.data) (length n)",
            "@tz.alloc(",
        ),
    ] {
        let module = analyze(&format!("{prelude}def f :: {source}\n")).unwrap();
        for (wasm, windows) in CODE {
            let _platform = platform(windows);
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            let (body, _) = calls(&ir, "f");
            assert!(
                body.contains(copied),
                "{source} wasm={wasm} windows={windows}\n{body}"
            );
        }
    }
    for (source, borrowed) in [
        // No argument moves the part of the holder where the function is.
        (
            "own (i64 -> i64) -> i64 = \\f -> f (f 1)",
            &[true, true][..],
        ),
        ("own Named -> i64 = \\n -> n.run n.name.length", &[true]),
        (
            "own Named -> i64 = \\n -> n.run (n.run n.data[0])",
            &[true, true],
        ),
        // The first application borrows the function, and the second argument moves it or its holder.
        (
            "own (i64 -> i64 -> i64) -> i64 = \\f -> f 1 (second f)",
            &[true, false],
        ),
        (
            "own Stage -> i64 = \\s -> s.step 1 (size s)",
            &[true, false],
        ),
        (
            "own [i64 -> i64 -> i64] -> i64 = \\fs -> fs[0] 1 (Array.len (ref fs))",
            &[true, false],
        ),
        // Every call uses the closure where it is.
        (
            "own [i64] -> i64 = \\xs -> { let g = \\x -> xs[x]; apply g (apply g 1) }",
            &[],
        ),
        (
            "own [i64] -> i64 = \\xs -> { let g = \\x -> xs[x]; both g g }",
            &[],
        ),
        (
            "own [i64] -> i64 = \\xs -> { let g = \\x -> xs[x]; both g (\\x -> g (x + 1)) }",
            &[],
        ),
        (
            "own [i64] -> i64 = \\xs -> { let g = \\x y -> xs[x] + y; g 1 (second g) }",
            &[],
        ),
    ] {
        let module = analyze(&format!("{prelude}def f :: {source}\n")).unwrap();
        for (wasm, windows) in CODE {
            let _platform = platform(windows);
            let kind = format!("wasm={wasm} windows={windows}");
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            let (body, borrows) = calls(&ir, "f");
            assert_eq!(borrows, borrowed, "{source} {kind}\n{body}");
            for copy in ["@tz.closure.clone", "@tz.env.clone."] {
                assert!(!body.contains(copy), "{source} {kind}\n{body}");
            }
        }
    }
}
