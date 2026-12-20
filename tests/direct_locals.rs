//! PB16: an immutable binding of a register type is its SSA value. A binding that is assigned or
//! lent, that owns something, or that a debugger shows keeps a slot in the entry block.

use tsuzuri::trap::TrapSource;
use tsuzuri::{analyze, llvm};

fn emit(source: &str, wasm: bool) -> String {
    let module = analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    let first = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
    assert_eq!(
        first,
        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
    );
    first
}

fn body_of<'a>(ir: &'a str, name: &str) -> &'a str {
    ir.split_once(&format!("@tz.fn.Main.{name}("))
        .unwrap_or_else(|| panic!("missing {name}"))
        .1
        .split("\n}")
        .next()
        .unwrap()
}

/// The body of `name` in the native IR; the WebAssembly IR has the same slots.
fn function_ir(source: &str, name: &str) -> String {
    let native = body_of(&emit(source, false), name).to_owned();
    let wasm = emit(source, true);
    assert_eq!(slots(&native), slots(body_of(&wasm, name)), "{source}");
    native
}

/// The types of the slots of `body`, in order.
fn slots(body: &str) -> Vec<&str> {
    body.lines()
        .filter_map(|line| line.split_once(" = alloca ")?.1.strip_suffix(", align 16"))
        .collect()
}

/// The name of the value that the one line holding `text` defines.
fn defined<'a>(body: &'a str, text: &str) -> &'a str {
    let mut lines = body.lines().filter(|line| line.contains(text));
    let line = lines
        .next()
        .unwrap_or_else(|| panic!("no `{text}`\n{body}"));
    assert!(lines.next().is_none(), "several `{text}`\n{body}");
    line.split_once(" = ").unwrap().0.trim()
}

fn has_line(body: &str, text: &str) -> bool {
    body.lines()
        .any(|line| line.trim().split(", !").next().unwrap().ends_with(text))
}

#[test]
fn immutable_register_bindings_and_parameters_have_no_slot() {
    let body = function_ir(
        "def f :: i64 -> i64 -> i64\nfn f a b = { let x = a + b; let y = x * a; y - x }",
        "f",
    );
    assert!(slots(&body).is_empty(), "{body}");
    assert!(
        !body.contains("load ") && !body.contains("store "),
        "{body}"
    );
    // Each use names the value of its binding: the parameters and the two results.
    let x = defined(&body, "add i64 %arg0, %arg1");
    let y = defined(&body, &format!("mul i64 {x}, %arg0"));
    let result = defined(&body, &format!("sub i64 {y}, {x}"));
    assert!(has_line(&body, &format!("ret i64 {result}")), "{body}");
}

#[test]
fn every_register_type_is_held_as_a_value() {
    for (ty, value) in [
        ("i8", "a"),
        ("i64u", "a"),
        ("i128", "a"),
        ("f32", "a"),
        ("f64", "a"),
        ("bool", "a"),
        ("char", "a"),
        ("unit", "a"),
        ("&i64", "a"),
        ("&mut i64", "a"),
    ] {
        let source = format!("def f :: {ty} -> {ty}\nfn f a = {{ let x = {value}; x }}");
        let body = function_ir(&source, "f");
        assert!(slots(&body).is_empty(), "{ty}\n{body}");
        assert!(
            has_line(&body, " %arg0"),
            "{ty}: the result is the parameter\n{body}"
        );
    }
    // A literal is the value of its binding, and a use of the binding is the literal.
    let body = function_ir(
        "def f :: i64 -> i64\nfn f a = { let five = 5; a + five }",
        "f",
    );
    assert!(slots(&body).is_empty(), "{body}");
    defined(&body, "add i64 %arg0, 5");
}

