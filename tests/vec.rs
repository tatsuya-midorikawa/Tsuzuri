use tsuzuri::driver::{Backend, Target, TestOptions, run_tests};
use tsuzuri::syntax::Edition;
use tsuzuri::trap::{TrapKind, TrapSource, side_table};
use tsuzuri::{analyze, analyze_modules, analyze_with_edition, check::Type, llvm};

#[test]
fn vec_types_are_parametric_owned_and_noncopy() {
    let module = analyze("def identity :: Vec<'a> -> Vec<'a>\nfn identity value = value").unwrap();
    let ty = Type::Vec(Box::new(Type::I64));
    assert_eq!(ty.display(&module.types()), "Vec<i64>");
    assert!(!ty.is_copy(&module.types()));
    assert!(ty.needs_drop(&module.types()));
    for (source, code) in [
        (
            "def twice :: Vec<i64> -> Vec<i64>\nfn twice value = { let copy = value; value }",
            "E1012",
        ),
        ("record Invalid { value: Vec<ref mut i64> }", "E1013"),
        (
            "export def bad :: Vec<i64> -> i64\nfn bad values = values.length",
            "E1008",
        ),
        (
            "def bad :: Vec<i64, i64> -> unit\nfn bad value = ()",
            "E1004",
        ),
    ] {
        assert_eq!(analyze(source).unwrap_err().code, code, "{source}");
    }
}

#[test]
fn vec_access_cannot_move_borrowed_elements_or_invalidate_loans() {
    for (source, code) in [
        (
            "let values = Vec.push \"owned\" (Vec.empty())\nvalues[0]",
            "E1012",
        ),
        (
            "let values = Vec.push \"owned\" (Vec.empty())\nVec.get 0 (ref values)",
            "E1005",
        ),
        (
            "let values = Vec.push 1 (Vec.empty())\nlet borrowed = Vec.at 0 (ref values)\nlet changed = Vec.push 2 values\nderef borrowed",
            "E1014",
        ),
        (
            "let borrowed = { let values = Vec.push 1 (Vec.empty()); Vec.at 0 (ref values) }\nderef borrowed",
            "E1013",
        ),
        (
            "let mut values = Vec.push 1 (Vec.empty())\nref mut values[0]",
            "E1014",
        ),
        ("type Vec = i64", "E1001"),
        ("union Vec = Empty", "E1001"),
    ] {
        assert_eq!(analyze(source).unwrap_err().code, code, "{source}");
    }
}

#[test]
fn vec_capacity_and_clone_lowering() {
    for source in [
        "let values = Vec.push 42 (Vec.empty())\nvalues[0]",
        "let values = Vec.push \"owned\" (Vec.empty())\n(Vec.at 0 (ref values)).length",
        "let values = Vec.of_array [1, 2]\nlet values = Vec.reserve 10 values\nlet values = Vec.swap 0 1 values\nlet values = Vec.set 0 42 values\nlet array = Vec.to_array values\narray[0]",
        "let values = Vec.push 42 (Vec.empty())\nmatch Vec.pop values with | (remaining, item) -> Vec.len (ref remaining) + Maybe.get item",
        "let values = Vec.push \"owned\" (Vec.empty())\nlet values = Vec.truncate 0 values\nlet values = Vec.clear values\nVec.len (ref values)",
        "let values: Vec<i64> = Vec.empty()\nVec.len (ref values)",
        "let values: Vec<string> = Vec.with_cap 4\nVec.cap (ref values)",
        "let values: Vec<i64> = Vec.with_cap 4\nlet copy = Vec.clone (ref values)\nVec.is_empty (ref copy)",
    ] {
        let module = analyze(source).unwrap();
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(ir.matches("%tz.vec = type").count(), 1);
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

fn accepts(source: &str) {
    analyze(source).unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
}

/// C14: a view of the elements (`as_slice`, `as_mut_slice`, `at_mut`) borrows the whole `Vec`, so while it lives the
/// `Vec` cannot grow, move or be lent exclusively, and an exclusive view keeps every other use out; a view cannot
/// outlive the `Vec`.
#[test]
fn vec_views_block_the_vec_while_they_live() {
    let two = "let mut v = Vec.of_array [1, 2]\nlet more = [3]\n";
    for (body, code) in [
        // The slice of a Vec cannot be copied into that Vec: its shared borrow and the exclusive one overlap.
        (
            "Vec.extend_slice (Vec.as_slice (ref v)) (ref mut v)\nVec.len (ref v)",
            "E1014",
        ),
        (
            "v = Vec.add_range (Vec.as_slice (ref v)) v\nVec.len (ref v)",
            "E1014",
        ),
        (
            "v = Vec.insert_range 0 (Vec.as_slice (ref v)) v\nVec.len (ref v)",
            "E1014",
        ),
        // A live shared slice keeps the Vec from growing, moving and being lent exclusively.
        (
            "let s = Vec.as_slice (ref v)\nVec.push_mut 3 (ref mut v)\ns.length",
            "E1014",
        ),
        (
            "let s = Vec.as_slice (ref v)\nVec.extend_slice (ref more) (ref mut v)\ns.length",
            "E1014",
        ),
        (
            "let s = Vec.as_slice (ref v)\nv = Vec.clear v\ns.length",
            "E1014",
        ),
        (
            "let s = Vec.as_slice (ref v)\nlet moved = v\ns.length + Vec.len (ref moved)",
            "E1014",
        ),
        (
            "let s = Vec.as_slice (ref v)\nlet m = Vec.as_mut_slice (ref mut v)\ns.length + m.length",
            "E1014",
        ),
        // A live exclusive view keeps every other use out, reads too.
        (
            "let m = Vec.as_mut_slice (ref mut v)\nVec.len (ref v) + m.length",
            "E1014",
        ),
        (
            "let m = Vec.as_mut_slice (ref mut v)\nVec.push_mut 3 (ref mut v)\nm.length",
            "E1014",
        ),
        (
            "let e = Vec.at_mut 0 (ref mut v)\nVec.push_mut 3 (ref mut v)\nderef e",
            "E1014",
        ),
        (
            "let e = Vec.at_mut 0 (ref mut v)\nVec.extend_slice (ref more) (ref mut v)\nderef e",
            "E1014",
        ),
        (
            "let e = Vec.at_mut 0 (ref mut v)\nlet f = Vec.at_mut 1 (ref mut v)\nderef e + deref f",
            "E1014",
        ),
        ("let e = Vec.at_mut 0 (ref mut v)\nv[1] + deref e", "E1014"),
    ] {
        rejects(&format!("{two}{body}"), code);
    }
    // The views cannot outlive the Vec that they borrow.
    rejects(
        "def bad :: unit -> ref [i64]\nfn bad _u =\n    let v = Vec.of_array [1]\n    Vec.as_slice (ref v)\n0",
        "E1013",
    );
    rejects(
        "def bad :: unit -> i64\nfn bad _u =\n    let e = { let mut v = Vec.of_array [1]; Vec.at_mut 0 (ref mut v) }\n    deref e\n0",
        "E1013",
    );
}

/// C14 and A31: `extend_slice`, `add_range` and `insert_range` store what the slice's elements hold (not the borrow of
/// the slice) in the `Vec`, and a store through `at_mut` is a store into the `Vec`: a borrow of a local cannot leave
/// through a reference parameter or outlive the local that way.
#[test]
fn copies_and_element_writes_keep_the_loans_of_the_elements() {
    for (source, code) in [
        (
            "def fill :: ref mut Vec<ref i64> -> unit\nfn fill out =\n    let x = 5\n    let src = [ref x]\n    Vec.extend_slice (ref src) out\n0",
            "E1013",
        ),
        (
            "def put :: ref mut Vec<ref i64> -> unit\nfn put out =\n    let x = 5\n    let slot = Vec.at_mut 0 out\n    deref slot = ref x\n0",
            "E1013",
        ),
        (
            "def f :: unit -> i64\nfn f _u =\n    let mut v: Vec<ref i64> = Vec.empty()\n    let r = { let x = 5; let src = [ref x]; Vec.extend_slice (ref src) (ref mut v); 0 }\n    deref (Vec.at 0 (ref v)) + r\nf ()",
            "E1013",
        ),
        (
            "def f :: unit -> i64\nfn f _u =\n    let y = 1\n    let mut v: Vec<ref i64> = Vec.of_array [ref y]\n    let r = { let x = 5; let src = [ref x]; v = Vec.add_range (ref src) v; 0 }\n    deref (Vec.at 0 (ref v)) + r\nf ()",
            "E1013",
        ),
        (
            "def f :: unit -> i64\nfn f _u =\n    let y = 1\n    let mut v: Vec<ref i64> = Vec.of_array [ref y]\n    let r = { let x = 5; let src = [ref x]; v = Vec.insert_range 0 (ref src) v; 0 }\n    deref (Vec.at 0 (ref v)) + r\nf ()",
            "E1013",
        ),
    ] {
        rejects(source, code);
    }
    // The Vec keeps the borrows of `x` that the elements hold, not the borrow of the source array, which moves freely
    // after the call.
    for copy in [
        "let mut v: Vec<ref i64> = Vec.empty()\n    Vec.extend_slice (ref src) (ref mut v)",
        "let v: Vec<ref i64> = Vec.add_range (ref src) (Vec.empty())",
        "let v: Vec<ref i64> = Vec.insert_range 0 (ref src) (Vec.empty())",
    ] {
        accepts(&format!(
            "def f :: unit -> i64\nfn f _u =\n    let x = 5\n    let src = [ref x]\n    {copy}\n    let moved = src\n    deref (Vec.at 0 (ref v)) + moved.length\nf ()"
        ));
    }
}

/// C14: a view ends with its last use, shared slices coexist, and the Vec grows again afterwards.
#[test]
fn vec_views_end_with_their_last_use() {
    for body in [
        "let s = Vec.as_slice (ref v)\nlet t = Vec.as_slice (ref v)\ns.length + t.length + Vec.len (ref v)",
        "let s = Vec.as_slice (ref v)\nlet n = Array.sum s\nVec.push_mut n (ref mut v)\nVec.len (ref v)",
        "let m = Vec.as_mut_slice (ref mut v)\nArray.sort_mut m\nVec.push_mut 3 (ref mut v)\nv[0]",
        "let e = Vec.at_mut 1 (ref mut v)\nderef e = 7\nVec.extend_slice (ref more) (ref mut v)\nv[1] + Vec.len (ref v)",
        "Vec.extend_slice (ref more) (ref mut v)\nlet moved = more\nVec.len (ref v) + moved.length",
        "let copy = Vec.clone (ref v)\nVec.extend_slice (Vec.as_slice (ref copy)) (ref mut v)\nVec.len (ref v)",
    ] {
        accepts(&format!(
            "let mut v = Vec.of_array [2, 1]\nlet more = [3]\n{body}"
        ));
    }
}

fn function_body<'a>(ir: &'a str, prefix: &str) -> &'a str {
    let start = ir
        .lines()
        .position(|line| line.starts_with("define") && line.contains(prefix))
        .unwrap_or_else(|| panic!("no function {prefix}:\n{ir}"));
    let offset: usize = ir.lines().take(start).map(|line| line.len() + 1).sum();
    let body = &ir[offset..];
    &body[..body.find("\n}\n").map_or(body.len(), |end| end + 2)]
}

