use tsuzuri::{analyze, analyze_modules, lexer, llvm, syntax::TokenKind};

fn accepts(source: &str) {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn list_delimiters_do_not_conflict_with_operators() {
    let tokens = lexer::lex(
        "[||] [|1 | 2, true || false, 1 |> f|]",
        tsuzuri::syntax::Edition::LATEST,
    )
    .unwrap();
    assert_eq!(tokens[0].kind, TokenKind::LeftList);
    assert_eq!(tokens[1].kind, TokenKind::RightList);
    for kind in [TokenKind::Pipe, TokenKind::OrOr, TokenKind::PipeForward] {
        assert!(tokens.iter().any(|token| token.kind == kind));
    }
    accepts("let a = [|1 | 2, 4,|]\na[0] + a[1]");
    accepts("let a = [|true || false, false && true|]\na[0]");
    accepts("def f :: i64 -> i64\nfn f x = x + 1\nlet a = [|1 |> f|]\na[0]");
}

#[test]
fn lists_support_inference_nesting_and_construction() {
    for source in [
        "def f :: [|i32|]\nfn f = [|1, 2, 3|]",
        "def f :: bool -> [|i32|]\nfn f b = if b { [||] } else { [|1, 2|] }",
        "record R { xs: [|i32|] }\ndef f :: R\nfn f = R { xs: [|1|] }",
        "def f :: [|[|i32|]|]\nfn f = [|[||], [|1|], [|2, 3|]|]",
        "def f :: [[|i32|]]\nfn f = [[||], [|1|]]",
        "def f :: [|[i32]|]\nfn f = [|[], [1, 2]|]",
        "def f :: i64 -> [|i32|]\nfn f n = new [|i32|](n, i -> i as i32)",
        "def make :: i64 -> (i64 -> 'a) -> [|'a|]\nfn make n f = new [|'a|](n, f)",
        "def f :: i64 -> [|i64 -> i64|]\nfn f n = new [|i64 -> i64|](n, i -> x -> i + x)",
        "def f :: i64 -> [|string|]\nfn f n = { let s = \"owned\"; new [|string|](n, i -> s) }",
        "def f :: i64 -> [|[|i32|]|]\nfn f n = new [|[|i32|]|](n, i -> new [|i32|](i, j -> j as i32))",
        "def size :: [|i64|] -> i64\nfn size xs = xs.length\nsize [|1|] + size new [|i64|](3, i -> i)",
        "def first :: &[|'a|] -> 'a\nfn first xs = xs[0]\nlet a = [|42|]\nfirst (&a)",
        "def f :: i64\nfn f = { let mut a = [|1|]; let b = a; a = [|2, 3|]; b[0] + a.length }",
        "def f :: &[|i64|] -> i64\nfn f xs = xs[0] + xs.length",
        "def f :: &[|i64|] -> i16 -> i64u -> i64\nfn f xs a b = xs[a] + xs[b]",
        "def f :: i32 -> [|i64|]\nfn f n = new [|i64|](n, i -> i)",
        "def f :: [|&mut i64 -> unit|]\nfn f = [|x -> { *x = 1; }|]",
    ] {
        accepts(source);
    }
    let values = vec!["1"; 1025].join(", ");
    accepts(&format!("def f :: [|i64|]\nfn f = [|{values}|]"));
    let module = analyze("def f :: [|i32|]\nfn f = [|1|]").unwrap();
    assert_eq!(
        module.functions[0]
            .signature
            .result
            .display(&module.types()),
        "[|i32|]"
    );
}

#[test]
fn lists_are_distinct_from_arrays_and_reject_invalid_types() {
    for (source, code) in [
        ("[||]", "E1004"),
        ("def f :: [|i64|]\nfn f = [1, 2]", "E1003"),
        ("def f :: [i64]\nfn f = [|1, 2|]", "E1003"),
        ("[|1, true|]", "E1003"),
        ("[|1][0]", "E0002"),
        ("[1|]", "E0002"),
        ("def f :: [|i64; 4|]\nfn f = [|1|]", "E0002"),
        ("new [|i64|](3)", "E0002"),
        ("new [|i64|](3, i -> i, 4)", "E0002"),
        ("new [|i64|](3.0, i -> i)", "E1003"),
        ("new [|i32|](3, i -> i)", "E1003"),
        ("new [|i64|](3, true)", "E1003"),
        ("new [|Missing|](3, i -> i)", "E1004"),
        ("export def f :: [|i32|] -> i64\nfn f a = a.length", "E1008"),
        ("record R { xs: [|R|] }", "E1010"),
    ] {
        rejects(source, code);
    }
}

#[test]
fn lists_are_deeply_immutable_but_bindings_can_be_replaced() {
    for (source, code) in [
        ("let mut a = [|1|]\na[0] = 2", "E1012"),
        ("let mut a = [|1|]\na.length = 2", "E1012"),
        ("let mut a = [|1|]\n&mut a[0]", "E1014"),
        ("let mut a = [|[|1|]|]\na[0][0] = 2", "E1012"),
        ("let mut a = [|[1]|]\n&mut a[0]", "E1014"),
        (
            "record R { x: i64 }\nlet mut a = [|R { x: 1 }|]\na[0].x = 2",
            "E1012",
        ),
        (
            "record R { x: i64 }\nlet mut a = [|R { x: 1 }|]\n&mut a[0].x",
            "E1014",
        ),
        (
            "def f :: &mut [|i64|] -> unit\nfn f a = { a[0] = 1; }",
            "E1012",
        ),
        (
            "def f :: &mut [|i64|] -> unit\nfn f a = { let r = &mut a[0]; *r = 1; }",
            "E1014",
        ),
        ("let mut n = 0\nlet a = [|&mut n|]\n*a[0] = 1", "E1005"),
        (
            "let mut n = 0\nlet r = &mut n\nlet a = [|&r|]\n**a[0] = 1",
            "E1005",
        ),
        (
            "def wrap :: 'a -> [|'a|]\nfn wrap x = [|x|]\nlet mut n = 0\nlet a = wrap (&mut n)\n*a[0] = 1",
            "E1005",
        ),
        ("def f :: [|&mut i64|] -> unit\nfn f a = {}", "E1005"),
        ("def f :: [|&&mut i64|] -> unit\nfn f a = {}", "E1005"),
        ("def f :: [|& &mut i64|] -> unit\nfn f a = {}", "E1005"),
        ("new [|[&mut i64]|](0, i -> [])", "E1005"),
        ("new [[|&mut i64|]](0, i -> [||])", "E1005"),
    ] {
        rejects(source, code);
    }
    accepts(
        "def replace :: &mut [|string|] -> unit
         fn replace a = { *a = new [|string|](3, i -> \"x\"); }
         def f :: i64
         fn f = { let mut a = [|\"old\"|]; replace (&mut a); a.length }",
    );
}

#[test]
fn lists_preserve_ownership_and_borrow_lifetimes() {
    accepts(
        "def refs :: &string -> i64 -> [|&string|]
         fn refs s n = new [|&string|](n, i -> s)
         def f :: i64
         fn f = { let s = \"hello\"; let a = refs (&s) 2; a[0].length }",
    );
    for (source, code) in [
        ("let a = [|\"x\"|]\nlet b = a\na.length", "E1012"),
        ("let a = [|\"x\"|]\na[0]", "E1012"),
        ("[|\"x\"|][0]", "E1012"),
        (
            "record R { s: string }\nlet a = [|R { s: \"x\" }|]\na[0].s",
            "E1012",
        ),
        (
            "let a = [|\"x\"|]\nlet r = &a[0]\nlet b = a\nr.length",
            "E1014",
        ),
        (
            "let mut a = [|1|]\nlet r = &a[0]\nlet _ = a = [|2|]\n*r",
            "E1014",
        ),
        ("let mut a = [|1|]\na[{ a = [|2, 3|]; 0 }]", "E1014"),
        (
            "def f :: [|&string|]\nfn f = { let s = \"x\"; let r = &s; new [|&string|](2, i -> r) }",
            "E1013",
        ),
        (
            "def f :: i64\nfn f = { let mut s = \"x\"; let r = &s; let a = new [|&string|](2, i -> r); let b = a; s = \"changed\"; b[0].length }",
            "E1014",
        ),
        (
            "def f :: i64\nfn f = { let mut s = \"x\"; let r = &s; let a = new [|unit -> i64|](2, i -> u -> r.length); let b = a; s = \"changed\"; b[0] () }",
            "E1014",
        ),
        (
            "def f :: [|unit -> i64|]\nfn f = { let s = \"x\"; let r = &s; [|u -> r.length|] }",
            "E1013",
        ),
        (
            "let mut n = 0\nlet r = &mut n\nlet a: [|unit -> unit|] = [|u -> { *r = 1; }|]\na[0] ()",
            "E1005",
        ),
    ] {
        rejects(source, code);
    }
}

#[test]
fn lists_specialize_across_modules_and_type_classes() {
    let module = analyze_modules(&[
        (
            "Lists",
            "def identity :: [|'a|] -> [|'a|]\nfn identity a = a
                   def generate :: i64 -> (i64 -> 'a) -> [|'a|]\nfn generate n f = new [|'a|](n, f)
                   class Size<'a> { def size :: 'a -> i64 }
                   instance Size<[|i32|]> { fn size a = a.length }",
        ),
        (
            "Main",
            "let a = Lists.identity [|1i32|]
                  let b = Lists.identity [|2i32, 3|]
                  let c = Lists.generate 5 (i -> i as i32)
                  Lists.Size.size a + b.length + c.length",
        ),
    ])
    .unwrap();
    assert_eq!(
        module
            .functions
            .iter()
            .filter(|f| f.module == "Lists" && f.name.starts_with("identity"))
            .count(),
        1
    );
    llvm::emit(&module, llvm::Entry::Console).unwrap();
}

#[test]
fn runtime_fixture_uses_list_chunks_and_entry_allocas() {
    let module = analyze(include_str!("fixtures/lists/Lists.tz")).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert!(ir.contains("%tz.list = type { ptr, i64 }"));
        assert!(ir.contains("getelementptr inbounds { ptr, i64, i64, [0 x i64] }"));
        assert!(!ir.contains("getelementptr inbounds { ptr, i64 },"));
        assert!(ir.contains("phi ptr"));
        for body in ir.split("define ").skip(1) {
            let body = body.split("\n}").next().unwrap();
            if let Some((_, after_loop)) = body.split_once("\nloop:\n") {
                assert!(!after_loop.contains(" alloca "), "{body}");
            }
        }
    }
}

/// The text of the definition that starts with `header`, up to its closing brace.
fn definition<'a>(ir: &'a str, header: &str) -> &'a str {
    let start = ir
        .find(header)
        .unwrap_or_else(|| panic!("missing {header}\n{ir}"));
    let body = &ir[start..];
    &body[..body.find("\n}\n").unwrap()]
}

fn emit_library(source: &str, wasm: bool) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
    assert_eq!(
        ir,
        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
    );
    ir
}

#[test]
fn consed_chunks_grow_by_half_up_to_32_kib() {
    // The first chunk has the slots that fit 32 bytes with its 24-byte header, and one slot at least (so
    // the chunk of a `string` is 40 bytes, that of an `i128` 48), and a later one at most 32 KiB, in
    // slots of the element, with the slots aligned like it: 16-byte slots start at offset 32.
    let source = "export def i :: i64 -> i64\nfn i x = (List.cons x [||]).length
export def s :: i64 -> i64\nfn s x = (List.cons (\"a\" + \"b\") [||]).length + x
export def u :: i64 -> i64\nfn u x = (List.cons () [||]).length + x
export def w :: i64 -> i64\nfn w x = (List.cons (x as i128) [||]).length";
    for wasm in [false, true] {
        let ir = emit_library(source, wasm);
        for (symbol, chunk, first, largest) in [
            ("i64", "{ ptr, i64, i64, [0 x i64] }", 1, 4093),
            ("string", "{ ptr, i64, i64, [0 x %tz.string] }", 1, 2046),
            ("i128", "{ ptr, i64, i64, [0 x i128] }", 1, 2046),
            ("unit", "{ ptr, i64, i64, [0 x i8] }", 8, 32744),
        ] {
            let header = format!("define internal %tz.list @tz.builtin.List.cons.{symbol}(");
            let body = definition(&ir, &header);
            assert!(body.contains(chunk), "{symbol}\n{body}");
            assert!(
                body.contains("icmp ugt i64 %v") && body.contains(&format!(", {largest}\n")),
                "{symbol} caps a chunk at {largest} slots\n{body}"
            );
            assert!(
                body.contains(&format!("i64 {first}, i64 %v")),
                "{symbol} starts with {first} slots\n{body}"
            );
            assert_eq!(body.matches("@tz.alloc(").count(), 1, "{symbol}\n{body}");
        }
    }
}

#[test]
fn a_list_built_at_once_is_one_chunk_and_the_empty_list_has_none() {
    let source = "export def literal :: i64 -> i64\nfn literal x = (new [|x, 2, 3|]).length
export def empty :: i64 -> i64\nfn empty x = { let values: [|i64|] = [||]; values.length + x }
export def generated :: i64 -> i64\nfn generated n = (new [|i64|](n, i -> i)).length
export def copied :: i64 -> i64\nfn copied n = { let values = new [|i64|](n, i -> i); let borrowed = &values; let copy = *borrowed; copy.length + values.length }";
    for wasm in [false, true] {
        let ir = emit_library(source, wasm);
        let function = |name: &str| definition(&ir, &format!(" @tz.fn.Main.{name}("));
        assert_eq!(function("literal").matches("@tz.alloc(").count(), 1);
        assert_eq!(function("empty").matches("@tz.alloc(").count(), 0);
        // The length check of the allocation size comes before the chunk is allocated.
        let generated = function("generated");
        assert_eq!(generated.matches("@tz.alloc(").count(), 1, "{generated}");
        assert!(
            generated.find("udiv i64 9223372036854775807").unwrap()
                < generated.find("@tz.alloc(").unwrap(),
            "{generated}"
        );
        // A copy allocates its chunk once, not once per element.
        let copied = function("copied");
        assert_eq!(copied.matches("@tz.alloc(").count(), 2, "{copied}");
    }
}

#[test]
fn a_list_walk_counts_the_slots_of_each_chunk_in_an_inner_loop() {
    // The walk of a borrowed list is an outer loop over chunks around a counted loop over the live
    // slots of a chunk from a base address, the shape of a loop over an array, which LLVM
    // vectorizes. The chunk is the only pointer that the outer loop carries, its link is read once
    // after the slots, and no `select` makes the address of an element wait for a load.
    let source = "def each :: ref [|i64|] -> i64
fn each values = { let mut total = 0i64; for value in values do total = total + value; total }
export def run :: i64 -> i64
fn run n = { let values = new [|i64|](n, i -> i); each (ref values) }";
    for wasm in [false, true] {
        let ir = emit_library(source, wasm);
        let body = definition(&ir, " @tz.fn.Main.each(");
        // The position, the first slot and the counter of the inner loop.
        assert_eq!(body.matches(" = phi i64 [").count(), 3, "{body}");
        assert_eq!(body.matches(" = phi ptr [ %v").count(), 1, "{body}");
        let chunk = body
            .lines()
            .find_map(|line| {
                line.trim()
                    .split_once(" = phi ptr [ %v")
                    .map(|(name, _)| name)
            })
            .unwrap();
        assert_eq!(
            body.matches(&format!(" = load ptr, ptr {chunk}\n")).count(),
            1,
            "{body}"
        );
        assert!(!body.contains("select"), "{body}");
        // The element is addressed from the base by the counter, and not from the chunk.
        assert_eq!(
            body.matches("getelementptr inbounds i64, ptr").count(),
            1,
            "{body}"
        );
    }
}

/// The text of every definition whose name starts with `prefix`, up to its closing brace.
fn definitions_named<'a>(ir: &'a str, prefix: &str) -> Vec<&'a str> {
    ir.split("\ndefine ")
        .skip(1)
        .filter(|text| {
            text.split('(')
                .next()
                .is_some_and(|header| header.contains(prefix))
        })
        .map(|text| text.split("\n}").next().unwrap())
        .collect()
}

#[test]
fn copies_of_elements_that_own_nothing_move_whole_chunks_as_bytes() {
    // `List.copy`, `List.to_array` and `Array.to_list` copy the slots of `i64` as bytes, one
    // `llvm.memcpy` per chunk, of the width of the pointer: `i32` on wasm32. A list of lists still
    // clones its elements one by one.
    let source = "export def run :: i64 -> i64
fn run n =
    let values = new [|i64|](n, i -> i)
    let copy = List.copy (ref values)
    let array = List.to_array (ref copy)
    let back = Array.to_list (ref array)
    let nested = new [|[|i64|]|](n, i -> [|i|])
    let nested_copy = List.copy (ref nested)
    back.length + nested_copy.length";
    for wasm in [false, true] {
        let ir = emit_library(source, wasm);
        let width = if wasm { "i32" } else { "i64" };
        let call = format!("call void @llvm.memcpy.p0.p0.{width}(");
        let declaration = format!("declare void @llvm.memcpy.p0.p0.{width}(");
        assert_eq!(ir.matches(&declaration).count(), 1, "{wasm}");
        // The integers that a body carries from one iteration to the next: the position and the
        // first slot of a chunk, and the counter of a loop over its slots.
        let integers = |body: &str| body.matches(" = phi i64 [").count();
        for (prefix, carried) in [
            ("@tz.builtin.List.to_array.i64", 2),
            ("@tz.builtin.Array.to_list.i64", 0),
        ] {
            let bodies = definitions_named(&ir, prefix);
            let [body] = bodies.as_slice() else {
                panic!("{prefix}\n{ir}")
            };
            assert_eq!(body.matches(&call).count(), 1, "{prefix}\n{body}");
            assert_eq!(integers(body), carried, "{prefix}\n{body}");
        }
        // `List.copy` of `i64` is a loop over chunks that copies each as bytes, and of lists a
        // loop over the slots of a chunk that clones the list of each.
        let copies = definitions_named(&ir, "@tz.fn.List.copy.");
        assert!(
            copies.iter().any(|body| body.contains("[0 x i64] }, ptr")
                && body.matches(&call).count() == 1
                && integers(body) == 2),
            "{wasm}\n{}",
            copies.join("\n}\n")
        );
        assert!(
            copies
                .iter()
                .any(|body| body.contains("getelementptr inbounds %tz.list, ptr")
                    && integers(body) > 2),
            "{wasm}\n{}",
            copies.join("\n}\n")
        );
    }
}

#[test]
fn the_first_chunk_of_a_list_that_owns_nothing_is_freed_before_the_loop_over_the_others() {
    // LLVM reads the link of a chunk that was just made from the stores that wrote it, so the loop
    // and the allocation of a list that one function builds and drops go away.
    let source = "export def numbers :: i64 -> i64
fn numbers n = (new [|i64|](n, i -> i)).length";
    for wasm in [false, true] {
        let ir = emit_library(source, wasm);
        let numbers = definition(&ir, " @tz.fn.Main.numbers(");
        let free = "call void @tz.free(";
        assert_eq!(numbers.matches(free).count(), 2, "{numbers}");
        assert_eq!(numbers.matches(" = phi ptr [ %v").count(), 1, "{numbers}");
        let loop_chunk = numbers.find(" = phi ptr [ %v").unwrap();
        assert!(numbers.find(free).unwrap() < loop_chunk, "{numbers}");
    }
}

#[test]
fn list_cons_pattern_tail_handoff_ir() {
    let source = r#"
def rec by_pattern :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    match xs with
    | [||] -> acc
    | v :: rest -> by_pattern rest (acc + v)

def rec by_two :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    match xs with
    | [||] -> acc
    | [|v|] -> acc + v
    | a :: b :: rest -> by_two rest (acc + a + b)

def rec guarded :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    match xs with
    | [||] -> acc
    | v :: rest when v > 0 -> guarded rest (acc + v)
    | _ :: rest -> guarded rest acc

def live_after :: own [|i64|] -> ([|i64|] * i64) = \xs ->
    match xs with
    | [||] -> ([||], 0)
    | _ :: rest -> (rest, xs.length)

def borrowed :: ref [|i64|] -> [|i64|] = \xs ->
    match xs with
    | [||] -> [||]
    | _ :: rest -> rest

def with_as :: own [|i64|] -> ([|i64|] * [|i64|]) = \xs ->
    match xs with
    | [||] -> ([||], [||])
    | (_ :: rest) as all -> (rest, all)

def or_arm :: own [|i64|] -> [|i64|] = \xs ->
    match xs with
    | [||] -> [||]
    | (0 :: rest) | (1 :: rest) -> rest
    | _ :: rest -> rest

def read_only :: own [|i64|] -> i64 = \xs ->
    match xs with
    | [||] -> 0
    | v :: rest -> v + List.len (ref rest)

export def entry :: i64 -> i64
fn entry n =
    let xs = new [|i64|](n, i -> i)
    by_pattern (List.copy (ref xs)) 0 +
        by_two (List.copy (ref xs)) 0 +
        guarded (List.copy (ref xs)) 0 +
        (match live_after (List.copy (ref xs)) with | (r, m) -> r.length + m) +
        (borrowed (ref xs)).length +
        (match with_as (List.copy (ref xs)) with | (r, a) -> r.length + a.length) +
        (or_arm (List.copy (ref xs))).length +
        read_only xs
"#;
    for wasm in [false, true] {
        let ir = emit_library(source, wasm);
        let by_pattern = definition(&ir, " @tz.fn.Main.by_pattern(");
        assert!(!by_pattern.contains("@tz.alloc("), "{by_pattern}");
        assert!(!by_pattern.contains("llvm.memcpy"), "{by_pattern}");
        assert!(
            by_pattern.contains("store %tz.list zeroinitializer, ptr "),
            "{by_pattern}"
        );
        let zero = by_pattern
            .find("store %tz.list zeroinitializer, ptr ")
            .unwrap();
        let back = by_pattern.rfind("br label %loop").unwrap();
        assert!(zero < back, "{by_pattern}");

        let by_two = definition(&ir, " @tz.fn.Main.by_two(");
        assert!(!by_two.contains("@tz.alloc("), "{by_two}");
        assert!(!by_two.contains("llvm.memcpy"), "{by_two}");
        let handoff_and_after = by_two
            .rsplit("store %tz.list zeroinitializer, ptr ")
            .nth(1)
            .unwrap();
        let handoff = handoff_and_after.split_once("store %tz.list %v").unwrap().0;
        assert_eq!(
            handoff
                .lines()
                .filter(|line| line.contains(" = icmp eq i64 ") && line.ends_with(", 1"))
                .count(),
            2,
            "{handoff}"
        );
        assert_eq!(
            handoff.matches("call void @tz.free(").count(),
            2,
            "{handoff}"
        );

        // Guarded arm performs the handoff after the guard check branch.
        let guarded = definition(&ir, " @tz.fn.Main.guarded(");
        assert!(!guarded.contains("@tz.alloc("), "{guarded}");
        let (before_guard, after_guard) = guarded.split_once("icmp sgt i64 ").unwrap();
        assert_eq!(
            before_guard
                .matches("store %tz.list zeroinitializer, ptr ")
                .count(),
            1,
            "only the empty-list arm before the guard should zero the subject:\n{before_guard}"
        );
        assert!(
            after_guard.contains("store %tz.list zeroinitializer, ptr "),
            "{after_guard}"
        );

        // Fallback cases keep cloning (or viewing for `read_only`).
        for name in ["live_after", "borrowed", "with_as", "or_arm"] {
            let body = definition(&ir, &format!(" @tz.fn.Main.{name}("));
            assert!(
                body.contains("@tz.alloc("),
                "{name} should keep cloning:\n{body}"
            );
        }
        let read_only = definition(&ir, " @tz.fn.Main.read_only(");
        assert!(!read_only.contains("@tz.alloc("), "{read_only}");
        assert!(
            !read_only.contains("store %tz.list zeroinitializer"),
            "{read_only}"
        );
    }
}

#[test]
fn pattern_handoff_has_zero_allocs_and_matches_tail_frees() {
    let source = r#"
def rec build :: own i64 -> own [|i64|] -> [|i64|] = \n acc ->
    if n == 0 then acc else build (n - 1) (List.cons n acc)

def rec by_pattern :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    match xs with
    | [||] -> acc
    | v :: rest -> by_pattern rest (acc + v)

def rec by_two :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    match xs with
    | [||] -> acc
    | [|v|] -> acc + v
    | a :: b :: rest -> by_two rest (acc + a + b)

def rec by_tail :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    if List.is_empty (ref xs) then acc
    else
        let v = List.head (ref xs)
        by_tail (List.tail xs) (acc + v)

def by_while_let :: own [|i64|] -> i64 = \list ->
    let mut todo = list
    let mut total = 0
    while let head :: tail = todo do
        total += head
        todo = tail
    total

def by_while_let_len :: own [|i64|] -> i64 = \list ->
    let mut todo = list
    let mut total = 0
    while let head :: tail = todo do
        total += head
        todo = tail
    total + todo.length

def by_for_if_let :: own [|i64|] -> i64 = \list ->
    let mut todo = list
    let mut total = 0
    for _ in 0 .. 999 do
        if let head :: tail = todo then
            total += head
            todo = tail
    total

test "1000-element cons-pattern handoff allocates zero times" =
    let xs1 = build 1000 [||]
    let s1 = Alloc.snapshot ()
    let r1 = by_pattern xs1 0
    let d1 = Alloc.since s1
    let xs2 = build 1000 [||]
    let s2 = Alloc.snapshot ()
    let r2 = by_two xs2 0
    let d2 = Alloc.since s2
    let xs3 = build 1000 [||]
    let s3 = Alloc.snapshot ()
    let r3 = by_tail xs3 0
    let d3 = Alloc.since s3
    let xs4 = build 1000 [||]
    let s4 = Alloc.snapshot ()
    let r4 = by_while_let xs4
    let d4 = Alloc.since s4
    let xs5 = build 1000 [||]
    let s5 = Alloc.snapshot ()
    let r5 = by_while_let_len xs5
    let d5 = Alloc.since s5
    let xs6 = build 1000 [||]
    let s6 = Alloc.snapshot ()
    let r6 = by_for_if_let xs6
    let d6 = Alloc.since s6
    assert (r1 == 500500 && r2 == 500500 && r3 == 500500 && r4 == 500500 && r5 == 500500 && r6 == 500500)
    assert (d1.allocs == 0 && d2.allocs == 0 && d3.allocs == 0 && d4.allocs == 0 && d5.allocs == 0 && d6.allocs == 0)
    assert (d1.frees == d3.frees && d2.frees == d3.frees && d4.frees == d3.frees && d5.frees == d3.frees && d6.frees == d3.frees && d1.frees == 14)
"#;
    let module = analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
    use tsuzuri::driver::{Target, TestOptions, run_tests};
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
            assert_eq!(report.results.len(), 1);
            assert!(
                report.results[0].failure.is_none(),
                "{target:?} -O{optimization}: {:?}",
                report.results[0].failure
            );
        }
    }
}
