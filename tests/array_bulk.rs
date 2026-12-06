use tsuzuri::{analyze, llvm};

#[test]
fn array_bulk_source_apis_and_borrowed_results() {
    for source in [
        "let values = [3, 1, 2]\nlet sorted = Array.sort (ref values)\nArray.sum (ref sorted)",
        "let values = [1, 2, 3]\nlet lists = Array.to_list (ref values)\nlet mapped = List.map (value -> value + 1) (ref lists)\nlet reversed = List.rev (ref mapped)\nlet result = List.to_array (ref reversed)\nArray.sum (ref result)",
        "let values = [|\"a\", \"bb\"|]\nlet mapped = List.mapr (text -> text.length) (ref values)\nList.fold (total -> value -> total + value) 0 (ref mapped)",
        "let values = [|\"a\", \"bb\"|]\nList.foldr (total -> value -> total + value.length) 0 (ref values)",
        "let values = [[1, 2], [], [3]]\nlet combined = Array.concat (ref values)\nArray.sum (ref combined)",
        "let values = [1, 2, 3]\nArray.sum (ref values) + Array.product (ref values)",
        "let values = [1.0, 2.0, 3.0]\nArray.sum (ref values) + Array.product (ref values)",
        "let values = [\"a\", \"bb\"]\nlet mapped = Array.mapr (text -> text.length) (ref values)\nArray.sum (ref mapped)",
        "let values = [\"a\", \"bb\"]\n(Array.at 1 (ref values)).length",
        "let values = [\"a\", \"bb\"]\n(Maybe.get (Array.try_findr (text -> text.length == 2) (ref values))).length",
        "let values = [3, 1, 2]\n*(Array.minr (ref values))",
        "let values = [1, 2, 3]\nArray.foldr_back (value -> state -> deref value + state) 0 (ref values)",
        "let values = [1, 2, 2, 3]\nlet target = 2\nMaybe.get (Array.binary_search (ref target) (ref values))",
        "let left = [\"first\", \"second\"]\nlet right = [\"first\", \"second\"]\nArray.equal (ref left) (ref right)",
    ] {
        let module = analyze(source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        for wasm in [false, true] {
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        }
    }
}

/// `List.foldr` names its state before the element, so the element type is taken from the
/// list, not from the first type argument: a state aligned more strictly than the element
/// (a union with a `string` payload) must not change the chunk layout that reads the element.
#[test]
fn list_foldr_reads_elements_with_the_list_chunk_layout() {
    for (element, list, chunk) in [
        ("i64", "[|3, 4|]", "{ ptr, i64, i64, [0 x i64] }"),
        (
            "[i64]",
            "[|[1, 2], [3]|]",
            "{ ptr, i64, i64, [0 x %tz.array] }",
        ),
        (
            "string",
            "[|\"a\", \"bb\"|]",
            "{ ptr, i64, i64, [0 x %tz.string] }",
        ),
        ("i128", "[|1i128, 2i128|]", "{ ptr, i64, i64, [0 x i128] }"),
    ] {
        let source = format!(
            "def total :: ref [|{element}|] -> Result<i64, string>\nfn total values = List.foldr (\\state item -> match state with | Ok sum -> Ok (sum + 1) | Error error -> Error error) (Ok 0) values\n\nlet values = {list}\nmatch total (ref values) with | Ok sum -> sum | Error _ -> -1"
        );
        let module = analyze(&source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
            let body = ir
                .split("\n}")
                .find(|function| {
                    function.lines().any(|line| {
                        line.starts_with("define internal ")
                            && line.contains(" @tz.builtin.List.foldr.")
                    })
                })
                .unwrap_or_else(|| panic!("{element}: no List.foldr body"));
            assert!(
                body.contains(&format!("getelementptr inbounds {chunk}, ptr")),
                "{element}: {body}"
            );
            assert!(
                !body.contains("{ ptr, i64, i64, [0 x %\"tz.union.Result"),
                "{element}: {body}"
            );
        }
    }
}

#[test]
fn ordered_reductions_preserve_float_types_and_explicit_fusion() {
    for ty in ["f16", "f32", "f64", "f128", "d32", "d64", "d128"] {
        let source = format!(
            "def reductions :: ref [{ty}] -> {ty}\nfn reductions values = Array.sum_pairwise values + Array.sum_kahan values + Array.dot values values + Array.dot_fma values values"
        );
        let module = analyze(&source).unwrap_or_else(|error| panic!("{ty}: {error:?}"));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert!(ir.contains("@tz_soft_fma") || ir.contains("@llvm.fma."));
            assert!(
                !ir.contains(" contract ") && !ir.contains(" reassoc ") && !ir.contains(" fast ")
            );
        }
    }
    for name in ["sum_pairwise", "sum_kahan", "dot", "dot_fma"] {
        let arguments = if name.starts_with("dot") {
            "(ref values) (ref values)"
        } else {
            "(ref values)"
        };
        assert_eq!(
            analyze(&format!("let values = [1, 2]\nArray.{name} {arguments}"))
                .unwrap_err()
                .code,
            "E1005"
        );
    }
    assert_eq!(
        analyze("let left = [1.0f32]\nlet right = [1.0f64]\nArray.dot (ref left) (ref right)")
            .unwrap_err()
            .code,
        "E1003"
    );
    let module = analyze("def separate :: f64 -> f64 -> f64 -> f64\nfn separate left right addend = left * right + addend\ndef dot :: ref [f64] -> ref [f64] -> f64\nfn dot left right = Array.dot left right").unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(!ir.contains("@llvm.fma.") && !ir.contains("call void @tz_soft_fma("));
    assert!(ir.contains("fmul double") && ir.contains("fadd double"));
}