/// C14: the copies from a slice lower to one `llvm.memcpy` for elements that need no clone, and no temporary array is
/// allocated or freed on the way (`add_range` and `insert_range` used to copy the slice into one first).
#[test]
fn slice_copies_lower_to_memcpy_without_a_temporary_array() {
    let source = "export def copied :: i64\nfn copied =\n    let more: [ubyte] = [1, 2, 3]\n    let mut values: Vec<ubyte> = Vec.with_cap 8\n    Vec.extend_slice (ref more) (ref mut values)\n    let values = Vec.add_range (ref more) values\n    let values = Vec.insert_range 1 (ref more) values\n    Vec.len (ref values)\n";
    let module = analyze_modules(&[("Main.tz", source)])
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        let width = if wasm { "i32" } else { "i64" };
        let extend = function_body(&ir, "@tz.builtin.Vec.__extend_slice.");
        assert_eq!(
            extend
                .matches(&format!("call void @llvm.memcpy.p0.p0.{width}("))
                .count(),
            1,
            "{extend}"
        );
        assert!(!extend.contains("@llvm.memmove"), "{extend}");
        let insert = function_body(&ir, "@tz.builtin.Vec.__insert_slice.");
        assert!(insert.contains("@llvm.memmove"), "{insert}");
        assert!(insert.contains("@llvm.memcpy"), "{insert}");
        assert_eq!(
            ir.matches("declare void @llvm.memcpy.p0.p0.").count(),
            1,
            "{ir}"
        );
        // The copies only grow the buffer: they neither allocate nor free a block of their own.
        for function in [extend, insert] {
            assert!(
                !function.contains("@tz.alloc") && !function.contains("@tz.free"),
                "{function}"
            );
        }
        // The std functions hand the slice to the copies, not to `Vec.__splice` through a temporary array.
        for (wrapper, builtin) in [
            ("@tz.fn.Vec.extend_slice.", "Vec.__extend_slice"),
            ("@tz.fn.Vec.add_range.", "Vec.__extend_slice"),
            ("@tz.fn.Vec.insert_range.", "Vec.__insert_slice"),
        ] {
            let body = function_body(&ir, wrapper);
            assert!(body.contains(builtin), "{body}");
            assert!(
                !body.contains("__splice") && !body.contains("@tz.alloc"),
                "{body}"
            );
        }
    }
}

/// C14: with room reserved, the copies from a slice allocate nothing: no temporary array and no growth. Elements that
/// need a clone allocate one block each and nothing else. On native and WASM at -O0 and -O3.
#[test]
fn slice_copies_into_reserved_room_allocate_nothing() {
    let source = "test \"flat copies allocate nothing\" =\n    let more: [ubyte] = [1, 2, 3, 4, 5]\n    let mut values: Vec<ubyte> = Vec.with_cap 32\n    let start = Alloc.snapshot ()\n    Vec.extend_slice (ref more) (ref mut values)\n    let values = Vec.add_range (ref more) values\n    let values = Vec.insert_range 2 (ref more) values\n    let used = Alloc.since start\n    Test.is_true (used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && Vec.len (ref values) == 15 && values[2] == 1 && values[7] == 3)\n\ntest \"nested copies allocate one block per element\" =\n    let more = [[1, 2], [3]]\n    let mut values: Vec<[i64]> = Vec.with_cap 8\n    let start = Alloc.snapshot ()\n    Vec.extend_slice (ref more) (ref mut values)\n    let values = Vec.add_range (ref more) values\n    let values = Vec.insert_range 0 (ref more) values\n    let used = Alloc.since start\n    Test.is_true (used.allocs == 6 && used.reallocs == 0 && used.frees == 0 && Vec.len (ref values) == 6)\n\ntest \"views allocate nothing\" =\n    let mut values = Vec.of_array [3, 1, 2]\n    let start = Alloc.snapshot ()\n    let total = Array.sum (Vec.as_slice (ref values))\n    Array.sort_mut (Vec.as_mut_slice (ref mut values))\n    let slot = Vec.at_mut 2 (ref mut values)\n    deref slot = deref slot + total\n    let used = Alloc.since start\n    Test.is_true (used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && values[0] == 1 && values[2] == 9)\n";
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), 3);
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

/// C14: the views neither allocate nor copy, and `as_slice` cannot trap, so functions that promise so may take them;
/// `at_mut` checks its index and `extend_slice` may grow the buffer.
#[test]
fn vec_views_keep_the_effect_promises() {
    accepts(
        "@no_alloc\n@no_trap\n@no_copy\ndef total :: ref Vec<i64> -> i64\nfn total values = Array.sum (Vec.as_slice values)\n@no_alloc\n@no_copy\ndef sort_all :: ref mut Vec<i64> -> unit\nfn sort_all values = Array.sort_mut (Vec.as_mut_slice values)\n@no_alloc\n@no_copy\ndef bump :: ref mut Vec<i64> -> unit\nfn bump values =\n    let slot = Vec.at_mut 0 values\n    deref slot = deref slot + 1\n0",
    );
    rejects(
        "@no_trap\ndef bump :: ref mut Vec<i64> -> unit\nfn bump values =\n    let slot = Vec.at_mut 0 values\n    deref slot = deref slot + 1\n0",
        "E1031",
    );
    rejects(
        "@no_alloc\ndef grow :: ref mut Vec<i64> -> unit\nfn grow values =\n    let more = [1]\n    Vec.extend_slice (ref more) values\n0",
        "E1031",
    );
}

/// C16: `Vec.extend_from_within` copies a range of the `Vec`'s own elements, so no slice borrows the `Vec` while it
/// grows. The arguments before the `Vec` may read it (it is lent last), but a pipeline lends it first, and a live view
/// or element reference keeps it from growing. The elements must be `Copy`. Elements that hold borrows (`Vec<ref i64>`)
/// keep their loans with the `Vec`'s owner: the copy adds none and drops none. Growing and checking the range are the
/// effects `alloc` and `trap`.
#[test]
fn extend_from_within_keeps_the_borrow_rules() {
    let three = "let mut v = Vec.of_array [1, 2, 3]\n";
    for body in [
        "Vec.extend_from_within (Vec.len (ref v) - 2) 2 (ref mut v)\nv[4]",
        "ref mut v |> Vec.extend_from_within 0 1\nv[3]",
        "Vec.extend_from_within 3 0 (ref mut v)\nVec.len (ref v)",
        "let n = Vec.len (ref v)\nVec.extend_from_within 0 n (ref mut v)\nVec.extend_from_within n n (ref mut v)\nv[8]",
    ] {
        accepts(&format!("{three}{body}"));
    }
    for (body, code) in [
        (
            "ref mut v |> Vec.extend_from_within (Vec.len (ref v) - 1) 1\nv[3]",
            "E1014",
        ),
        (
            "let s = Vec.as_slice (ref v)\nVec.extend_from_within 0 1 (ref mut v)\ns.length",
            "E1014",
        ),
        (
            "let e = Vec.at 0 (ref v)\nVec.extend_from_within 0 1 (ref mut v)\nderef e",
            "E1014",
        ),
        ("Vec.extend_from_within 0i32 1 (ref mut v)\nv[3]", "E1003"),
        ("Vec.extend_from_within 0 1 (ref v)\nv[3]", "E1003"),
    ] {
        rejects(&format!("{three}{body}"), code);
    }
    rejects(
        "let mut v = Vec.of_array [\"a\"]\nVec.extend_from_within 0 1 (ref mut v)\n0",
        "E1005",
    );
    // The copies read the same locals, and a function that gets the `Vec` stores no loan of its own.
    accepts(
        "def f :: unit -> i64\nfn f _u =\n    let x = 5\n    let mut v: Vec<ref i64> = Vec.of_array [ref x]\n    Vec.extend_from_within 0 1 (ref mut v)\n    deref (Vec.at 1 (ref v)) + 0\nf ()",
    );
    accepts(
        "def dup :: ref mut Vec<ref i64> -> unit\nfn dup out = Vec.extend_from_within 0 1 out\n0",
    );
    // The `Vec` still borrows `x` after the copy: `x` cannot change while it lives, nor die first.
    rejects(
        "def f :: unit -> i64\nfn f _u =\n    let mut x = 5\n    let mut v: Vec<ref i64> = Vec.of_array [ref x]\n    Vec.extend_from_within 0 1 (ref mut v)\n    x = 6\n    deref (Vec.at 1 (ref v)) + 0\nf ()",
        "E1014",
    );
    rejects(
        "def f :: unit -> i64\nfn f _u =\n    let mut v: Vec<ref i64> = Vec.empty()\n    let r = { let x = 5; Vec.push_mut (ref x) (ref mut v); Vec.extend_from_within 0 1 (ref mut v); 0 }\n    deref (Vec.at 1 (ref v)) + r\nf ()",
        "E1013",
    );
    accepts(
        "@no_copy\n@terminates\ndef dup :: ref mut Vec<i64> -> unit\nfn dup values = Vec.extend_from_within 0 1 values\n0",
    );
    for attribute in ["no_alloc", "no_trap"] {
        rejects(
            &format!(
                "@{attribute}\ndef dup :: ref mut Vec<i64> -> unit\nfn dup values = Vec.extend_from_within 0 1 values\n0"
            ),
            "E1031",
        );
    }
}

