use tsuzuri::{analyze, analyze_modules, llvm};

fn emit(source: &str, wasm: bool) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
    assert_eq!(
        ir,
        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
    );
    ir
}

fn function<'a>(ir: &'a str, name: &str) -> &'a str {
    let start = ir
        .find(&format!(" @tz.fn.Main.{name}("))
        .unwrap_or_else(|| panic!("missing {name}\n{ir}"));
    let body = &ir[start..];
    &body[..body.find("\n}\n").unwrap()]
}

fn entry(body: &str) -> &str {
    body.split("\nloop:\n").next().unwrap()
}

fn rejects(source: &str, code: &str, message: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    assert!(
        error.message.contains(message),
        "{source}\n{}",
        error.message
    );
}

#[test]
fn new_literals_are_heap_collections() {
    for source in [
        "def f :: i64\nfn f = { let a = new [1, 2]; let l = new [|3, 4|]; let e: [i64] = new []; a[1] + l[0] + e.length }",
        "def f :: [[i64]]\nfn f = new [[1], [2, 3]]",
        "def f :: i64\nfn f = new [1, 2][0] + (new [|1|]).length",
        "def f :: i64 -> [i64]\nfn f n = { let size = n; new [i64](size, i -> i) }",
        "def f :: [|i64|]\nfn f = new [|i64|] (2, i -> i)",
        "def f :: [i64 -> i64]\nfn f = new [x -> x + 1]",
    ] {
        emit(source, false);
    }
    for (source, code, message) in [
        (
            "record P { x: i64 }\ndef f :: P\nfn f = new P { x: 1 }",
            "E0002",
            "after 'new'",
        ),
        (
            "def f :: string\nfn f = new \"text\"",
            "E0002",
            "after 'new'",
        ),
        ("def f :: i64\nfn f = new 1", "E0002", "after 'new'"),
        (
            "def f :: [i64]\nfn f = new [i64]",
            "E0002",
            "new [i64](length, initializer)",
        ),
        (
            "def f :: i64\nfn f = { let a = new []; a.length }",
            "E1004",
            "type annotation",
        ),
    ] {
        rejects(source, code, message);
    }
}

#[test]
fn bound_literals_use_stack_storage() {
    let source = "def f :: i64
         fn f = {
             let a = [1, 2, 3];
             let l = [|4il, 5il|];
             let s = \"text\";
             let nested = [[1], [2, 3]];
             let mixed = [new [6], [7]];
             a[0] + l.length + s.length + nested[1][0] + mixed[0][0] + mixed[1][0]
         }";
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        let body = function(&ir, "f");
        for storage in [
            "alloca [3 x i64]",
            "alloca { ptr, i64, i64, [2 x i64] }",
            "alloca [2 x %tz.array]",
            "alloca [2 x i64]",
        ] {
            assert!(entry(body).contains(storage), "{storage}\n{body}");
        }
        assert!(!body.contains("@tz.string.new"), "{body}");
        // Only the explicit `new [6]` allocates.
        assert_eq!(body.matches("ptr @tz.alloc(").count(), 1, "{body}");
    }
}

#[test]
fn temporary_operands_use_stack_storage() {
    let ir = emit(
        "def f :: i64
         fn f = {
             let mut t = 0;
             for v in [1, 2] do t = t + v;
             for v in [|3, 4|] do t = t + v;
             let s = \"abc\";
             t + [5, 6][1] + [|7|].length + \"abc\".length + (if s == \"abc\" then 1 else 0)
         }",
        false,
    );
    let body = function(&ir, "f");
    assert!(!body.contains("@tz.alloc"), "{body}");
    assert!(!body.contains("@tz.string.new"), "{body}");
}

