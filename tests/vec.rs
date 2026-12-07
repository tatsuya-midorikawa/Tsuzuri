use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::{analyze, analyze_modules, check::Type, llvm};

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
        "let values = Vec.push 42 (Vec.empty())\nmatch Vec.pop values with | (remaining, item) -> Vec.length (ref remaining) + Maybe.get item",
        "let values = Vec.push \"owned\" (Vec.empty())\nlet values = Vec.truncate 0 values\nlet values = Vec.clear values\nVec.length (ref values)",
        "let values: Vec<i64> = Vec.empty()\nVec.length (ref values)",
        "let values: Vec<string> = Vec.with_capacity 4\nVec.capacity (ref values)",
        "let values: Vec<i64> = Vec.with_capacity 4\nlet copy = Vec.clone (ref values)\nVec.is_empty (ref copy)",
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
            "Vec.extend_slice (Vec.as_slice (ref v)) (ref mut v)\nVec.length (ref v)",
            "E1014",
        ),
        (
            "v = Vec.add_range (Vec.as_slice (ref v)) v\nVec.length (ref v)",
            "E1014",
        ),
        (
            "v = Vec.insert_range 0 (Vec.as_slice (ref v)) v\nVec.length (ref v)",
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
            "let s = Vec.as_slice (ref v)\nlet moved = v\ns.length + Vec.length (ref moved)",
            "E1014",
        ),
        (
            "let s = Vec.as_slice (ref v)\nlet m = Vec.as_mut_slice (ref mut v)\ns.length + m.length",
            "E1014",
        ),
        // A live exclusive view keeps every other use out, reads too.
        (
            "let m = Vec.as_mut_slice (ref mut v)\nVec.length (ref v) + m.length",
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
        "let s = Vec.as_slice (ref v)\nlet t = Vec.as_slice (ref v)\ns.length + t.length + Vec.length (ref v)",
        "let s = Vec.as_slice (ref v)\nlet n = Array.sum s\nVec.push_mut n (ref mut v)\nVec.length (ref v)",
        "let m = Vec.as_mut_slice (ref mut v)\nArray.sort_in_place m\nVec.push_mut 3 (ref mut v)\nv[0]",
        "let e = Vec.at_mut 1 (ref mut v)\nderef e = 7\nVec.extend_slice (ref more) (ref mut v)\nv[1] + Vec.length (ref v)",
        "Vec.extend_slice (ref more) (ref mut v)\nlet moved = more\nVec.length (ref v) + moved.length",
        "let copy = Vec.clone (ref v)\nVec.extend_slice (Vec.as_slice (ref copy)) (ref mut v)\nVec.length (ref v)",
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
    let source = "export def copied :: i64\nfn copied =\n    let more: [ubyte] = [1, 2, 3]\n    let mut values: Vec<ubyte> = Vec.with_capacity 8\n    Vec.extend_slice (ref more) (ref mut values)\n    let values = Vec.add_range (ref more) values\n    let values = Vec.insert_range 1 (ref more) values\n    Vec.length (ref values)\n";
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
    let source = "test \"flat copies allocate nothing\" =\n    let more: [ubyte] = [1, 2, 3, 4, 5]\n    let mut values: Vec<ubyte> = Vec.with_capacity 32\n    let start = Alloc.snapshot ()\n    Vec.extend_slice (ref more) (ref mut values)\n    let values = Vec.add_range (ref more) values\n    let values = Vec.insert_range 2 (ref more) values\n    let used = Alloc.since start\n    Test.is_true (used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && Vec.length (ref values) == 15 && values[2] == 1 && values[7] == 3)\n\ntest \"nested copies allocate one block per element\" =\n    let more = [[1, 2], [3]]\n    let mut values: Vec<[i64]> = Vec.with_capacity 8\n    let start = Alloc.snapshot ()\n    Vec.extend_slice (ref more) (ref mut values)\n    let values = Vec.add_range (ref more) values\n    let values = Vec.insert_range 0 (ref more) values\n    let used = Alloc.since start\n    Test.is_true (used.allocs == 6 && used.reallocs == 0 && used.frees == 0 && Vec.length (ref values) == 6)\n\ntest \"views allocate nothing\" =\n    let mut values = Vec.of_array [3, 1, 2]\n    let start = Alloc.snapshot ()\n    let total = Array.sum (Vec.as_slice (ref values))\n    Array.sort_in_place (Vec.as_mut_slice (ref mut values))\n    let slot = Vec.at_mut 2 (ref mut values)\n    deref slot = deref slot + total\n    let used = Alloc.since start\n    Test.is_true (used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && values[0] == 1 && values[2] == 9)\n";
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
        "@no_alloc\n@no_trap\n@no_copy\ndef total :: ref Vec<i64> -> i64\nfn total values = Array.sum (Vec.as_slice values)\n@no_alloc\n@no_copy\ndef sort_all :: ref mut Vec<i64> -> unit\nfn sort_all values = Array.sort_in_place (Vec.as_mut_slice values)\n@no_alloc\n@no_copy\ndef bump :: ref mut Vec<i64> -> unit\nfn bump values =\n    let slot = Vec.at_mut 0 values\n    deref slot = deref slot + 1\n0",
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