/// C16: the copy checks its range once, before anything changes (unsigned, so a negative start or count fails too),
/// grows the buffer, and only then takes both ends from the grown buffer: `realloc` may have moved the elements. Elements
/// that need no clone go with one `llvm.memcpy`; nothing else is allocated or freed. The same IR on every run.
#[test]
fn extend_from_within_lowers_to_one_check_and_a_memcpy_from_the_grown_buffer() {
    let source = "export def copied :: i64\nfn copied =\n    let mut values: Vec<i64> = Vec.with_cap 2\n    Vec.push_mut 7 (ref mut values)\n    Vec.extend_from_within 0 1 (ref mut values)\n    Vec.extend_from_within 0 2 (ref mut values)\n    Vec.len (ref values)\n";
    let module = analyze_modules(&[("Main.tz", source)])
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        let body = function_body(&ir, "@tz.builtin.Vec.__extend_from_within.");
        let lines: Vec<&str> = body.lines().map(str::trim).collect();
        let first_branch = lines
            .iter()
            .position(|line| line.starts_with("br "))
            .unwrap();
        for check in [
            "icmp ule i64 %arg0, %v1",
            "sub i64 %v1, %arg0",
            "icmp ule i64 %arg1, %v3",
            "and i1 %v2, %v4",
        ] {
            assert!(
                lines[..first_branch]
                    .iter()
                    .any(|line| line.ends_with(check)),
                "{check}\n{body}"
            );
        }
        assert!(
            lines[first_branch].starts_with("br i1 %v5, label %b0, label %b1"),
            "{body}"
        );
        let realloc = lines
            .iter()
            .position(|line| line.contains("call ptr @tz.realloc("))
            .unwrap();
        let grown = lines
            .iter()
            .position(|line| line.contains(" = phi %tz.vec "))
            .unwrap();
        let data = lines[grown + 1];
        let name = lines[grown].split(" = ").next().unwrap();
        assert!(
            data.ends_with(&format!("extractvalue %tz.vec {name}, 0")),
            "{body}"
        );
        let base = data.split(" = ").next().unwrap();
        let source_slot = lines
            .iter()
            .position(|line| {
                line.ends_with(&format!(
                    "getelementptr inbounds i64, ptr {base}, i64 %arg0"
                ))
            })
            .unwrap_or_else(|| panic!("the source is not in the grown buffer\n{body}"));
        assert!(
            first_branch < realloc && realloc < grown && grown < source_slot,
            "{body}"
        );
        let width = if wasm { "i32" } else { "i64" };
        assert_eq!(
            body.matches(&format!("call void @llvm.memcpy.p0.p0.{width}("))
                .count(),
            1,
            "{body}"
        );
        assert_eq!(body.matches("store %tz.vec ").count(), 1, "{body}");
        for absent in ["@llvm.memmove", "@tz.alloc", "@tz.free"] {
            assert!(!body.contains(absent), "{absent}\n{body}");
        }
        let wrapper = function_body(&ir, "@tz.fn.Vec.extend_from_within.");
        assert!(wrapper.contains("Vec.__extend_from_within"), "{wrapper}");
    }
}

/// C16: with room reserved, the copy allocates nothing; past the capacity it reallocates once, to twice the capacity or
/// the new length; elements that need a clone allocate one block each. On native and WASM at -O0 and -O3.
#[test]
fn extend_from_within_allocates_only_to_grow() {
    let source = "test \"a copy into reserved room allocates nothing\" =\n    let mut values: Vec<i64> = Vec.with_cap 16\n    Vec.extend_slice (ref [1, 2, 3, 4]) (ref mut values)\n    let start = Alloc.snapshot ()\n    Vec.extend_from_within 1 3 (ref mut values)\n    Vec.extend_from_within 0 7 (ref mut values)\n    Vec.extend_from_within 14 0 (ref mut values)\n    let used = Alloc.since start\n    Test.is_true (used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && Vec.len (ref values) == 14 && Vec.cap (ref values) == 16 && values[4] == 2 && values[6] == 4 && values[13] == 4)\n\ntest \"a copy past the capacity reallocates once\" =\n    let mut values = Vec.of_array [1, 2, 3, 4]\n    let start = Alloc.snapshot ()\n    Vec.extend_from_within 1 3 (ref mut values)\n    let middle = Alloc.since start\n    Vec.extend_from_within 0 7 (ref mut values)\n    let used = Alloc.since start\n    Test.is_true (middle.reallocs == 1 && used.allocs == 0 && used.reallocs == 2 && used.frees == 0 && Vec.cap (ref values) == 16 && Vec.len (ref values) == 14 && values[6] == 4 && values[13] == 4)\n\ntest \"nested copies allocate one block per element\" =\n    let mut values: Vec<[i64]> = Vec.with_cap 8\n    Vec.push_mut [1, 2] (ref mut values)\n    Vec.push_mut [3] (ref mut values)\n    let start = Alloc.snapshot ()\n    Vec.extend_from_within 0 2 (ref mut values)\n    let used = Alloc.since start\n    Test.is_true (used.allocs == 2 && used.reallocs == 0 && used.frees == 0 && Vec.len (ref values) == 4 && (Vec.at 2 (ref values))[1] == 2 && (Vec.at 3 (ref values))[0] == 3)\n";
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), 3);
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

/// PR23: `Vec.push` and `Vec.push_mut` check only `length < capacity` (`icmp ult`) on the hot path
/// with zero `alloca`s and zero inline `@tz.realloc` calls, delegating growth and `AllocationSize`
/// traps to a single deduplicated `cold noinline` `@tz.vec.grow_one` helper. Under `--trap-info`,
/// the helper inherits `%tz.context` so `AllocationSize` / `AllocationFailure` attribute to the
/// caller's `Vec.push` / `Vec.push_mut` site.
#[test]
fn vec_push_hot_cold_split_and_single_check() {
    let source = "export def push_all :: i64 -> i64\nfn push_all n =\n    let mut a: Vec<i64> = Vec.empty()\n    let mut b: Vec<ubyte> = Vec.empty()\n    let mut c: Vec<string> = Vec.empty()\n    for i in 0 .. n do\n        Vec.push_mut i (ref mut a)\n        Vec.push_mut (i as ubyte) (ref mut b)\n        c = Vec.push_owned (str i) c\n    Vec.len (ref a) + Vec.len (ref b) + Vec.len (ref c)\n";
    let module = analyze_modules(&[("Main.tz", source)])
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        // Deduplicated single `cold noinline` slow-path helper across all element types.
        assert_eq!(
            ir.matches("define internal { ptr, i64 } @tz.vec.grow_one(")
                .count(),
            1,
            "{ir}"
        );
        let grow = function_body(&ir, "@tz.vec.grow_one(");
        let grow_header = grow.lines().next().unwrap();
        assert!(
            grow_header.contains("cold noinline nounwind"),
            "{grow_header}"
        );
        assert!(
            grow.contains("icmp ule i64 %arg1, 4611686018427387903"),
            "{grow}"
        );
        assert!(grow.contains("udiv i64 9223372036854775807"), "{grow}");
        assert!(grow.contains("call ptr @tz.realloc("), "{grow}");
        assert!(!grow.contains("alloca "), "{grow}");

        // Every `Vec.push` / `Vec.push_mut` builtin has 1 `icmp ult`, 0 `alloca`, 0 `@tz.realloc`.
        let mut checked = 0usize;
        for line in ir.lines() {
            if line.starts_with("define ")
                && (line.contains("@tz.builtin.Vec.push.")
                    || line.contains("@tz.builtin.Vec.push_mut."))
            {
                let symbol = line
                    .split_whitespace()
                    .find(|token| token.starts_with("@tz.builtin.Vec.push"))
                    .unwrap()
                    .split('(')
                    .next()
                    .unwrap();
                let body = function_body(&ir, symbol);
                assert!(!body.contains("alloca "), "{symbol}:\n{body}");
                assert!(!body.contains("@tz.realloc"), "{symbol}:\n{body}");
                assert_eq!(body.matches("icmp ").count(), 1, "{symbol}:\n{body}");
                assert!(body.contains("icmp ult i64 "), "{symbol}:\n{body}");
                assert_eq!(
                    body.matches("call { ptr, i64 } @tz.vec.grow_one(").count(),
                    1,
                    "{symbol}:\n{body}"
                );
                checked += 1;
            }
        }
        assert!(
            checked >= 3,
            "expected at least 3 Vec.push* builtins, saw {checked}"
        );

        // `--trap-info` attributes `AllocationSize` and `AllocationFailure` through `@tz.vec.grow_one`.
        let sources = [TrapSource {
            path: "Main.tz",
            text: source,
        }];
        let options = llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        };
        let trapped = llvm::emit_with_trap_info(&module, options, &sources).unwrap();
        let trapped_grow = function_body(&trapped.ir, "@tz.vec.grow_one(");
        assert!(
            trapped_grow
                .lines()
                .next()
                .unwrap()
                .contains("i32 %tz.context"),
            "{trapped_grow}"
        );
        assert!(
            trapped
                .trap_sites
                .iter()
                .any(|site| site.kind == TrapKind::AllocationSize),
            "expected AllocationSize trap site"
        );
        assert!(
            trapped
                .trap_sites
                .iter()
                .any(|site| site.kind == TrapKind::AllocationFailure),
            "expected AllocationFailure trap site"
        );
    }
}