#[test]
fn escaping_stack_values_move_to_the_heap() {
    let ir = emit(
        "def stack :: [i64]
         fn stack = { let a = [1, 2]; a }
         def heap :: [i64]
         fn heap = { let a = new [1, 2]; a }
         def moved :: i64
         fn moved = { let a = [\"x\"]; let b = a; b.length }
         def empty :: [i64]
         fn empty = { let a: [i64] = []; a }",
        false,
    );
    let stack = function(&ir, "stack");
    assert!(entry(stack).contains("alloca [2 x i64]"), "{stack}");
    assert!(stack.contains("ptr @tz.alloc("), "{stack}");
    let heap = function(&ir, "heap");
    assert!(heap.contains("ptr @tz.alloc("), "{heap}");
    assert!(!heap.contains("alloca [2 x i64]"), "{heap}");
    let moved = function(&ir, "moved");
    assert!(moved.contains("@tz.string.new"), "{moved}");
    // Empty literals own no storage, so returning one never allocates.
    assert!(!function(&ir, "empty").contains("@tz.alloc"));
}

#[test]
fn mutable_borrows_move_stack_values_to_the_heap_first() {
    let ir = emit(
        "def replace :: &mut [string] -> unit
         fn replace a = { *a = new [\"x\"]; }
         def f :: i64
         fn f = { let mut a = [\"old\"]; replace (&mut a); a.length }",
        false,
    );
    let body = function(&ir, "f");
    let call = body.find("@tz.fn.Main.replace(").unwrap();
    for relocation in ["ptr @tz.alloc(", "@tz.string.new"] {
        let position = body.find(relocation).unwrap_or_else(|| panic!("{body}"));
        assert!(position < call, "{relocation}\n{body}");
    }
}

#[test]
fn oversized_literals_keep_the_heap() {
    let literal = |count: usize| {
        let values = (0..count)
            .map(|value| format!("{value}il"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("def f :: i64\nfn f = {{ let a = [{values}]; a.length }}")
    };
    let ir = emit(&literal(8192), false);
    let body = function(&ir, "f");
    assert!(entry(body).contains("alloca [8192 x i64]"));
    assert!(!body.contains("@tz.alloc"));
    let ir = emit(&literal(8193), false);
    let body = function(&ir, "f");
    assert!(!body.contains("alloca [8193 x i64]"));
    assert!(body.contains("ptr @tz.alloc("));
}

#[test]
fn builder_blocks_keep_the_storage_rules() {
    let module = analyze_modules(&[
        (
            "Identity.tc",
            include_str!("fixtures/computations/Identity.tc"),
        ),
        (
            "Main.tz",
            "def f :: i64
             fn f = Identity {
                 let local = [1, 2, 3]
                 let! heap = new [4, 5]
                 return local[2] + heap[1] + local.length
             }",
        ),
    ])
    .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    let body = function(&ir, "f");
    assert!(entry(body).contains("alloca [3 x i64]"), "{body}");
    // The explicit `new [4, 5]` is the only heap literal in the entry point.
    assert_eq!(body.matches("ptr @tz.alloc(").count(), 1, "{body}");
}

#[test]
fn stack_literals_stay_in_the_entry_block_of_tail_loops() {
    for wasm in [false, true] {
        let ir = emit(
            "def rec spin :: i64 -> i64 -> i64
             fn rec spin n acc = {
                 let values = [n, acc];
                 let names = [|\"a\", \"b\"|];
                 if n == 0 then acc + names.length else spin (n - 1) (acc + values[0])
             }",
            wasm,
        );
        let body = function(&ir, "spin");
        let (before, after) = body.split_once("\nloop:\n").unwrap();
        assert!(before.contains("alloca [2 x i64]"), "{body}");
        assert!(
            before.contains("alloca { ptr, i64, i64, [2 x %tz.string] }"),
            "{body}"
        );
        assert!(!after.contains(" alloca "), "{body}");
        assert!(after.contains("br label %loop"), "{body}");
        assert!(!body.contains("@tz.alloc"), "{body}");
    }
}

#[test]
fn literal_concatenation_is_one_constant() {
    for wasm in [false, true] {
        let ir = emit(
            "def f :: i64
                 fn f = { let a = \"ab\" + \"cd\" + \"ef\"; a.length + a[0] as i64 }
                 def bytes :: i64
                 fn bytes = { let a = u8\"ab\" + u8\"cd\"; a.length }",
            wasm,
        );
        for name in ["f", "bytes"] {
            let body = function(&ir, name);
            assert!(!body.contains(".concat"), "{body}");
            assert!(!body.contains("@tz.alloc"), "{body}");
        }
    }
}

#[test]
fn string_identity_keeps_literal_and_length_only_optimizations() {
    for wasm in [false, true] {
        let ir = emit(
            "def literal :: i64
             fn literal = (str (\"a\" + str \"😀\")).length
             def length :: string -> i64
             fn length value = (str (str (value + \"xyz\"))).length
             def local :: i64
             fn local = { let text = str (\"a\" + \"😀\"); text.length + text[0] as i64 }
             def moved :: string -> i64
             fn moved text = (str text).length",
            wasm,
        );
        for name in ["literal", "length", "local", "moved"] {
            let body = function(&ir, name);
            assert!(
                !body.contains(".concat") && !body.contains(".append"),
                "{body}"
            );
            assert!(
                !body.contains(".new(") && !body.contains("ptr @tz.alloc("),
                "{body}"
            );
            assert!(!body.contains("@tz.builtin.str"), "{body}");
        }
        let body = function(&ir, "length");
        assert!(body.contains("icmp ult i64"), "{body}");
        assert!(body.contains("9007199254740991"), "{body}");
        // The text moves out of the parameter, which then has nothing to drop (PR62), and is freed
        // once, after its length was read.
        let body = function(&ir, "moved");
        assert!(!body.contains("store %tz.string zeroinitializer"), "{body}");
        assert_eq!(body.matches("call void @tz.free(").count(), 1, "{body}");
    }
}

#[test]
fn length_only_concatenation_keeps_the_checks() {
    for wasm in [false, true] {
        let ir = emit(
            "def f :: string -> i64\nfn f a = (a + \"xyz\").length
                 def bytes :: utf8string -> i64\nfn bytes a = (a + u8\"xyz\").length",
            wasm,
        );
        for name in ["f", "bytes"] {
            let body = function(&ir, name);
            assert!(
                !body.contains(".concat") && !body.contains(".append"),
                "{body}"
            );
            assert!(body.contains("icmp ult i64"), "{body}");
            assert_eq!(body.contains("9007199254740991"), name == "f", "{body}");
        }
    }
}

#[test]
fn local_concatenation_uses_a_bounded_buffer() {
    for wasm in [false, true] {
        let ir = emit(
            "def f :: string -> i64
                 fn f a = { let joined = a + \"xyz\"; joined.length + joined[0] as i64 }
                 def bytes :: utf8string -> i64
                 fn bytes a = { let joined = a + u8\"xyz\"; joined.length + joined[0] as i64 }",
            wasm,
        );
        for (name, capacity) in [("f", 128), ("bytes", 256)] {
            let body = function(&ir, name);
            if cfg!(windows) && !wasm {
                assert!(!entry(body).contains("alloca [256 x i8]"), "{body}");
                assert!(!body.contains(".concat_into(ptr"), "{body}");
                assert!(
                    body.contains(".append(") || body.contains(".concat("),
                    "{body}"
                );
            } else {
                assert!(
                    entry(body).contains("alloca [256 x i8], align 16"),
                    "{body}"
                );
                assert!(body.contains(".concat_into(ptr"), "{body}");
                assert!(body.contains(&format!("i64 {capacity},")), "{body}");
                assert!(!body.contains(".append("), "{body}");
            }
        }
    }
}

#[test]
fn escaping_concatenation_keeps_the_heap() {
    for source in [
            "def f :: string -> string\nfn f a = { let joined = a + \"x\"; joined }",
            "def use :: string -> i64\nfn use text = text.length
             def f :: string -> i64\nfn f a = { let joined = a + \"x\"; use joined }",
            "def f :: string -> (unit -> i64)\nfn f a = { let joined = a + \"x\"; \\() -> joined.length }",
            "def replace :: ref mut string -> unit\nfn replace text = deref text = \"x\"
             def f :: string -> i64\nfn f a = { let mut joined = a + \"x\"; replace (ref mut joined); joined.length }",
        ] {
            for wasm in [false, true] {
                let ir = emit(source, wasm);
                let body = function(&ir, "f");
                assert!(!body.contains("alloca [256 x i8]"), "{body}");
                assert!(body.contains(".append(") || body.contains(".concat("), "{body}");
            }
        }
}

#[test]
fn buffer_budget_falls_back_to_the_heap() {
    let mut source = String::from("def f :: i64 -> i64\nfn f n = {\n");
    for i in 0..17 {
        source.push_str(&format!(
            "let s{i} = (if n > 0 then \"ab\" else \"abc\") + \"x\";\n"
        ));
    }
    source.push_str(
        &(0..17)
            .map(|i| format!("s{i}.length"))
            .collect::<Vec<_>>()
            .join(" + "),
    );
    source.push_str("\n}");
    for wasm in [false, true] {
        let ir = emit(&source, wasm);
        let body = function(&ir, "f");
        if cfg!(windows) && !wasm {
            assert_eq!(
                entry(body).matches("alloca [256 x i8]").count(),
                0,
                "{body}"
            );
            assert_eq!(body.matches(".concat_into(").count(), 0, "{body}");
            assert!(
                body.contains(".append(") || body.contains(".concat("),
                "{body}"
            );
        } else {
            assert_eq!(
                entry(body).matches("alloca [256 x i8]").count(),
                16,
                "{body}"
            );
            assert_eq!(body.matches(".concat_into(").count(), 16, "{body}");
            assert_eq!(body.matches(".concat(").count(), 1, "{body}");
        }
    }
}

#[test]
fn recursive_functions_keep_heap_storage() {
    let source = "def rec f :: i64 -> i64
             fn rec f n = {
                 let joined = (if n > 0 then \"ab\" else \"abc\") + \"x\";
                 let a = n + 1;
                 let b = n + 2;
                 let add = \\i -> i + a + b;
                 let value = joined.length + joined[0] as i64 + add 0;
                 if n == 0 then value else value + f (n - 1)
             }";
    for wasm in [false, true] {
        let ir = emit(source, wasm);
        let body = function(&ir, "f");
        assert!(!body.contains(".concat_into"), "{body}");
        assert!(!entry(body).contains("alloca { i64, i64 }"), "{body}");
    }
}

#[test]
fn tzroutine_bodies_keep_heap_storage() {
    for wasm in [false, true] {
        let ir = emit(
            "def f :: i64 -> i64
             fn f n = {
                 tzroutine {
                     let joined = (if n > 0 then \"ab\" else \"abc\") + \"x\";
                     let _size = joined.length + joined[0] as i64
                 };
                 0
             }",
            wasm,
        );
        assert!(ir.contains("@tz.fn.$once."));
        assert!(!ir.contains("call %tz.string @tz.string.concat_into("));
    }
}

#[test]
fn local_closures_use_entry_block_environments() {
    for wasm in [false, true] {
        let ir = emit(
                "def f :: i64 -> i64
                 fn f n = { let a = n + 1; let b = n * 2; let add = \\i -> i + a + b; add 1 + add 2 }",
                wasm,
            );
        let body = function(&ir, "f");
        if cfg!(windows) && !wasm {
            assert!(!entry(body).contains("alloca { i64, i64 }"), "{body}");
            assert!(body.contains("@tz.alloc("), "{body}");
        } else {
            assert!(
                entry(body).contains("alloca { i64, i64 }, align 16"),
                "{body}"
            );
            assert!(!body.contains("@tz.alloc"), "{body}");
        }
    }
}

#[test]
fn escaping_closures_keep_heap_environments() {
    for wasm in [false, true] {
        let ir = emit(
            "def f :: i64 -> (i64 -> i64)
                 fn f n = { let a = n + 1; let b = n * 2; let add = \\i -> i + a + b; add }",
            wasm,
        );
        let body = function(&ir, "f");
        assert!(body.contains("ptr @tz.alloc("), "{body}");
        assert!(!entry(body).contains("alloca { i64, i64 }"), "{body}");
    }
}

#[test]
fn oversized_environments_keep_the_heap() {
    let mut source = String::from("def f :: i64 -> i64\nfn f n = {\n");
    for i in 0..65 {
        source.push_str(&format!("let a{i} = n + {i};\n"));
    }
    source.push_str("let add = \\i -> i + ");
    source.push_str(
        &(0..65)
            .map(|i| format!("a{i}"))
            .collect::<Vec<_>>()
            .join(" + "),
    );
    source.push_str(";\nadd 1 + add 2\n}");
    for wasm in [false, true] {
        let ir = emit(&source, wasm);
        assert!(function(&ir, "f").contains("ptr @tz.alloc("));
    }
}

#[test]
fn single_use_field_projections_transfer_their_buffer() {
    for wasm in [false, true] {
        let ir = emit(
                "record Holder { values: [i64] }
                 record Outer { holder: Holder }
                 def f :: i64
                 fn f = { let h = Outer { holder: Holder { values: new [1, 2] } }; let values = h.holder.values; values[0] }",
                wasm,
            );
        let body = function(&ir, "f");
        assert_eq!(body.matches("ptr @tz.alloc(").count(), 1, "{body}");
    }
}

#[test]
fn owned_heap_concatenation_reuses_only_unframed_left_operands() {
    for wasm in [false, true] {
        let ir = emit(
            "def f :: string -> string -> string
                 fn f left right = left + right
                 def literal :: string -> string
                 fn literal text = \"left\" + text
                 def bytes :: utf8string -> utf8string -> utf8string
                 fn bytes left right = left + right",
            wasm,
        );
        assert!(function(&ir, "f").contains("@tz.string.append("));
        assert!(function(&ir, "bytes").contains("@tz.utf8string.append("));
        assert!(function(&ir, "literal").contains("@tz.string.concat("));
        assert!(!function(&ir, "literal").contains("@tz.string.append("));
    }
}

#[test]
fn domain_run_and_higher_order_builtin_closures_use_stack_environments() {
    let domain_ir = emit(
        "def run_small :: i64 -> i64 -> i64 -> i64 -> string -> i64
         fn run_small a b c d text =
             match Domain.run (\\() -> a + b + c + d + text.length) with
             | Result.Ok v -> v
             | Result.Error _ -> -1
         def rec run_recursive :: i64 -> i64 -> i64 -> i64 -> i64
         fn rec run_recursive n a b c =
             if n == 0 then
                 match Domain.run (\\() -> a + b + c) with
                 | Result.Ok v -> v
                 | Result.Error _ -> -1
             else run_recursive (n - 1) a b c",
        false,
    );
    let small = function(&domain_ir, "run_small");
    assert!(
        entry(small).contains("alloca { i64, i64, i64, i64, %tz.string }, align 16"),
        "{small}"
    );
    assert!(!small.contains("@tz.alloc("), "{small}");
    assert!(small.contains("@tz.specialized."), "{small}");
    assert!(
        domain_ir.contains("call i32 @tsuzuri_domain_run("),
        "{domain_ir}"
    );
    // Recursive callers keep heap closure environments to bound stack frames.
    let recursive = function(&domain_ir, "run_recursive");
    assert!(recursive.contains("@tz.alloc("), "{recursive}");

    // Oversized (> 1 KiB) capture environments in `Domain.run` also fall back to the heap.
    let mut oversized = String::from("def run_big :: i64 -> i64\nfn run_big n = {\n");
    for i in 0..65 {
        oversized.push_str(&format!("let a{i} = n + {i};\n"));
    }
    oversized.push_str("match Domain.run (\\() -> ");
    oversized.push_str(
        &(0..65)
            .map(|i| format!("a{i}"))
            .collect::<Vec<_>>()
            .join(" + "),
    );
    oversized.push_str(") with | Result.Ok v -> v | Result.Error _ -> -1\n}");
    let oversized_ir = emit(&oversized, false);
    assert!(
        function(&oversized_ir, "run_big").contains("@tz.alloc("),
        "{}",
        function(&oversized_ir, "run_big")
    );

    // Local closures passed to synchronous higher-order builtins stay on the stack (on non-Windows / WASM).
    for wasm in [false, true] {
        let local_ir = emit(
            "def branch_update :: bool -> own [i64] -> i64 -> i64 -> i64 -> i64 -> [i64]
             fn branch_update flag values a b c d = {
                 let f = if flag then (\\x -> x + a + b) else (\\x -> x + c + d);
                 Array.update 0 f values
             }",
            wasm,
        );
        let body = function(&local_ir, "branch_update");
        if cfg!(windows) && !wasm {
            assert!(body.contains("@tz.alloc("), "{body}");
        } else {
            assert!(
                entry(body).contains("alloca { i64, i64 }, align 16"),
                "{body}"
            );
            assert!(!body.contains("@tz.alloc("), "{body}");
        }
    }
}

#[test]
fn promoted_constant_arrays_use_entry_block_allocas_and_respect_limits() {
    let source = "\
def zero_buf :: i64
fn zero_buf = {
    let mut buf: [ubyte] = Array.zero_create 160;
    Array.write 0 65ubyte (ref mut buf[0..<160]);
    buf[0] as i64 + buf[159] as i64 + buf.length
}

def create_buf :: i64
fn create_buf = {
    let mut buf = Array.create 32 7i64;
    Array.write 4 99i64 (ref mut buf);
    buf[0] + buf[4] + buf[31]
}

def new_buf :: i64
fn new_buf = {
    let mut buf = new [i64](16, \\i -> i * 2);
    Array.write 2 50i64 (ref mut buf[1..<10]);
    buf[0] + buf[3] + buf[15]
}

def init_buf :: i64
fn init_buf = {
    let buf = Array.init 16 (\\i -> i + 1);
    buf[0] + buf[15]
}

def loop_rezero :: i64 -> i64
fn loop_rezero n = {
    let mut total = 0i64;
    for r in 0 ..< n do {
        let mut buf: [ubyte] = Array.zero_create 64;
        total = total + buf[0] as i64;
        Array.write 0 ((r + 1) as ubyte) (ref mut buf)
    };
    total
}

def oversized_buf :: i64
fn oversized_buf = {
    let buf: [ubyte] = Array.zero_create 4096;
    buf.length + buf[0] as i64
}

def budget_buf :: i64
fn budget_buf = {
    let a: [ubyte] = Array.zero_create 900;
    let b: [ubyte] = Array.zero_create 900;
    let c: [ubyte] = Array.zero_create 900;
    let d: [ubyte] = Array.zero_create 900;
    let e: [ubyte] = Array.zero_create 900;
    a.length + b.length + c.length + d.length + e.length
}

def rec recursive_buf :: i64 -> i64
fn rec recursive_buf n = {
    let buf: [ubyte] = Array.zero_create 64;
    if n == 0 then buf.length else buf.length + recursive_buf (n - 1)
}

def escape_buf :: [ubyte]
fn escape_buf = {
    let buf: [ubyte] = Array.zero_create 32;
    buf
}

def negative_buf :: i64
fn negative_buf = {
    let buf: [ubyte] = Array.zero_create (-1);
    buf.length
}
";
    for wasm in [false, true] {
        let ir = emit(source, wasm);

        let zero = function(&ir, "zero_buf");
        assert!(
            entry(zero).contains("alloca [160 x i8], align 16"),
            "{zero}"
        );
        assert!(zero.contains("@llvm.memset.p0."), "{zero}");
        assert!(!zero.contains("@tz.alloc("), "{zero}");

        let created = function(&ir, "create_buf");
        assert!(
            entry(created).contains("alloca [32 x i64], align 16"),
            "{created}"
        );
        assert!(!created.contains("@tz.alloc("), "{created}");

        let newly = function(&ir, "new_buf");
        assert!(
            entry(newly).contains("alloca [16 x i64], align 16"),
            "{newly}"
        );
        assert!(!newly.contains("@tz.alloc("), "{newly}");

        let inited = function(&ir, "init_buf");
        assert!(
            entry(inited).contains("alloca [16 x i64], align 16"),
            "{inited}"
        );
        assert!(!inited.contains("@tz.alloc("), "{inited}");

        let looped = function(&ir, "loop_rezero");
        let split_at = looped
            .match_indices('\n')
            .map(|(i, _)| i + 1)
            .find(|&i| {
                !looped[i..].starts_with("entry:")
                    && looped[i..]
                        .lines()
                        .next()
                        .is_some_and(|l| l.ends_with(':') && !l.starts_with(' '))
            })
            .unwrap();
        let (before, after) = looped.split_at(split_at);
        assert!(before.contains("alloca [64 x i8], align 16"), "{looped}");
        assert!(!after.contains(" alloca "), "{looped}");
        assert!(after.contains("@llvm.memset.p0."), "{looped}");
        assert!(after.contains("@llvm.lifetime.start.p0(i64 64"), "{looped}");
        assert!(after.contains("@llvm.lifetime.end.p0(i64 64"), "{looped}");
        assert!(!looped.contains("@tz.alloc("), "{looped}");

        let oversized = function(&ir, "oversized_buf");
        assert!(
            !entry(oversized).contains("alloca [4096 x i8]"),
            "{oversized}"
        );
        assert!(
            oversized.contains("@tz.fn.Array.zero_create"),
            "{oversized}"
        );

        let budget = function(&ir, "budget_buf");
        assert_eq!(
            entry(budget).matches("alloca [900 x i8], align 16").count(),
            4,
            "{budget}"
        );
        assert_eq!(
            budget.matches("@tz.fn.Array.zero_create").count(),
            1,
            "{budget}"
        );

        let recursive = function(&ir, "recursive_buf");
        assert!(
            !entry(recursive).contains("alloca [64 x i8]"),
            "{recursive}"
        );
        assert!(
            recursive.contains("@tz.fn.Array.zero_create"),
            "{recursive}"
        );

        let escaping = function(&ir, "escape_buf");
        assert!(!entry(escaping).contains("alloca [32 x i8]"), "{escaping}");
        assert!(escaping.contains("@tz.fn.Array.zero_create"), "{escaping}");

        let negative = function(&ir, "negative_buf");
        assert!(!entry(negative).contains("alloca ["), "{negative}");
        assert!(negative.contains("@tz.fn.Array.zero_create"), "{negative}");
    }

    let routine_ir = emit(
        "def spawn_buf :: i64
         fn spawn_buf = {
             tzroutine {
                 let buf: [ubyte] = Array.zero_create 64;
                 let _n = buf.length
             };
             0
         }",
        false,
    );
    assert!(
        !routine_ir.contains("alloca [64 x i8]"),
        "tzroutine body must keep heap storage:\n{routine_ir}"
    );
}

#[test]
fn promoted_constant_arrays_execute_with_zero_allocs_drop_and_traps() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let portable = "\
record Tracked { value: i64, log: Arc<Atomic<i64>> }
instance Drop<Tracked> {
    fn drop item = {
        let _ = Atomic.fetch_add (Arc.get (ref item.log)) item.value;
        ()
    }
}

def bump :: ref mut i64 -> i64
fn bump slot = {
    deref slot = deref slot + 1;
    deref slot
}

test \"Array.zero_create, Array.create, and new [T](N, f) allocate zero with exclusive slice writes\" =
    let start = Alloc.snapshot ()
    let mut z: [ubyte] = Array.zero_create 160
    Array.write 0 65ubyte (ref mut z[0..<160])
    Array.write 159 90ubyte (ref mut z[0..<160])
    let mut c = Array.create 32 7i64
    Array.write 3 100i64 (ref mut c)
    let mut a = new [i64](16, \\i -> i * 2)
    Array.write 1 50i64 (ref mut a[4..<12])
    let mut r: [r64] = Array.zero_create 8
    let half: r64 = 1 / 2
    let r_ok = (r[0] + half) == half && (r[7] + half) == half
    let total = z[0] as i64 + z[1] as i64 + z[159] as i64 + c[0] + c[3] + c[31] + a[0] + a[5] + a[15]
    let used = Alloc.since start
    Test.is_true (used.allocs == 0 && used.frees == 0 && r_ok && total == 65 + 0 + 90 + 7 + 100 + 7 + 0 + 50 + 30)

test \"loop re-zeroes stack Array.zero_create on every iteration\" =
    let start = Alloc.snapshot ()
    let mut clean = true
    for iter in 0 ..< 50 do
        let mut buf: [ubyte] = Array.zero_create 64
        for j in 0 ..< 64 do
            if buf[j] != 0ubyte then clean = false else ()
        Array.fill 0 64 255ubyte (ref mut buf)
        Array.write 0 ((iter + 1) as ubyte) (ref mut buf)
    let used = Alloc.since start
    Test.is_true (clean && used.allocs == 0 && used.frees == 0)

test \"non-Copy Drop elements in promoted array inside loop drop completely without leaks\" =
    let log = Arc.new (Atomic.create 0i64)
    let log_ref = ref log
    let start = Alloc.snapshot ()
    for iter in 0 ..< 4 do
        let mut items = new [Tracked](3, \\i -> Tracked { value: iter * 10 + i + 1, log: Arc.share log_ref })
        Array.write 0 (Tracked { value: 100, log: Arc.share log_ref }) (ref mut items)
        let _ = items.length
        ()
    let used = Alloc.since start
    // Each iteration drops: overwritten elem0 (iter*10+1), then on scope exit 100 + (iter*10+2) + (iter*10+3).
    // Sum over iter=0..3: (1+2+3+100) + (11+12+13+100) + (21+22+23+100) + (31+32+33+100) = 604.
    Test.is_true (Atomic.load (Arc.get log_ref) == 604 && used.allocs == used.frees)

test \"zero-length promoted arrays still evaluate side effects and allocate zero\" =
    let mut hits = 0i64
    let start = Alloc.snapshot ()
    let z: [ubyte] = Array.zero_create 0
    let c = Array.create 0 (bump (ref mut hits))
    let n = new [i64](0, { let _ = bump (ref mut hits); \\i -> i })
    let used = Alloc.since start
    Test.is_true (used.allocs == 0 && used.frees == 0 && hits == 2 && z.length == 0 && c.length == 0 && n.length == 0)
";
    let module = analyze(portable).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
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
            .unwrap_or_else(|e| panic!("{target:?} -O{optimization}: {}: {}", e.code, e.message));
            assert_eq!(report.results.len(), 4);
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

    let traps = "\
test \"negative constant lengths keep AllocationSize trap\" =
    let r1 = Domain.run (\\() -> { let a: [ubyte] = Array.zero_create (-1); a.length })
    let r2 = Domain.run (\\() -> { let a = new [i64](-1, \\i -> i); a.length })
    let r3 = Domain.run (\\() -> { let a = Array.create (-1) 0i64; a.length })
    let ok1 = match r1 with | Result.Ok _ -> false | Result.Error f -> f.kind == 4
    let ok2 = match r2 with | Result.Ok _ -> false | Result.Error f -> f.kind == 4
    let ok3 = match r3 with | Result.Ok _ -> false | Result.Error f -> f.kind == 4
    Test.is_true (ok1 && ok2 && ok3)
";
    let traps_module = analyze(traps).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for optimization in [0, 3] {
        let report = run_tests(
            &traps_module,
            &TestOptions {
                target: Target::Native,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("traps -O{optimization}: {}: {}", e.code, e.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "traps -O{optimization}: {:?}\n{}",
            report.results[0].failure,
            report.results[0].output
        );
    }
}