#[test]
fn bindings_that_need_an_address_keep_their_slot() {
    // Assigned.
    let body = function_ir(
        "def f :: i64 -> i64\nfn f a = { let mut x = a; x = x + 1; x }",
        "f",
    );
    assert_eq!(slots(&body), ["i64"], "{body}");
    // An assigned parameter.
    let body = function_ir("def f :: i64 -> i64\nfn f mut a = { a = a + 1; a }", "f");
    assert_eq!(slots(&body), ["i64"], "{body}");
    // Lent: the borrow passes the address of the slot, and the other use reads the same slot.
    let body = function_ir(
        "def read :: &i64 -> i64\nfn read r = *r\ndef f :: i64 -> i64\nfn f a = { let y = a * 2; read (&y) + y }",
        "f",
    );
    assert_eq!(slots(&body), ["i64"], "{body}");
    let slot = defined(&body, " = alloca i64");
    assert!(
        body.contains(&format!("call fastcc i64 @tz.fn.Main.read(ptr {slot})")),
        "{body}"
    );
    // Captured: each closure reads the capture from its slot, which keeps the two branches of the
    // `if` apart for LLVM (`escape::addressed_locals`).
    // (The native body: a WebAssembly closure keeps a 64-bit capture in an environment of its own.)
    let source = "def f :: i64 -> i64 -> i64\nfn f a b = { let offset = a * 2; let g: i64 -> i64 = if b == 0 then \\x -> x + offset else \\x -> x - offset; g b }";
    emit(source, true);
    let native = emit(source, false);
    let body = body_of(&native, "f");
    assert_eq!(slots(body), ["i64", "%tz.closure"], "{body}");
    let slot = defined(body, " = alloca i64");
    assert_eq!(
        body.matches(&format!("load i64, ptr {slot}")).count(),
        2,
        "{body}"
    );
    // Owning: a string is dropped through its slot.
    // On Windows native (`native_windows`), staying-frame analysis is disabled so `str` does
    // not add its `[40 x i8]` stack buffer slot while WebAssembly does; check both targets directly.
    let source = "def f :: i64 -> i64\nfn f a = { let text = str a; String.len text }";
    let wasm = emit(source, true);
    let native = emit(source, false);
    assert!(slots(body_of(&wasm, "f")).contains(&"%tz.string"), "{wasm}");
    assert!(
        slots(body_of(&native, "f")).contains(&"%tz.string"),
        "{native}"
    );
}

#[test]
fn a_range_counter_is_the_phi_of_its_loop() {
    let body = function_ir(
        "def f :: i64 -> i64\nfn f n = { let mut total = 0; for i in 0 ..= n do { let square = i * i; total = total + square }; total }",
        "f",
    );
    // Only `total` has a slot; the counter and `square` are values.
    assert_eq!(slots(&body), ["i64"], "{body}");
    let counter = defined(&body, " = phi i64 [ 0, %");
    let square = defined(&body, &format!("mul i64 {counter}, {counter}"));
    assert!(body.contains(&format!(", {square}")), "{body}");
    assert_eq!(body.matches("store i64 ").count(), 2, "{body}");
    // A narrow counter is the truncated wide one.
    let body = function_ir(
        "def f :: i8 -> i64\nfn f n = { let mut total = 0; for i in 0i8 ..= n do { total = total + (i as i64) }; total }",
        "f",
    );
    assert_eq!(slots(&body), ["i64"], "{body}");
    // The truncated counter is read by the proof of its range and by the body's cast.
    let counter = defined(&body, " = trunc i64 ");
    assert_eq!(
        body.matches(&format!("sext i8 {counter} to i64")).count(),
        2,
        "{body}"
    );
    // A lent counter keeps its slot, which each iteration writes.
    let body = function_ir(
        "def read :: &i64 -> i64\nfn read r = *r\ndef f :: i64 -> i64\nfn f n = { let mut total = 0; for i in 0 ..= n do { total = total + read (&i) }; total }",
        "f",
    );
    assert_eq!(slots(&body), ["i64", "i64"], "{body}");
}

#[test]
fn a_match_switches_on_the_value_of_a_binding() {
    let body = function_ir(
        "def f :: i64 -> i64\nfn f x = { let key = x % 5; match key with | 0 -> 100 | 1 -> key + 200 | n -> n + key }",
        "f",
    );
    assert!(slots(&body).is_empty(), "{body}");
    let key = defined(&body, "srem i64 %arg0, 5");
    assert!(
        body.contains(&format!("switch i64 {key}, label %")),
        "{body}"
    );
    // The binding `n` of the last arm is another name of `key`.
    defined(&body, &format!("add i64 {key}, {key}"));
    defined(&body, &format!("add nsw i64 {key}, 200"));
}