/// PR23: capacity transitions (empty 0 -> 4 -> 8 -> 16 -> 32, non-power-of-two initial capacities
/// 1/2/3/5, Drop elements, zero-sized record elements, and hot multi-push loops) behave identically
/// across native (-O0, -O3, fast backend) and WebAssembly (-O0, -O3).
#[test]
fn vec_push_growth_boundaries_and_drop_elements() {
    let source = r#"record EmptyRec {}

test "empty Vec growth sequence matches 0->4->8->16->32 for push and push_mut" =
    let mut vm: Vec<i64> = Vec.empty()
    let mut vo: Vec<i64> = Vec.empty()
    let mut ok = Vec.cap (ref vm) == 0 && Vec.cap (ref vo) == 0
    for i in 0 ..= 16 do
        Vec.push_mut (i * 3) (ref mut vm)
        vo = Vec.push_owned (i * 3) vo
        let expected_cap = if i < 4 then 4 elif i < 8 then 8 elif i < 16 then 16 else 32
        ok = ok && Vec.len (ref vm) == i + 1 && Vec.cap (ref vm) == expected_cap
        ok = ok && Vec.len (ref vo) == i + 1 && Vec.cap (ref vo) == expected_cap
    for i in 0 ..= 16 do
        ok = ok && vm[i] == i * 3 && vo[i] == i * 3
    Test.is_true ok

test "non-power-of-two with_capacity doubles cleanly" =
    let mut v1: Vec<i64> = Vec.with_cap 1
    let mut v2: Vec<i64> = Vec.with_cap 2
    let mut v3: Vec<i64> = Vec.with_cap 3
    let mut v5: Vec<i64> = Vec.with_cap 5
    for i in 0 ..= 6 do
        Vec.push_mut i (ref mut v1)
        Vec.push_mut i (ref mut v2)
        Vec.push_mut i (ref mut v3)
        Vec.push_mut i (ref mut v5)
    Test.is_true (Vec.cap (ref v1) == 8 && Vec.cap (ref v2) == 8 && Vec.cap (ref v3) == 12 && Vec.cap (ref v5) == 10 && v1[6] == 6 && v3[6] == 6 && v5[6] == 6)

test "Drop elements and zero-sized records push across growth boundaries" =
    let mut words: Vec<string> = Vec.empty()
    let mut units: Vec<EmptyRec> = Vec.empty()
    for i in 0 ..= 9 do
        Vec.push_mut (str i) (ref mut words)
        Vec.push_mut (EmptyRec {}) (ref mut units)
    Test.is_true (Vec.len (ref words) == 10 && Vec.cap (ref words) == 16 && deref (Vec.at 0 (ref words)) == "0" && deref (Vec.at 9 (ref words)) == "9" && Vec.len (ref units) == 10 && Vec.cap (ref units) == 16)

test "multiple push_mut calls in one loop allocate zero times inside capacity" =
    let mut a: Vec<i64> = Vec.with_cap 64
    let mut b: Vec<i64> = Vec.with_cap 64
    let mut c: Vec<i64> = Vec.with_cap 64
    let start = Alloc.snapshot ()
    for i in 0 ..= 63 do
        Vec.push_mut i (ref mut a)
        Vec.push_mut (i * 2) (ref mut b)
        Vec.push_mut (i * 3) (ref mut c)
    let used = Alloc.since start
    Test.is_true (used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && a[63] == 63 && b[63] == 126 && c[63] == 189)
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let configs = [
        (Target::Native, 0, Backend::Llvm),
        (Target::Native, 3, Backend::Llvm),
        #[cfg(all(
            feature = "fast-backend",
            not(all(target_os = "windows", target_arch = "aarch64"))
        ))]
        (Target::Native, 0, Backend::Fast),
        (Target::Wasm32, 0, Backend::Llvm),
        (Target::Wasm32, 3, Backend::Llvm),
    ];
    for (target, optimization, backend) in configs {
        let report = run_tests(
            &module,
            &TestOptions {
                target,
                optimization,
                backend,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(report.results.len(), 4);
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "{target:?} -O{optimization} {backend:?} {}: {:?}\n{}",
                result.case.name,
                result.failure,
                result.output
            );
        }
    }
}

