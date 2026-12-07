use tsuzuri::{analyze, llvm};

#[test]
fn slice_types_and_borrowed_boundaries() {
    for source in [
        "let values = [10, 20, 30]\nlet slice = &values[1..3]\nslice[0] + slice.length",
        "let values = [10, 20, 30]\nlet slice = ref values[1..]\nlet nested = ref slice[..1]\nnested[0]",
        "def first :: ref [string] -> ref string\nfn first values = ref values[0]\nlet values = [\"hello\", \"there\"]\n(first (ref values[1..])).length",
        "def middle :: ref [i64] -> ref [i64]\nfn middle values = ref values[1..]\nlet values = [1, 2]\n(middle (ref values)).length",
        "let values = [1, 2, 3]\nlet slice = ref values[..2]\nlet read = ignored -> slice.length\nread ()",
        "let values = [1, 2, 3]\nlet slices = [ref values[..1], ref values[1..]]\nslices[0].length + slices[1].length",
        "def copy :: ref [i64] -> [i64]\nfn copy values = deref values",
        "let values = [1, 2, 3]\nlet mut total = 0\nfor value in ref values[1..] do total = total + value\ntotal",
        "let values = [1, 2, 3]\nMaybe.get (Maybe { let slice = ref values[1..]; return slice.length })",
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
}

#[test]
fn shared_views_use_descriptors_and_copy_only_on_value_dereference() {
    let module =
        analyze("def length :: ref [i64] -> i64\nfn length values = values.length").unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(ir.contains("@tz.fn.Main.length(%tz.array"));
    assert!(
        !ir.lines()
            .any(|line| line.contains("call ") && line.contains("ptr @tz.alloc("))
    );
    let module = analyze("def copy :: ref [i64] -> [i64]\nfn copy values = deref values").unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(
        ir.lines()
            .any(|line| line.contains("call ") && line.contains("ptr @tz.alloc("))
    );
    let module =
        analyze("def replace :: ref mut [i64] -> unit\nfn replace values = deref values = [42]")
            .unwrap();
    assert!(
        llvm::emit(&module, llvm::Entry::Library)
            .unwrap()
            .contains("@tz.fn.Main.replace(ptr")
    );
}

#[test]
fn slices_reject_escaping_loans_and_source_mutations() {
    for (source, code) in [
        ("let values = [1, 2]\nvalues[0..1]", "E0002"),
        ("let values = [|1, 2|]\nref values[..1]", "E1005"),
        ("let text = \"text\"\nref text[1..]", "E1005"),
        ("let values = [1, 2]\nref values[true..]", "E1003"),
        ("record Stored { values: ref mut [i64] }", "E1013"),
        (
            "let slice = { let values = [1, 2]; ref values[..1] }\nslice.length",
            "E1013",
        ),
        (
            "let mut values = [1, 2]\nlet slice = ref values[..1]\nvalues = [3]\nslice.length",
            "E1014",
        ),
        (
            "let mut values = [1, 2]\nlet slice = ref values[{ values = [3]; 0 }..1]\nslice.length",
            "E1014",
        ),
        (
            "let values = [\"owned\"]\nlet slice = ref values[..1]\nlet copy = deref slice\ncopy.length",
            "E1012",
        ),
        (
            "let values = [1, 2]\nlet slices = Routine.scope (ref values) 1 (\\shared _index -> ref shared[..1])\n()",
            "E1013",
        ),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
    }
}

/// PR12: the value `deref` of a shared slice that starts anywhere copies an element type that owns nothing and holds
/// no loan with one `llvm.memcpy` guarded for no bytes (an `i64` length natively, `i32` on wasm32), without a loop. A
/// slice of arrays clones each row in a loop, the numbers of a row move with `memcpy`, and no `memcpy` copies the row
/// headers.
#[test]
fn value_dereference_of_a_slice_copies_plain_elements_with_memcpy() {
    let header_copy = ", ptrtoint (ptr getelementptr (%tz.array, ptr null, i32 1) to i64)\n";
    for (element, plain) in [
        ("ubyte", true),
        ("f64", true),
        ("(i32 * i64)", true),
        ("[i64]", false),
    ] {
        let source = format!(
            "def copy :: ref [{element}] -> i64 -> [{element}]\nfn copy values start = deref (ref values[start..<values.length])"
        );
        let module = analyze(&source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        for (wasm, width) in [(false, "i64"), (true, "i32")] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
            let body = ir
                .split("\n}\n")
                .find(|text| text.contains("define internal %tz.array @tz.fn.Main.copy("))
                .unwrap_or_else(|| panic!("no copy\n{ir}"));
            let memcpy = format!("call void @llvm.memcpy.p0.p0.{width}(ptr ");
            assert_eq!(body.matches(&memcpy).count(), 1, "{element}\n{body}");
            assert!(body.contains("icmp ne i64 %v"), "{body}");
            // Only the rows are cloned in a loop.
            assert_eq!(body.contains("phi i64 [ 0, %"), !plain, "{element}\n{body}");
            assert!(!body.contains(header_copy), "{body}");
        }
    }
}