#[test]
fn an_arm_with_one_alternative_binds_without_a_slot() {
    // A guard keeps the `match` from being a switch; the binding of each arm is still another
    // name of the subject, which is the value of `key`.
    let body = function_ir(
        "def f :: i64 -> i64\nfn f x = { let key = x % 7; match key with | n when n > 4 -> n * 2 | n -> n + key }",
        "f",
    );
    assert!(slots(&body).is_empty(), "{body}");
    let key = defined(&body, "srem i64 %arg0, 7");
    defined(&body, &format!("icmp sgt i64 {key}, 4"));
    defined(&body, &format!("mul nuw i64 {key}, 2"));
    defined(&body, &format!("add i64 {key}, {key}"));
}

#[test]
fn alternatives_meet_through_a_slot_of_each_binding() {
    // `n` is the second element in one alternative and the first in the other: each alternative
    // stores the address of its element, and the body reads through the one that matched. The
    // program means the same as before (`tests/features.mjs`, `direct_locals`).
    let body = function_ir(
        "def f :: i64 -> i64\nfn f x = { let key = x % 3; match (key, x) with | (0, n) | (n, 0) -> n | (m, n) -> m + n + key }",
        "f",
    );
    assert_eq!(slots(&body), ["{ i64, i64 }", "ptr"], "{body}");
    assert_eq!(body.matches("store ptr ").count(), 2, "{body}");
}

#[test]
fn bindings_keep_the_order_of_their_evaluation() {
    let body = function_ir(
        "def effect :: i64 -> i64\nfn effect n = n + 1\ndef f :: i64 -> i64\nfn f a = { let first = effect a; let second = effect (a * 2); second - first }",
        "f",
    );
    assert!(slots(&body).is_empty(), "{body}");
    let first = defined(&body, "call fastcc i64 @tz.fn.Main.effect(i64 %arg0)");
    let doubled = defined(&body, "mul i64 %arg0, 2");
    let second = defined(
        &body,
        &format!("call fastcc i64 @tz.fn.Main.effect(i64 {doubled})"),
    );
    assert!(
        body.find(first).unwrap() < body.find(second).unwrap(),
        "{body}"
    );
    defined(&body, &format!("sub i64 {second}, {first}"));
}

#[test]
fn debug_information_keeps_every_slot() {
    let source = "def f :: i64 -> i64 -> i64\nfn f a b = { let x = a + b; x * 2 }";
    let module = analyze(source).unwrap();
    let sources = [TrapSource {
        path: "sources/Main.tz",
        text: source,
    }];
    for wasm in [false, true] {
        let options = llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        };
        let plain = llvm::emit_with_options(&module, options).unwrap();
        assert!(slots(body_of(&plain, "f")).is_empty(), "{plain}");
        // Trap sites are not debug information.
        let traced = llvm::emit_with_trap_info(&module, options, &sources).unwrap();
        assert!(slots(body_of(&traced.ir, "f")).is_empty(), "{}", traced.ir);
        // `-g`, optimized or not: a slot and a declaration for `a`, `b` and `x` (G16 D7).
        for optimized in [false, true] {
            let debugged =
                llvm::emit_with_debug_info(&module, options, &sources, optimized, false).unwrap();
            let body = body_of(&debugged.ir, "f");
            assert_eq!(slots(body), ["i64", "i64", "i64"], "{body}");
            assert_eq!(body.matches("@llvm.dbg.declare(").count(), 3, "{body}");
        }
    }
    // An arm with one alternative binds through its pointer slot under `-g`: the store of the
    // pointer is located at the `match`, which keeps that line in the line table.
    let source =
        "def g :: i64 -> i64\nfn g x = { match x with | n when n > 4 -> n * 2 | n -> n + 1 }";
    let module = analyze(source).unwrap();
    let sources = [TrapSource {
        path: "sources/Main.tz",
        text: source,
    }];
    let options = llvm::EmitOptions {
        entry: llvm::Entry::Library,
        wasm: false,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    };
    let plain = llvm::emit_with_options(&module, options).unwrap();
    assert!(slots(body_of(&plain, "g")).is_empty(), "{plain}");
    let debugged = llvm::emit_with_debug_info(&module, options, &sources, false, false).unwrap();
    let body = body_of(&debugged.ir, "g");
    assert_eq!(slots(body).iter().filter(|ty| **ty == "ptr").count(), 2);
    assert_eq!(body.matches("store ptr ").count(), 2, "{body}");
}