/// PR23: drives `@tz.builtin.Vec.push_mut` and `@tz.builtin.Vec.push` with forged boundary
/// capacities (`i64::MAX / 2 + 1` doubling overflow and `i64::MAX / 8 + 1` byte-size overflow for
/// `i64` elements) without giant allocations, verifying that `@tz.vec.grow_one` traps with
/// `AllocationSize` BEFORE reaching `@tz.realloc` and attributes the trap to the exact `Vec.push*`
/// call line across native and WebAssembly at `-O0` and `-O3`.
#[test]
fn vec_push_grow_one_overflow_traps_at_call_site() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    let source = concat!(
        "export def push_mut_site :: i64 -> i64\n",
        "fn push_mut_site x =\n",
        "    let mut v: Vec<i64> = Vec.empty()\n",
        "    Vec.push_mut x (ref mut v)\n",
        "    Vec.len (ref v)\n",
        "\n",
        "export def push_site :: i64 -> i64\n",
        "fn push_site x =\n",
        "    let v: Vec<i64> = Vec.empty()\n",
        "    let v = Vec.push_owned x v\n",
        "    Vec.len (ref v)\n",
    );
    let module = analyze_modules(&[("Main.tz", source)])
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let sources = [TrapSource {
        path: "Main.tz",
        text: source,
    }];
    let extract_call = |ir: &str, caller: &str, prefix: &str| -> (String, i32) {
        let caller_body = function_body(ir, caller);
        let line = caller_body
            .lines()
            .find(|line| line.contains(prefix))
            .unwrap_or_else(|| panic!("missing {prefix} call in {caller}:\n{caller_body}"));
        let sym_start = line.find(prefix).unwrap();
        let after_sym = &line[sym_start..];
        let paren = after_sym.find('(').unwrap();
        let symbol = after_sym[..paren].to_owned();
        let args = &after_sym[paren + 1..after_sym.find(')').unwrap()];
        let ctx_arg = args
            .rsplit(',')
            .next()
            .unwrap()
            .trim()
            .strip_prefix("i32 ")
            .unwrap_or_else(|| panic!("expected i32 context arg in: {line}"));
        let ctx_id: i32 = ctx_arg
            .parse()
            .unwrap_or_else(|_| panic!("expected integer context id in: {line}"));
        (symbol, ctx_id)
    };
    let poison_realloc_and_append_probe = |ir: &str, wasm: bool| -> String {
        let (push_mut_sym, push_mut_ctx) = extract_call(
            ir,
            "@tz.fn.Main.push_mut_site(",
            "@tz.fn.$builtin.Vec.push_mut.",
        );
        let (push_sym, push_ctx) =
            extract_call(ir, "@tz.fn.Main.push_site(", "@tz.fn.$builtin.Vec.push.");
        let realloc_marker = "define internal ptr @tz.realloc(";
        let pos = ir
            .find(realloc_marker)
            .unwrap_or_else(|| panic!("missing @tz.realloc in IR"));
        let brace_rel = ir[pos..]
            .find("{\n")
            .unwrap_or_else(|| panic!("missing body open in @tz.realloc"));
        let body_start = pos + brace_rel + "{\n".len();
        let end_rel = ir[body_start..]
            .find("\n}\n")
            .unwrap_or_else(|| panic!("missing body close in @tz.realloc"));
        let body_end = body_start + end_rel;
        let mut modified = String::with_capacity(ir.len() + 1024);
        modified.push_str(&ir[..body_start]);
        if wasm {
            modified.push_str("entry:\n  store i32 1, ptr @tz_realloc_called\n  unreachable");
        } else {
            modified.push_str("entry:\n  call void @tz_realloc_forbidden()\n  unreachable");
        }
        modified.push_str(&ir[body_end..]);
        if wasm {
            modified.push_str("\n@tz_realloc_called = internal global i32 0\n");
            modified.push_str(
                "define i32 @tz_realloc_was_called() nounwind {\nentry:\n  %v = load i32, ptr @tz_realloc_called\n  ret i32 %v\n}\n",
            );
        } else {
            modified.push_str("\ndeclare void @tz_realloc_forbidden()\n");
        }
        // Modes:
        // 0: Vec.push_mut doubling overflow (cap = i64::MAX / 2 + 1 = 4611686018427387904)
        // 1: Vec.push_mut byte-size overflow (cap = i64::MAX / 8 + 1 = 1152921504606846976, elem = i64)
        // 2: Vec.push_owned doubling overflow (cap = 4611686018427387904)
        // 3: Vec.push_owned byte-size overflow (cap = 1152921504606846976, elem = i64)
        modified.push_str(&format!(
            "\ndefine void @tz_probe_overflow(i32 %mode) nounwind {{\n\
entry:\n\
  %slot = alloca %tz.vec, align 16\n\
  switch i32 %mode, label %m3 [ i32 0, label %m0 i32 1, label %m1 i32 2, label %m2 ]\n\
m0:\n\
  store %tz.vec {{ ptr null, i64 4611686018427387904, i64 4611686018427387904 }}, ptr %slot\n\
  %r0 = call fastcc i8 {push_mut_sym}(i64 1, ptr %slot, i32 {push_mut_ctx})\n\
  ret void\n\
m1:\n\
  store %tz.vec {{ ptr null, i64 1152921504606846976, i64 1152921504606846976 }}, ptr %slot\n\
  %r1 = call fastcc i8 {push_mut_sym}(i64 1, ptr %slot, i32 {push_mut_ctx})\n\
  ret void\n\
m2:\n\
  %r2 = call fastcc %tz.vec {push_sym}(i64 1, %tz.vec {{ ptr null, i64 4611686018427387904, i64 4611686018427387904 }}, i32 {push_ctx})\n\
  ret void\n\
m3:\n\
  %r3 = call fastcc %tz.vec {push_sym}(i64 1, %tz.vec {{ ptr null, i64 1152921504606846976, i64 1152921504606846976 }}, i32 {push_ctx})\n\
  ret void\n\
}}\n"
        ));
        modified
    };

    let root = std::env::temp_dir().join(format!(
        "tsuzuri-pr23-overflow-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    let linker = std::env::var_os("TSUZURI_WASM_LD").unwrap_or_else(|| "wasm-ld".into());
    let run = |command: &mut Command| {
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{command:?}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        output
    };

    let native_emitted = llvm::emit_with_trap_info(
        &module,
        llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        },
        &sources,
    )
    .unwrap();
    let native_ir_path = root.join("native.ll");
    fs::write(
        &native_ir_path,
        poison_realloc_and_append_probe(&native_emitted.ir, false),
    )
    .unwrap();
    let host_c = root.join("host.c");
    fs::write(
        &host_c,
        "#undef NDEBUG\n#include <stdio.h>\n#include <stdlib.h>\nextern void tz_probe_overflow(int);\nvoid tz_realloc_forbidden(void) { fputs(\"REALLOC_CALLED\\n\", stderr); exit(77); }\nint main(int argc, char **argv) { if (argc < 2) return 2; tz_probe_overflow(argv[1][0] - '0'); return 9; }\n",
    )
    .unwrap();

    let wasm_emitted = llvm::emit_with_trap_info(
        &module,
        llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm: true,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        },
        &sources,
    )
    .unwrap();
    let wasm_ir_path = root.join("wasm.ll");
    fs::write(
        &wasm_ir_path,
        poison_realloc_and_append_probe(&wasm_emitted.ir, true),
    )
    .unwrap();
    let sites_json = root.join("sites.json");
    fs::write(
        &sites_json,
        side_table(&wasm_emitted.trap_sites, &sources).unwrap(),
    )
    .unwrap();
    let check_mjs = root.join("check.mjs");
    fs::write(
        &check_mjs,
        "import assert from 'node:assert/strict';\nimport { readFileSync } from 'node:fs';\nconst mod = new WebAssembly.Module(readFileSync(process.argv[2]));\nconst sites = JSON.parse(readFileSync(process.argv[3], 'utf8')).sites;\nfor (const [mode, line] of [[0, 4], [1, 4], [2, 10], [3, 10]]) {\n  const api = new WebAssembly.Instance(mod).exports;\n  assert.throws(() => api.tz_probe_overflow(mode), WebAssembly.RuntimeError, `mode ${mode}`);\n  assert.equal(api.tz_realloc_was_called(), 0, `realloc must not run for mode ${mode}`);\n  const site = sites.find((s) => s.id === api.tsuzuri_trap_site());\n  assert.ok(site, `missing trap site for mode ${mode}`);\n  assert.equal(site.kind, 'allocation size overflow', `mode ${mode}`);\n  assert.equal(site.path, 'Main.tz', `mode ${mode}`);\n  assert.equal(site.span.line, line, `mode ${mode}`);\n}\n",
    )
    .unwrap();

    for optimization in ["-O0", "-O3"] {
        let native_bin = root.join(format!(
            "probe{optimization}{}",
            std::env::consts::EXE_SUFFIX
        ));
        run(Command::new(&clang)
            .args([optimization, "-Wno-override-module"])
            .arg(&native_ir_path)
            .arg(&host_c)
            .args(if cfg!(windows) {
                &["-o"][..]
            } else {
                &["-lm", "-o"][..]
            })
            .arg(&native_bin));
        for (mode, expected_line) in [(0, 4), (1, 4), (2, 10), (3, 10)] {
            let output = Command::new(&native_bin)
                .arg(mode.to_string())
                .output()
                .unwrap();
            assert!(!output.status.success(), "{optimization} mode {mode}");
            assert_ne!(
                output.status.code(),
                Some(77),
                "realloc was reached for {optimization} mode {mode}"
            );
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(
                !stderr.contains("REALLOC_CALLED"),
                "{optimization} mode {mode}: {stderr}"
            );
            assert!(
                stderr.contains(&format!(
                    "trap: {} at Main.tz:{expected_line}:",
                    TrapKind::AllocationSize.description()
                )),
                "{optimization} mode {mode}: {stderr}"
            );
        }

        let wasm_obj = root.join(format!("wasm{optimization}.o"));
        let wasm_mod = root.join(format!("module{optimization}.wasm"));
        run(Command::new(&clang)
            .args([
                "--target=wasm32-unknown-unknown",
                "-mbulk-memory",
                optimization,
                "-Wno-override-module",
                "-c",
            ])
            .arg(&wasm_ir_path)
            .arg("-o")
            .arg(&wasm_obj));
        run(Command::new(&linker)
            .args([
                "--no-entry",
                "--stack-first",
                "-z",
                "stack-size=1048576",
                "--max-memory=16777216",
                "--export=tz_probe_overflow",
                "--export=tz_realloc_was_called",
                "--export=tsuzuri_trap_site",
            ])
            .arg(&wasm_obj)
            .arg("-o")
            .arg(&wasm_mod));
        run(Command::new("node")
            .arg(&check_mjs)
            .arg(&wasm_mod)
            .arg(&sites_json));
    }
    fs::remove_dir_all(root).unwrap();
}

/// C23: flat-element `Vec.clear_mut` lowers to a single `store i64 0` on the length field with
/// zero branches/loops, and flat-element `Vec.truncate_mut` lowers without an element drop loop.
/// Private `__*_mut` primitives remain inaccessible outside `std/Vec.tz` (`E1022`).
#[test]
fn vec_mut_ops_lower_flat_clear_and_truncate_without_loops() {
    for bad in [
        "let mut v = Vec.of_array [1]\nVec.__pop_mut (ref mut v)",
        "let mut v = Vec.of_array [1]\nVec.__clear_mut (ref mut v)",
        "let mut v = Vec.of_array [1]\nVec.__truncate_mut 0 (ref mut v)",
        "let mut v = Vec.of_array [1]\nVec.__reserve_mut 4 (ref mut v)",
        "let mut v = Vec.of_array [1]\nVec.__set_capacity_mut 4 (ref mut v)",
        "let mut v = Vec.of_array [1]\nVec.__push_mut 2 (ref mut v)",
    ] {
        rejects(bad, "E1022");
    }

    let source = r#"export def flat_ops :: i64
fn flat_ops =
    let mut v: Vec<i64> = Vec.with_cap 8
    Vec.push_mut 1 (ref mut v)
    Vec.push_mut 2 (ref mut v)
    Vec.truncate_mut 1 (ref mut v)
    Vec.clear_mut (ref mut v)
    Vec.len (ref v)
"#;
    let module = analyze_modules(&[("Main.tz", source)])
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        let clear = function_body(&ir, "@tz.builtin.Vec.__clear_mut.");
        assert!(
            !clear.contains("br "),
            "flat clear_mut must not branch/loop:\n{clear}"
        );
        assert!(
            !clear.contains("phi "),
            "flat clear_mut must not loop:\n{clear}"
        );
        assert!(clear.contains("store i64 0, ptr "), "{clear}");

        let truncate = function_body(&ir, "@tz.builtin.Vec.__truncate_mut.");
        assert!(
            !truncate.contains("phi "),
            "flat truncate_mut must not emit an element drop loop:\n{truncate}"
        );
        assert!(truncate.contains("select i1 "), "{truncate}");
    }
}