/// F17: `Array.prefetch_read index values` and `Array.prefetch_write index slice` take the array last,
/// the read hint a shared borrow (a whole array, a slice or a fixed-length array) and the write hint an
/// exclusive slice. Neither has an effect: a `pure def` may give the read hint, and both satisfy every
/// effect attribute, also through the whole exclusive slice of `ref mut values`.
#[test]
fn prefetch_hints_take_the_array_last_and_carry_no_effect() {
    for source in [
        "let xs = [1, 2, 3]\nArray.prefetch_read 1 (ref xs)\nArray.prefetch_read 9 xs\nArray.prefetch_read (-1) (ref xs[1..])\nxs[0]",
        "let xs = [1, 2, 3]\nref xs |> Array.prefetch_read 2\nxs[0]",
        "let mut xs = [1, 2, 3]\nArray.prefetch_write 1 (ref mut xs)\nArray.prefetch_write 1 xs\nArray.prefetch_write 0 (ref mut xs[1..])\nref mut xs |> Array.prefetch_write 2\nxs[0]",
        "let fixed: [i64; 3] = FixedArray.init (\\i -> i)\nArray.prefetch_read 1 fixed\nfixed[1]",
        "let texts = [\"a\", \"bb\"]\nArray.prefetch_read 1 (ref texts)\ntexts[1].length",
        "pure def peek :: own i64 -> ref [string] -> i64\nfn peek index values =\n    Array.prefetch_read index values\n    values.length\nlet texts = [\"a\"]\npeek 0 (ref texts)",
        "@no_alloc @no_copy @no_trap @terminates\ndef hinted :: own i64 -> ref [i64] -> ref mut [i64..] -> ref mut [i64] -> i64\nfn hinted index source target whole =\n    Array.prefetch_read index source\n    Array.prefetch_write index target\n    Array.prefetch_write index whole\n    source.length\nlet xs = [1]\nlet mut ys = [2]\nlet mut zs = [3]\nhinted 0 (ref xs) (ref mut ys) (ref mut zs)",
    ] {
        analyze(source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    }
    for (source, code) in [
        (
            "let xs = [1, 2]\nArray.prefetch_read (ref xs) 0\n0",
            "E1003",
        ),
        (
            "let xs = [1, 2]\nArray.prefetch_read 0i32 (ref xs)\n0",
            "E1003",
        ),
        (
            "let xs = [1, 2]\nArray.prefetch_write 0 (ref xs)\n0",
            "E1003",
        ),
        ("let xs = [1, 2]\nArray.prefetch_write 0 xs\n0", "E1014"),
        (
            "pure def poke :: own i64 -> ref mut [i64..] -> unit\nfn poke index values = Array.prefetch_write index values\n0",
            "E1029",
        ),
        // An explicit slice still traps when its bounds are wrong.
        (
            "@no_trap\ndef cut :: ref mut [i64] -> unit\nfn cut values = Array.prefetch_write 0 (ref mut values[1..])\n0",
            "E1031",
        ),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
    }
}

/// F17: natively an index in range reaches `@llvm.prefetch` (read 0 or write 1, locality 3, data cache),
/// declared once; an index out of range skips it, so no address outside the array is formed. WebAssembly
/// has no prefetch instruction, and its IR only takes the arguments.
#[test]
fn prefetch_hints_lower_to_the_intrinsic_natively_and_to_nothing_on_wasm() {
    let source = "def hint :: own i64 -> ref [i64] -> ref mut [string..] -> ref [(i8 * f64)] -> i64\nfn hint index numbers texts pairs =\n    Array.prefetch_read index numbers\n    Array.prefetch_write index texts\n    Array.prefetch_read index pairs\n    Array.prefetch_read (index + 1) numbers\n    numbers.length\n";
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let native = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    assert_eq!(
        native,
        llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
    );
    assert_eq!(
        native
            .matches("declare void @llvm.prefetch.p0(ptr, i32, i32, i32)")
            .count(),
        1
    );
    for (name, element, write) in [
        ("prefetch_read.i64", "i64", 0),
        ("prefetch_write.string", "%tz.string", 1),
        ("prefetch_read.tuple", "{ i8, double }", 0),
    ] {
        let start = native
            .find(&format!("define internal i8 @tz.builtin.Array.{name}"))
            .and_then(|at| native[at..].find(" {\nentry:").map(|body| at + body))
            .unwrap_or_else(|| panic!("no body of Array.{name}\n{native}"));
        let body = &native[start..start + native[start..].find("\n}").unwrap()];
        assert!(body.contains("icmp ult i64 %arg0, "), "{body}");
        assert!(
            body.contains(&format!("getelementptr inbounds {element}, ptr ")),
            "{body}"
        );
        assert!(
            body.contains(&format!(", i32 {write}, i32 3, i32 1)")),
            "{body}"
        );
    }
    let wasm = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    assert!(!wasm.contains("prefetch.p0"), "{wasm}");
    assert!(wasm.contains("@tz.builtin.Array.prefetch_read.i64(i64 %arg0, %tz.array %arg1) nounwind {\nentry:\n  ret i8 0\n}"));
}