#[test]
fn small_flat_aggregates_and_slices_are_held_as_ssa_values() {
    let source = "
        record Span { offset: i64, len: i64 }
        record Reordered { a: i8, b: i64, c: i8 }

        def slice_step :: i64 -> ref [ubyte] -> (ref [ubyte] * i64)
        fn slice_step delta data = {
            let sub = ref data[delta ..< data.length];
            (sub, sub.length)
        }

        def mut_slice_step :: ref mut [i64..] -> i64
        fn mut_slice_step view = {
            let sub = ref mut view[0 ..< view.length];
            Array.write 0 (sub[0] + sub.length) sub;
            sub[0]
        }

        def tuple3_step :: (i64 * i64 * i64) -> i64 -> (i64 * i64 * i64)
        fn tuple3_step t d = {
            let (a, b, c) = t;
            (a + d, b - d, c + 1)
        }

        def record_step :: Span -> Reordered -> i64
        fn record_step s r = {
            let next = Span { offset: s.offset + 1, len: s.len - 1 };
            next.offset + next.len + (r.a as i64) + r.b + (r.c as i64)
        }

        def lent_member :: &i64 -> i64
        fn lent_member p = *p

        def partial_borrow :: (i64 * i64) -> i64
        fn partial_borrow pair = match pair with | (x, y) -> lent_member (&x) + y

        def five_leaves :: (i32 * i32 * i32 * i32 * i32) -> i32
        fn five_leaves t = { let (a, _, _, _, e) = t; a + e }
    ";
    for name in ["slice_step", "mut_slice_step", "tuple3_step", "record_step"] {
        let body = function_ir(source, name);
        assert!(slots(&body).is_empty(), "{name}\n{body}");
    }
    // Borrowing one destructured scalar field spills only that scalar, never the whole tuple.
    let partial = function_ir(source, "partial_borrow");
    assert!(
        !partial.is_empty() && slots(&partial).iter().all(|&slot| slot == "i64"),
        "{partial}"
    );
    // Aggregates exceeding 4 leaves (even within 32 bytes) keep their slot.
    let five = function_ir(source, "five_leaves");
    assert_eq!(slots(&five), ["{ i32, i32, i32, i32, i32 }"], "{five}");

    // Cross-target `-O3` codegen check: `win32-x64` and `darwin-arm64` pass/return slices and
    // 3-element tuples in registers under `fastcc` with zero stack spills in leaf helpers.
    let ir = emit(source, false);
    let pinned = ir
        .replace(
            "define internal fastcc { %tz.array, i64 } @tz.fn.Main.slice_step(",
            "define hidden fastcc { %tz.array, i64 } @tz.fn.Main.slice_step(",
        )
        .replace(
            "define internal fastcc { i64, i64, i64 } @tz.fn.Main.tuple3_step(",
            "define hidden fastcc { i64, i64, i64 } @tz.fn.Main.tuple3_step(",
        );
    let scratch = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("target/scratch/pr17-asm-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    let in_ll = scratch.join("probe.ll");
    std::fs::write(&in_ll, &pinned).unwrap();
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    for target in ["x86_64-pc-windows-msvc", "aarch64-apple-darwin"] {
        let out = std::process::Command::new(&clang)
            .args([
                &format!("--target={target}"),
                "-O3",
                "-S",
                "-Wno-override-module",
            ])
            .arg(&in_ll)
            .arg("-o")
            .arg("-")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{target}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let asm = String::from_utf8(out.stdout).unwrap();
        let tuple_asm = asm
            .split("tz.fn.Main.tuple3_step:")
            .nth(1)
            .unwrap()
            .split("ret")
            .next()
            .unwrap();
        assert!(
            !tuple_asm.contains("sp") && !tuple_asm.contains("rsp"),
            "{target} tuple3_step touched stack:\n{tuple_asm}"
        );
    }
    std::fs::remove_dir_all(&scratch).unwrap();
}

#[test]
fn pb45_elides_nonrecursive_loop_prologues_dead_unowned_drops_and_inlines_std_len() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
def plain_add :: i64 -> i64 -> i64
fn plain_add a b = a + b

def rec tail_countdown :: i64 -> i64 -> i64
fn rec tail_countdown n acc =
    if n <= 0 then acc else tail_countdown (n - 1) (acc + n)

def prefix_len :: i64 -> i64
fn prefix_len x =
    let s = "m0-" + str x
    String.len (ref s)

def unowned_locals :: i64 -> i64
fn unowned_locals x =
    let lit = "hello"
    let small = new [i64](4, \i -> i + x)
    let lit_u8 = u8"abcde"
    String.len (ref lit) + Array.len (ref small) + Utf8String.len (ref lit_u8) + small[0]

def heap_concat_escape :: i64 -> string
fn heap_concat_escape x =
    let big_a = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    let big_b = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    let s = big_a + big_b + str x
    s
"#;
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        // 1. Non-self-tail-recursive function has no `br label %loop` and no `phi`.
        let add_body = body_of(&ir, "plain_add");
        assert!(!add_body.contains("br label %loop"), "{add_body}");
        assert!(!add_body.contains(" = phi "), "{add_body}");

        // Self-tail-recursive function preserves `%loop` and multi-predecessor `phi`.
        let rec_body = body_of(&ir, "tail_countdown");
        assert!(rec_body.contains("br label %loop"), "{rec_body}");
        assert!(rec_body.contains("%p0 = phi i64"), "{rec_body}");

        // 2. `"m0-" + str x` + `String.len (ref s)`: only `s` (`concat_into` result, which may
        //    spill to heap if > 128B) keeps 1 `@tz.free`, while the `"m0-"` literal and 40B stack
        //    `str x` operand emit zero `@tz.free` calls and `String.len` lowers inline without
        //    calling `@tz.fn.String.len`.
        let prefix_body = body_of(&ir, "prefix_len");
        assert!(!prefix_body.contains("br label %loop"), "{prefix_body}");
        assert!(!prefix_body.contains("@tz.fn.String.len"), "{prefix_body}");
        if wasm {
            assert_eq!(prefix_body.matches("@tz.free(").count(), 1, "{prefix_body}");
        }

        // 3. Static literal, `u8` literal, and PM12 Copy-element stack array emit zero `@tz.free`
        //    and zero calls to `String.len` / `Array.len` / `Utf8String.len`.
        let unowned_body = body_of(&ir, "unowned_locals");
        assert!(!unowned_body.contains("br label %loop"), "{unowned_body}");
        assert_eq!(
            unowned_body.matches("@tz.free(").count(),
            0,
            "{unowned_body}"
        );
        assert!(
            !unowned_body.contains("@tz.fn.String.len")
                && !unowned_body.contains("@tz.fn.Array.len")
                && !unowned_body.contains("@tz.fn.Utf8String.len"),
            "{unowned_body}"
        );
    }

    // 4. End-to-end execution with Counting allocator (native and wasm32, -O0 and -O3) verifies
    //    zero leaks on >128B `concat_into` heap fallback, PM12 stack arrays with owned elements,
    //    and inlined `.len` calls.
    let exec_source = r#"
test "pb45 execution and counting allocator leak check" =
    let long80 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    let long80_ref = ref long80
    let check_run = \() ->
        let mut sum = 0i64
        for i in 0i64 ..< 20i64 do
            let short = "m0-" + str i
            let over128 = (long80_ref + long80_ref) + str i
            let copy_arr = new [i64](4, \k -> k + i)
            let owned_arr = new [string](2, \k -> long80_ref + str (i + k))
            sum = sum + String.len (ref short) + String.len (ref over128) + Array.len (ref copy_arr) + Array.len (ref owned_arr) + String.len (ref owned_arr[0]) + Utf8String.len (ref u8"hello")
        sum
    let (stats, total) = Alloc.measure check_run
    assert (stats.allocs == stats.frees)
    Test.equal (ref 5170i64) (ref total)
"#;
    let exec_mod = analyze(exec_source).unwrap();
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &exec_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0]
            );
        }
    }
}