/// C23: `Vec.pop_mut` moves out an owned element whose loans are only the contents of the Vec
/// (protecting the referent from mutation/escape while releasing the exclusive borrow on the Vec).
#[test]
fn vec_pop_mut_preserves_content_loans_and_releases_vec_borrow() {
    // Popping a `ref i64` allows subsequent mutation of the Vec while the popped item is live.
    accepts(
        r#"def ok :: unit -> i64
fn ok _u =
    let x = 10
    let y = 20
    let mut v: Vec<ref i64> = Vec.empty()
    Vec.push_mut (ref x) (ref mut v)
    let popped = Vec.pop_mut (ref mut v)
    Vec.push_mut (ref y) (ref mut v)
    match popped with
    | Maybe.Some r -> deref r + deref (Vec.at 0 (ref v))
    | Maybe.None -> 0
ok ()"#,
    );
    // The popped item still borrows `x`, so `x` cannot be mutated or die while `popped` is live.
    rejects(
        r#"def bad :: unit -> i64
fn bad _u =
    let mut x = 10
    let mut v: Vec<ref i64> = Vec.empty()
    Vec.push_mut (ref x) (ref mut v)
    let popped = Vec.pop_mut (ref mut v)
    x = 99
    match popped with
    | Maybe.Some r -> deref r
    | Maybe.None -> 0
bad ()"#,
        "E1014",
    );
    rejects(
        r#"def bad :: unit -> Maybe<ref i64>
fn bad _u =
    let x = 10
    let mut v: Vec<ref i64> = Vec.empty()
    Vec.push_mut (ref x) (ref mut v)
    Vec.pop_mut (ref mut v)
0"#,
        "E1013",
    );
    // Soundness: a helper that pushes a local borrow via A31 `extend_slice` and immediately pops
    // it must not allow the popped borrow to escape the local's block.
    rejects(
        r#"def push_and_pop :: ref i64 -> ref mut Vec<ref i64> -> Maybe<ref i64>
fn push_and_pop item v =
    let one = [item]
    Vec.extend_slice (ref one) v
    Vec.pop_mut v
def bad :: unit -> i64
fn bad _u =
    let escaped = { let local = 42; let mut v: Vec<ref i64> = Vec.empty(); push_and_pop (ref local) (ref mut v) }
    match escaped with
    | Maybe.Some r -> deref r
    | Maybe.None -> 0
bad ()"#,
        "E1013",
    );
    // Piped parity: `(ref mut v) |> Vec.pop_mut` and `(ref mut m) |> HashMap.insert_mut k val`
    // release the container borrow while preserving content loans, matching direct calls.
    let piped_ok = r#"let x = 10
let y = 20
let mut v: Vec<ref i64> = Vec.empty()
Vec.push_mut (ref x) (ref mut v)
let popped = (ref mut v) |> Vec.pop_mut
Vec.push_mut (ref y) (ref mut v)
let mut m: HashMap<i64, ref i64> = HashMap.empty()
let _ = (ref mut m) |> HashMap.insert_mut 1 (ref x)
let prev = (ref mut m) |> HashMap.insert_mut 1 (ref y)
let _ = HashMap.insert_mut 2 (ref y) (ref mut m)
(match popped with | Maybe.Some r -> deref r | Maybe.None -> 0) + (match prev with | Maybe.Some r -> deref r | Maybe.None -> 0)"#;
    analyze(piped_ok).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    rejects(
        r#"def bad_pipe :: unit -> i64
fn bad_pipe _u =
    let escaped = { let local = 42; let mut v: Vec<ref i64> = Vec.empty(); Vec.push_mut (ref local) (ref mut v); (ref mut v) |> Vec.pop_mut }
    match escaped with
    | Maybe.Some r -> deref r
    | Maybe.None -> 0
bad_pipe ()"#,
        "E1013",
    );
}

/// C23: `pop_mut`, `clear_mut`, `truncate_mut`, `reserve_mut`, `ensure_capacity_mut` work through
/// `ref mut State` fields with exact `Drop` invocation counts and zero reallocations on reuse.
#[test]
fn vec_mut_ops_preserve_capacity_and_drop_counts() {
    let source = r#"record Tracked { id: i64, drops: Arc<Atomic<i64>> }
instance Drop<Tracked> {
    fn drop item =
        let _ = Atomic.fetch_add (Arc.get (ref item.drops)) 1
}

record State {
    nums: Vec<i64>,
    words: Vec<string>,
    tracked: Vec<Tracked>,
}

def reuse_state :: ref mut State -> Arc<Atomic<i64>> -> bool
fn reuse_state s counter =
    Vec.reserve_mut 16 (ref mut s.nums)
    Vec.grow_mut 8 (ref mut s.words)
    let cap_nums = Vec.cap (ref s.nums)
    let cap_words = Vec.cap (ref s.words)
    let start = Alloc.snapshot ()
    for i in 0 ..= 7 do
        Vec.push_mut (i * 10) (ref mut s.nums)
    Vec.truncate_mut 100 (ref mut s.nums)
    let len_after_noop_trunc = Vec.len (ref s.nums)
    Vec.truncate_mut 5 (ref mut s.nums)
    let p1 = Vec.pop_mut (ref mut s.nums) |> Maybe.or (-1)
    Vec.clear_mut (ref mut s.nums)
    let empty_pop = Maybe.is_none (ref (Vec.pop_mut (ref mut s.nums)))
    let used = Alloc.since start

    for i in 0 ..= 4 do
        Vec.push_mut (Tracked { id: i, drops: Arc.share (ref counter) }) (ref mut s.tracked)
    let d0 = Atomic.load (Arc.get (ref counter))
    // pop_mut moves element 4 out without dropping it until `popped` goes out of scope.
    let mut popped_id = -1
    let mut d_while_live = -1
    let _ = { let popped = Vec.pop_mut (ref mut s.tracked); d_while_live = Atomic.load (Arc.get (ref counter)); match popped with | Maybe.Some t -> popped_id = t.id | Maybe.None -> (); 0 }
    let d_after_pop = Atomic.load (Arc.get (ref counter))
    // truncate_mut 2 drops elements 2 and 3 (2 drops).
    Vec.truncate_mut 2 (ref mut s.tracked)
    let d_after_trunc = Atomic.load (Arc.get (ref counter))
    // clear_mut drops remaining elements 0 and 1 (2 drops).
    Vec.clear_mut (ref mut s.tracked)
    let d_after_clear = Atomic.load (Arc.get (ref counter))
    // Second clear_mut drops nothing.
    Vec.clear_mut (ref mut s.tracked)
    let d_after_clear2 = Atomic.load (Arc.get (ref counter))

    cap_nums >= 16
        && cap_words >= 8
        && Vec.cap (ref s.nums) == cap_nums
        && len_after_noop_trunc == 8
        && p1 == 40
        && empty_pop
        && Vec.is_empty (ref s.nums)
        && used.allocs == 0 && used.reallocs == 0 && used.frees == 0
        && d0 == 0 && d_while_live == 0 && popped_id == 4 && d_after_pop == 1
        && d_after_trunc == 3 && d_after_clear == 5 && d_after_clear2 == 5

test "ref mut State Vec ops keep capacity and exact Drop counts" =
    let counter = Arc.new (Atomic.create 0)
    let mut state = State { nums: Vec.empty(), words: Vec.empty(), tracked: Vec.empty() }
    let ok = reuse_state (ref mut state) (Arc.share (ref counter))
    Test.is_true ok

test "string Vec pop_mut truncate_mut clear_mut drop cleanly" =
    let mut words: Vec<string> = Vec.with_cap 8
    Vec.push_mut ("a" + "1") (ref mut words)
    Vec.push_mut ("b" + "2") (ref mut words)
    Vec.push_mut ("c" + "3") (ref mut words)
    Vec.push_mut ("d" + "4") (ref mut words)
    let last = Vec.pop_mut (ref mut words) |> Maybe.or ""
    Vec.truncate_mut 2 (ref mut words)
    let mid = deref (Vec.at 1 (ref words)) == "b2"
    Vec.clear_mut (ref mut words)
    Test.is_true (last == "d4" && mid && Vec.is_empty (ref words) && Vec.cap (ref words) == 8)
"#;
    let module = analyze_with_edition(source, Edition::LATEST)
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), 2);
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

    // Trap contract tests: negative truncate_mut / reserve_mut / ensure_capacity_mut and
    // overflowing reserve_mut (`AllocationSize`).
    let traps = r#"test "negative truncate_mut traps" =
    let mut v = Vec.of_array [1, 2]
    Vec.truncate_mut (-1) (ref mut v)

test "negative reserve_mut traps" =
    let mut v = Vec.of_array [1, 2]
    Vec.reserve_mut (-1) (ref mut v)

test "overflowing reserve_mut traps" =
    let mut v = Vec.of_array [1, 2]
    Vec.reserve_mut 9223372036854775807 (ref mut v)

test "negative ensure_capacity_mut traps" =
    let mut v = Vec.of_array [1, 2]
    Vec.grow_mut (-1) (ref mut v)
"#;
    let trap_module =
        analyze(traps).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for (target, optimization) in [(Target::Native, 0), (Target::Wasm32, 3)] {
        let report = run_tests(
            &trap_module,
            &TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(report.results.len(), 4);
        for result in &report.results {
            assert!(
                result.failure.is_some(),
                "{target:?} -O{optimization} {} did not trap",
                result.case.name
            );
        }
    }
}

/// C23: `Vec.clear_mut` and `Vec.truncate_mut` (and `HashMap.clear_mut` through them) run element
/// destructors through `ref mut`, so `@no_trap`, `@no_alloc`, and `@terminates` must see element
/// `Drop.drop` effects while still accepting flat elements like `i64`.
#[test]
fn vec_clear_and_truncate_mut_propagate_element_drop_effects() {
    let ok = r#"@no_trap
@no_alloc
@terminates
def clear_ints :: ref mut Vec<i64> -> unit = \v -> Vec.clear_mut v

let mut v: Vec<i64> = Vec.empty()
clear_ints (ref mut v)
0"#;
    analyze(ok).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));

    for (label, source, expected_effect) in [
        (
            "Vec.clear_mut trapping drop",
            r#"record Bomb { id: i64 }
instance Drop<Bomb> {
    fn drop _b = assert false
}
@no_trap
def clear_bombs :: ref mut Vec<Bomb> -> unit = \v -> Vec.clear_mut v
let mut v: Vec<Bomb> = Vec.empty()
clear_bombs (ref mut v)
0"#,
            "trap",
        ),
        (
            "Vec.truncate_mut trapping drop",
            r#"record Bomb { id: i64 }
instance Drop<Bomb> {
    fn drop _b = assert false
}
@no_trap
def trunc_bombs :: ref mut Vec<Bomb> -> unit = \v -> Vec.truncate_mut 0 v
let mut v: Vec<Bomb> = Vec.empty()
trunc_bombs (ref mut v)
0"#,
            "trap",
        ),
        (
            "Vec.clear_mut allocating drop",
            r#"record AllocDrop { id: i64 }
instance Drop<AllocDrop> {
    fn drop item = ignore (str item.id)
}
@no_alloc
def clear_alloc :: ref mut Vec<AllocDrop> -> unit = \v -> Vec.clear_mut v
let mut v: Vec<AllocDrop> = Vec.empty()
clear_alloc (ref mut v)
0"#,
            "alloc",
        ),
        (
            "Vec.clear_mut diverging drop",
            r#"record SpinDrop { id: i64 }
instance Drop<SpinDrop> {
    fn drop _item =
        let mut x = 1
        while x > 0 do x = x + 1
}
@terminates
def clear_spin :: ref mut Vec<SpinDrop> -> unit = \v -> Vec.clear_mut v
let mut v: Vec<SpinDrop> = Vec.empty()
clear_spin (ref mut v)
0"#,
            "may not terminate",
        ),
        (
            "HashMap.clear_mut trapping drop",
            r#"record Bomb { id: i64 }
instance Drop<Bomb> {
    fn drop _b = assert false
}
@no_trap
def clear_map_bombs :: ref mut HashMap<i64, Bomb> -> unit = \m -> HashMap.clear_mut m
let mut m: HashMap<i64, Bomb> = HashMap.empty()
clear_map_bombs (ref mut m)
0"#,
            "trap",
        ),
    ] {
        let error = analyze(source).expect_err(label);
        assert_eq!(error.code, "E1031", "{label}: {}", error.message);
        assert!(
            error.message.contains(expected_effect),
            "{label}: expected '{expected_effect}' in '{}'",
            error.message
        );
    }
}

/// PR34: `Vec.sort_with` allocates only the temporary sorted array and scratch (2 allocations,
/// independent of comparison count) and `Vec.sort_withr` allocates 0 times in place — including
/// with capturing `ref Vec<(string * i64)>` comparators and non-`Copy` `Vec<string>` — while
/// preserving stability and comparator traps across native and WebAssembly at `-O0` and `-O3`.
#[test]
fn vec_sort_with_and_sort_withr_do_not_allocate_per_comparison() {
    let source = r#"def make_i64_input :: own i64 -> [i64]
fn make_i64_input n =
    new [i64](n, \i -> ((i * 2654435761i64) ^ (i * 40503i64)) % 100000i64)

def make_table :: own i64 -> Vec<(string * i64)>
fn make_table n =
    let mut tbl: Vec<(string * i64)> = Vec.with_cap n
    for i in 0i64 ..< n do
        let k = ((i * 2654435761i64) ^ (i * 40503i64)) % 100000i64
        tbl = Vec.push_owned ($"key_{k}_{i}", i) tbl
    tbl

def cmp_tbl_val :: ref Vec<(string * i64)> -> own i64 -> own i64 -> i64
fn cmp_tbl_val tbl a b =
    match Vec.at a tbl with
    | (x, _) ->
        match Vec.at b tbl with
        | (y, _) -> String.compare x y

def cmp_tbl_ref :: ref Vec<(string * i64)> -> ref i64 -> ref i64 -> i64
fn cmp_tbl_ref tbl l r =
    cmp_tbl_val tbl (deref l) (deref r)

test "Vec.sort_with on 1000 i64 allocates only 2 blocks" =
    let v = Vec.of_array (make_i64_input 1000)
    let start = Alloc.snapshot ()
    let v = Vec.sort_with (\a b -> a - b) v
    let used = Alloc.since start
    let mut ok = Vec.len (ref v) == 1000
    for i in 1i64 ..< 1000 do
        if v[i - 1] > v[i] then ok = false
    Test.is_true (used.allocs == 2 && used.reallocs == 0 && ok)

test "Vec.sort_with capturing ref Vec<(string * i64)> allocates only 2 blocks" =
    let tbl = make_table 1000
    let tbl_ref = ref tbl
    let v = Vec.of_array (new [i64](1000, \i -> i))
    let start = Alloc.snapshot ()
    let v = Vec.sort_with (\a b -> cmp_tbl_val tbl_ref a b) v
    let used = Alloc.since start
    let mut ok = Vec.len (ref v) == 1000
    for i in 1i64 ..< 1000 do
        if cmp_tbl_val tbl_ref v[i - 1] v[i] > 0 then ok = false
    Test.is_true (used.allocs == 2 && used.reallocs == 0 && ok)

test "Vec.sort_withr on 1000 non-Copy strings and capturing comparator allocates nothing" =
    let mut words: Vec<string> = Vec.with_cap 1000
    for i in 0i64 ..< 1000 do
        let k = ((i * 2654435761i64) ^ (i * 40503i64)) % 100000i64
        words = Vec.push_owned $"key_{k}_{i}" words
    let s1 = Alloc.snapshot ()
    let words = Vec.sort_withr (\a b -> String.compare a b) words
    let u1 = Alloc.since s1
    let mut ok1 = Vec.len (ref words) == 1000
    for i in 1i64 ..< 1000 do
        if String.compare (Vec.at (i - 1) (ref words)) (Vec.at i (ref words)) > 0 then ok1 = false

    let tbl = make_table 200
    let tbl_ref = ref tbl
    let idx = Vec.of_array (new [i64](200, \i -> i))
    let s2 = Alloc.snapshot ()
    let idx = Vec.sort_withr (\l r -> cmp_tbl_ref tbl_ref l r) idx
    let u2 = Alloc.since s2
    let mut ok2 = Vec.len (ref idx) == 200
    for i in 1i64 ..< 200 do
        if cmp_tbl_val tbl_ref idx[i - 1] idx[i] > 0 then ok2 = false
    Test.is_true (u1.allocs == 0 && u1.reallocs == 0 && u1.frees == 0 && ok1 && u2.allocs == 0 && u2.reallocs == 0 && u2.frees == 0 && ok2)

test "Vec.sort_with and Vec.sort_withr preserve stability on equal keys" =
    let v1 = Vec.of_array (new [(i64 * i64)](200, \i -> ((i * 37) % 11, i)))
    let v1 = Vec.sort_with (\a b -> match (a, b) with | ((ka, _), (kb, _)) -> ka - kb) v1
    let mut ok1 = Vec.len (ref v1) == 200
    for i in 1i64 ..< 200 do
        match (v1[i - 1], v1[i]) with
        | ((k0, o0), (k1, o1)) -> if !(k0 < k1 || (k0 == k1 && o0 < o1)) then ok1 = false

    let mut v2: Vec<(i64 * string)> = Vec.with_cap 64
    for i in 0i64 ..< 64 do
        v2 = Vec.push_owned ((i * 19) % 7, $"v{i}") v2
    let s = Alloc.snapshot ()
    let v2 = Vec.sort_withr (\a b -> match (a, b) with | ((ka, _), (kb, _)) -> ka - kb) v2
    let u = Alloc.since s
    let mut ok2 = Vec.len (ref v2) == 64 && u.allocs == 0
    for i in 1i64 ..< 64 do
        match (Vec.at (i - 1) (ref v2), Vec.at i (ref v2)) with
        | ((k0, s0), (k1, s1)) ->
            if k0 > k1 then ok2 = false
            elif k0 == k1 && s0.length > s1.length then ok2 = false
    Test.is_true (ok1 && ok2)
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
}

/// PR34: comparator traps in `Vec.sort_with` and `Vec.sort_withr` propagate on native and WASM at
/// `-O0` and `-O3`.
#[test]
fn vec_sort_with_comparator_traps_propagate() {
    let source = r#"test "Vec.sort_with comparator trap propagates" =
    let v = Vec.of_array [3, 1, 42, 2]
    let v = Vec.sort_with (\a b -> { assert (a != 42 && b != 42); a - b }) v
    Test.is_true (Vec.len (ref v) == 4)

test "Vec.sort_withr comparator trap propagates on Vec<string>" =
    let mut v: Vec<string> = Vec.empty()
    v = Vec.push_owned "c" v
    v = Vec.push_owned "boom" v
    v = Vec.push_owned "a" v
    let boom = "boom"
    let boom_ref = ref boom
    let v = Vec.sort_withr (\a b -> { assert (String.compare a boom_ref != 0 && String.compare b boom_ref != 0); String.compare a b }) v
    Test.is_true (Vec.len (ref v) == 3)
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), 2);
            for result in &report.results {
                assert!(
                    result.failure.is_some(),
                    "{target:?} -O{optimization} {} should have trapped",
                    result.case.name
                );
            }
        }
    }
}

/// PR59: `Vec.fill`, `Vec.resize`, and owned `Vec.clear` / `PriorityQueue.clear` preserve capacity
/// with zero reallocations on reuse; `Vec.resize` traps on negative length across native and WASM.
#[test]
fn vec_fill_resize_and_clear_reuse_preserve_capacity() {
    let source = r#"test "Vec.fill handles empty and non-empty while keeping capacity and 0 allocs" =
    let empty0: Vec<i64> = Vec.with_cap 16
    let start0 = Alloc.snapshot ()
    let empty1 = Vec.fill 42 empty0
    let used0 = Alloc.since start0
    let filled0 = Vec.with_cap 16 |> Vec.add 1 |> Vec.add 2 |> Vec.add 3 |> Vec.add 4
    let cap_before = Vec.cap (ref filled0)
    let start1 = Alloc.snapshot ()
    let filled1 = Vec.fill 99 filled0
    let used1 = Alloc.since start1
    Test.is_true (
        Vec.len (ref empty1) == 0 && Vec.cap (ref empty1) == 16 && used0.allocs == 0 && used0.reallocs == 0
        && Vec.cap (ref filled1) == cap_before && used1.allocs == 0 && used1.reallocs == 0
        && Vec.to_array filled1 == [99, 99, 99, 99]
    )

test "Vec.resize handles empty shrink same grow and zero-alloc reuse within capacity" =
    let v0: Vec<i64> = Vec.with_cap 16
    let start = Alloc.snapshot ()
    let v1 = Vec.resize 0 7 v0
    let v2 = Vec.resize 6 5 v1
    let v3 = Vec.resize 6 9 v2
    let v4 = Vec.resize 3 0 v3
    let v5 = Vec.resize 8 11 v4
    let used = Alloc.since start
    let cap_mid = Vec.cap (ref v5)
    let arr_mid = Vec.to_array v5
    // Grow beyond existing capacity.
    let v6 = Vec.of_array [1, 2] |> Vec.resize 10 3
    Test.is_true (
        cap_mid == 16 && used.allocs == 0 && used.reallocs == 0 && used.frees == 0
        && arr_mid == [5, 5, 5, 11, 11, 11, 11, 11]
        && Vec.len (ref v6) == 10 && v6[0] == 1 && v6[1] == 2 && v6[2] == 3 && v6[9] == 3
    )

test "owned Vec.clear and PriorityQueue.clear reuse capacity with zero allocations" =
    let v0: Vec<i64> = Vec.with_cap 32
    let pq0: PriorityQueue<i64, i64> = PriorityQueue.with_cap 32
    let start = Alloc.snapshot ()
    let mut v = v0
    let mut pq = pq0
    for round in 0 ..< 4 do
        v = Vec.clear v
        pq = PriorityQueue.clear pq
        for i in 0 ..< 16 do
            v = Vec.push_owned (i + round) v
            pq = PriorityQueue.push i (16 - i + round) pq
    let used = Alloc.since start
    Test.is_true (
        used.allocs == 0 && used.reallocs == 0 && used.frees == 0
        && Vec.cap (ref v) == 32 && Vec.len (ref v) == 16
        && PriorityQueue.cap (ref pq) == 32 && PriorityQueue.len (ref pq) == 16
    )

test "linear epoch scratch wrap-around resets stamp buffer via Vec.fill with zero allocations" =
    let stamp0 = Vec.of_array (Array.create 8 0x7fffffffi)
    let start = Alloc.snapshot ()
    let epoch0 = 0x7fffffffi
    let (epoch1, stamp1) =
        if epoch0 == 0x7fffffffi then (1i, Vec.fill 0i stamp0)
        else (epoch0 + 1i, stamp0)
    let stamp2 = Vec.set 3 epoch1 stamp1
    let used = Alloc.since start
    Test.is_true (
        epoch1 == 1i && stamp2[0] == 0i && stamp2[3] == 1i && stamp2[7] == 0i
        && Vec.cap (ref stamp2) == 8 && used.allocs == 0 && used.reallocs == 0 && used.frees == 0
    )
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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

    let trap_source = r#"test "Vec.resize rejects negative length" =
    let v = Vec.of_array [1, 2, 3]
    let _v2 = Vec.resize (-1) 0 v
    ()
"#;
    let trap_module =
        analyze(trap_source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for (target, optimization) in [(Target::Native, 0), (Target::Wasm32, 3)] {
        let report = run_tests(
            &trap_module,
            &TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_some(),
            "{target:?} -O{optimization}: negative Vec.resize did not trap"
        );
    }
}

/// PR60: `Vec.extend_within` lowers through `Vec.__extend_from_within` (`memcpy`) for non-overlapping
/// ranges and exponential-doubling `Vec.__extend_from_within` for periodic overlapping ranges
/// (`dist = 1, 2, 3, 4, 7, 8, 15, 16`), matching sequential 1-element copy, with identical traps;
/// `Vec.push_n` reserves once and traps on negative count.
#[test]
fn vec_extend_within_and_push_n_boundaries_ir_and_traps() {
    let ir_source = r#"export def copy_within :: i64 -> i64 -> i64
fn copy_within start count =
    let v = Vec.of_array [1uy, 2uy, 3uy, 4uy, 5uy, 6uy, 7uy, 8uy]
    let out = Vec.extend_within start count v
    Vec.len (ref out)
"#;
    let ir_module = analyze_modules(&[("Main.tz", ir_source)])
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&ir_module, llvm::Entry::Library, wasm).unwrap();
        assert!(
            ir.contains("@tz.builtin.Vec.__extend_from_within."),
            "Vec.extend_within must lower via Vec.__extend_from_within:\n{ir}"
        );
    }

    let source = r#"private def check_repeat :: own i64 -> own i64 -> bool
fn check_repeat dist count =
    let seed = new [ubyte](dist + 4, \i -> ((i * 37 + 11) & 255) as ubyte)
    let start = seed.length - dist
    let mut ref_out = Vec.of_array (Array.copy (ref seed))
    for _ in 0 ..< count do
        let b = ref_out[Vec.len (ref ref_out) - dist]
        ref_out = Vec.push_owned b ref_out
    let actual = Vec.of_array seed |> Vec.extend_within start count
    Vec.to_array actual == Vec.to_array ref_out

test "Vec.extend_within covers non-overlapping and periodic overlap distances 1..16" =
    let dists = [1, 2, 3, 4, 7, 8, 15, 16]
    let counts = [0, 1, 2, 3, 7, 8, 15, 16, 33, 64, 130]
    let mut ok = true
    for d in dists do
        for c in counts do
            ok = ok && check_repeat d c
    // Non-overlapping middle slice copy and count == 0 at start == len.
    let mid = Vec.of_array [10, 20, 30, 40, 50] |> Vec.extend_within 1 3 |> Vec.to_array
    let noop = Vec.of_array [1, 2, 3] |> Vec.extend_within 3 0 |> Vec.to_array
    // Pre-reserved overlap copy allocates zero times.
    let mut pre: Vec<ubyte> = Vec.with_cap 128
    pre = Vec.add_range [9uy, 8uy, 7uy] pre
    let snap = Alloc.snapshot ()
    pre = Vec.extend_within 0 64 pre
    let used = Alloc.since snap
    Test.is_true (
        ok && mid == [10, 20, 30, 40, 50, 20, 30, 40] && noop == [1, 2, 3]
        && Vec.len (ref pre) == 67 && used.allocs == 0 && used.reallocs == 0
    )

test "Vec.push_n appends repeated values with single reservation" =
    let v0: Vec<i64> = Vec.with_cap 16
    let snap = Alloc.snapshot ()
    let v1 = v0 |> Vec.push_n 0 9 |> Vec.push_n 5 7 |> Vec.push_n 3 2
    let used = Alloc.since snap
    let grown = Vec.of_array [1] |> Vec.push_n 10 4
    Test.is_true (
        used.allocs == 0 && used.reallocs == 0 && Vec.cap (ref v1) == 16
        && Vec.to_array v1 == [7, 7, 7, 7, 7, 2, 2, 2]
        && Vec.len (ref grown) == 11 && grown[0] == 1 && grown[10] == 4
    )
"#;
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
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
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(report.results.len(), 2);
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

    let traps = r#"test "extend_within negative start traps" =
    let _ = Vec.of_array [1, 2] |> Vec.extend_within (-1) 1
    ()

test "extend_within negative count traps" =
    let _ = Vec.of_array [1, 2] |> Vec.extend_within 0 (-1)
    ()

test "extend_within start past len traps" =
    let _ = Vec.of_array [1, 2] |> Vec.extend_within 3 0
    ()

test "extend_within start == len with count > 0 traps" =
    let _ = Vec.of_array [1, 2] |> Vec.extend_within 2 1
    ()

test "push_n negative count traps" =
    let _ = Vec.of_array [1] |> Vec.push_n (-1) 0
    ()
"#;
    let trap_module =
        analyze(traps).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for (target, optimization) in [(Target::Native, 0), (Target::Wasm32, 3)] {
        let report = run_tests(
            &trap_module,
            &TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        assert_eq!(report.results.len(), 5);
        for result in &report.results {
            assert!(
                result.failure.is_some(),
                "{target:?} -O{optimization} {} did not trap",
                result.case.name
            );
        }
    }
}
