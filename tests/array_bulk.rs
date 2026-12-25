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
        "let values = [1, 2, 2, 3]\nlet target = 2\nMaybe.get (Array.bsearch (ref target) (ref values))",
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
            assert!(ir.contains("@tsuzuri_soft_fma") || ir.contains("@llvm.fma."));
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
    assert!(!ir.contains("@llvm.fma.") && !ir.contains("call void @tsuzuri_soft_fma("));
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

/// C13: `Array.copy_within source_index target_index count slice` takes the indices in the order of `blit` and the
/// slice last, also in a pipeline and on a slice of an array. It needs `Copy` elements and an exclusive slice, and
/// the builtins behind it and behind `blit` and `fill` are private to the std `Array` module.
#[test]
fn copy_within_takes_the_slice_last_and_copy_elements() {
    for source in [
        "let mut xs = [1, 2, 3, 4]\nArray.copy_within 0 1 3 xs\nxs[3]",
        "let mut xs = [1, 2, 3, 4]\nArray.copy_within 2 0 2 (ref mut xs)\nxs[0]",
        "let mut xs = [1, 2, 3, 4]\nref mut xs |> Array.copy_within 1 0 2\nxs[0]",
        "let mut xs = [1, 2, 3, 4]\nArray.copy_within 0 1 2 (ref mut xs[1..<4])\nxs[2]",
        "let mut rows = [[1], [2, 3]]\nArray.copy_within 1 0 1 rows\nrows[0].length",
        "let a = 1\nlet b = 2\nlet mut refs = [ref a, ref b]\nArray.copy_within 1 0 1 refs\nderef refs[0]",
        "def shift :: Copy<'a> => ref mut ['a..] -> unit\nfn shift values = Array.copy_within 0 1 (values.length - 1) values\nlet mut xs = [1, 2, 3]\nshift (ref mut xs)\nxs[2]",
    ] {
        analyze(source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    }
    for (source, code) in [
        (
            "let mut texts = [\"a\", \"b\"]\nArray.copy_within 0 1 1 texts\n0",
            "E1005",
        ),
        (
            "let xs = [1, 2]\nArray.copy_within 0 1 1 (ref xs)\n0",
            "E1003",
        ),
        ("let xs = [1, 2]\nArray.copy_within 0 1 1 xs\n0", "E1014"),
        (
            "let mut xs = [1, 2]\nArray.copy_within (ref mut xs) 0 1 1\n0",
            "E1003",
        ),
        // The bulk paths behind the std functions are private to the std Array module.
        (
            "let mut xs = [1, 2]\nlet wrote = Array.__copy_within 0 1 1 xs\n0",
            "E1022",
        ),
        (
            "let mut xs = [1, 2]\nlet wrote = Array.__fill 0 1 (ref 7) xs\n0",
            "E1022",
        ),
        (
            "let mut xs = [1, 2]\nlet wrote = Array.__blit 0 0 1 (ref [3]) xs\n0",
            "E1022",
        ),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
    }
}

/// The body of the builtin `Array.{name}` in `ir`.
fn bulk_body<'a>(ir: &'a str, name: &str) -> &'a str {
    let start = ir
        .find(&format!("define internal i1 @tz.builtin.Array.{name}("))
        .unwrap_or_else(|| panic!("no body of Array.{name}\n{ir}"));
    &ir[start..start + ir[start..].find("\n}").unwrap()]
}

/// C13: an element that owns nothing and holds no loan moves as bytes after one range check: `blit` with
/// `llvm.memcpy`, `copy_within` with `llvm.memmove`, `fill` with `llvm.memset` for a one-byte element and for a
/// number whose bits are zero (a float compares its bits, so -0.0 is stored), else with a store loop. The length is
/// the pointer width of the target (`i32` on wasm32), and each intrinsic is declared once. Every other element (an
/// array, a function, a borrow) declines with `false`, writing nothing, and the std loop clones it.
#[test]
fn bulk_writers_lower_plain_elements_to_memory_intrinsics() {
    let source = "def run :: ref [i64] -> ref mut [i64..] -> ref mut [ubyte..] -> ref mut [f64..] -> ref mut [bool..] -> ref mut [(i32 * i64)..] -> ref mut [[i64]..] -> ref mut [(unit -> i64)..] -> i64\nfn run source numbers bytes floats flags pairs rows thunks =\n    Array.blit 0 0 1 source numbers\n    Array.copy_within 0 1 1 numbers\n    Array.fill 0 1 0 numbers\n    Array.fill 0 1 7ubyte bytes\n    Array.copy_within 1 0 1 bytes\n    Array.fill 0 1 (-0.0) floats\n    Array.blit 0 0 0 (ref [1.0]) floats\n    Array.fill 0 1 true flags\n    Array.fill 0 1 (1i32, 2) pairs\n    Array.copy_within 0 1 1 pairs\n    Array.fill 0 1 [5] rows\n    Array.copy_within 0 1 1 rows\n    Array.blit 0 0 1 (ref [[6]]) rows\n    Array.fill 0 1 (\\() -> 8) thunks\n    Array.copy_within 0 1 1 thunks\n    numbers[0]\n";
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for (wasm, width) in [(false, "i64"), (true, "i32")] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        for declaration in [
            format!("declare void @llvm.memcpy.p0.p0.{width}("),
            format!("declare void @llvm.memmove.p0.p0.{width}("),
            format!("declare void @llvm.memset.p0.{width}("),
        ] {
            assert_eq!(ir.matches(&declaration).count(), 1, "{declaration}");
        }
        let blit = bulk_body(&ir, "__blit.i64");
        assert!(
            blit.contains("call void @llvm.trap()")
                && blit.contains(&format!("call void @llvm.memcpy.p0.p0.{width}(ptr ")),
            "{blit}"
        );
        for name in [
            "__copy_within.i64",
            "__copy_within.i8u",
            "__copy_within.tuple$Li32$Ci64$R",
        ] {
            let body = bulk_body(&ir, name);
            assert!(
                body.contains(&format!("call void @llvm.memmove.p0.p0.{width}(ptr ")),
                "{body}"
            );
        }
        let bytes = bulk_body(&ir, "__fill.i8u");
        assert!(
            bytes.contains("load i8, ptr %arg2")
                && bytes.contains(&format!("call void @llvm.memset.p0.{width}(ptr ")),
            "{bytes}"
        );
        let numbers = bulk_body(&ir, "__fill.i64");
        assert!(
            numbers.contains("icmp eq i64 %v")
                && numbers.contains(", i8 0, ")
                && numbers.contains("store i64 %v"),
            "{numbers}"
        );
        let floats = bulk_body(&ir, "__fill.f64");
        assert!(
            floats.contains("bitcast double %v") && floats.contains("store double %v"),
            "{floats}"
        );
        for name in ["__fill.bool", "__fill.tuple$Li32$Ci64$R"] {
            let body = bulk_body(&ir, name);
            assert!(
                !body.contains("llvm.memset") && body.contains("ret i1 true"),
                "{body}"
            );
        }
        for name in [
            "__fill.array$Li64$R",
            "__copy_within.array$Li64$R",
            "__blit.array$Li64$R",
            "__fill.fn$Lunit$Ai64$R",
            "__copy_within.fn$Lunit$Ai64$R",
        ] {
            let body = bulk_body(&ir, name);
            assert!(
                body.contains("call void @llvm.trap()")
                    && body.contains("ret i1 false")
                    && !body.contains("llvm.mem"),
                "{body}"
            );
        }
    }
}

/// The body of the function `@{name}(` in `ir`.
fn function_body<'a>(ir: &'a str, name: &str) -> &'a str {
    let start = ir
        .match_indices(&format!(" @{name}("))
        .map(|(at, _)| ir[..at].rfind('\n').map_or(0, |line| line + 1))
        .find(|&line| ir[line..].starts_with("define "))
        .unwrap_or_else(|| panic!("no body of {name}\n{ir}"));
    &ir[start..start + ir[start..].find("\n}").unwrap()]
}

/// PR12: a copy of an array of plain elements (they own nothing and hold no loan) moves the elements with
/// `llvm.memcpy`, guarded so that no bytes read nothing: `Array.append` (two copies into one allocation),
/// `Array.concat` (one per row), `Vec.clone` and a slice's `deref`. Rows of arrays clone each row instead, and no
/// `memcpy` copies their headers. The length is the pointer width of the target, and the intrinsic is declared once.
#[test]
fn copies_of_plain_elements_lower_to_memcpy() {
    let source = "def run :: ref [ubyte] -> ref [(i32 * i64)] -> ref [[i64]] -> ref [[[i64]]] -> ref Vec<f64> -> i64\nfn run bytes pairs rows nested numbers =\n    let a = Array.append bytes bytes\n    let b = Array.append pairs pairs\n    let c = Array.append rows rows\n    let d = Array.concat rows\n    let e = Array.concat nested\n    let f = Vec.clone numbers\n    let g = deref (ref bytes[1..<2])\n    a.length + b.length + c.length + d.length + e.length + Vec.len (ref f) + g.length\n";
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let header_copy = "ptrtoint (ptr getelementptr (%tz.array, ptr null, i32 1) to i64)\n";
    for (wasm, width) in [(false, "i64"), (true, "i32")] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        let memcpy = format!("call void @llvm.memcpy.p0.p0.{width}(ptr ");
        assert_eq!(
            ir.matches(&format!("declare void @llvm.memcpy.p0.p0.{width}("))
                .count(),
            1
        );
        for (name, copies) in [
            ("tz.builtin.Array.__append.i8u", 2),
            ("tz.builtin.Array.__append.tuple$Li32$Ci64$R", 2),
            ("tz.builtin.Array.concat.i64", 1),
            ("tz.builtin.Vec.clone.f64", 1),
        ] {
            let body = function_body(&ir, name);
            assert_eq!(body.matches(&memcpy).count(), copies, "{body}");
            assert!(body.contains("icmp ne i64 %v"), "{body}");
            // Concat loops over its rows, but no copy loops over elements.
            assert_eq!(
                body.contains("phi i64 [ 0, %"),
                name.contains("concat"),
                "{body}"
            );
        }
        for name in [
            "tz.builtin.Array.__append.array$Li64$R",
            "tz.builtin.Array.concat.array$Li64$R",
        ] {
            let body = function_body(&ir, name);
            assert!(
                body.contains("phi i64 [ 0, %") && !body.contains(&format!(", {header_copy}")),
                "{body}"
            );
        }
        let run = function_body(&ir, "tz.fn.Main.run");
        assert!(run.contains(&memcpy), "{run}");
        assert!(!ir.contains(&format!(", {header_copy}")), "{ir}");
    }
}

/// PR12: natively, `==` and `!=` of arrays of integers and characters, and the order of `ubyte` arrays, compare the
/// common prefix with the C library's `memcmp` (declared once). A float (NaN, -0.0), a bool, a tuple (padding), a
/// record with its own `Eq`, and the order of signed or wider integers (whose bytes order otherwise) keep the
/// element loop, and WebAssembly, which has no C library, keeps it for every element type. `Array.equal` is the same
/// comparison.
#[test]
fn structural_comparisons_read_bytes_only_where_the_bytes_order_as_the_values() {
    let named = "record Named { key: i64 }\n\ninstance Eq<Named> {\n    fn eq left right = left.key == right.key\n    fn ne left right = left.key != right.key\n}\n\nrecord Derived { key: i64 } deriving (Eq, Ord)\n\n";
    for (element, operator, bytes) in [
        ("ubyte", "Eq.eq", true),
        ("ubyte", "Eq.ne", true),
        ("ubyte", "Ord.lt", true),
        ("ubyte", "Ord.le", true),
        ("ubyte", "Ord.gt", true),
        ("ubyte", "Ord.ge", true),
        ("i8", "Eq.eq", true),
        ("i8", "Ord.lt", false),
        ("i16u", "Eq.ne", true),
        ("i16u", "Ord.le", false),
        ("i32", "Eq.eq", true),
        ("i32u", "Ord.gt", false),
        ("i64", "Eq.eq", true),
        ("i64", "Ord.ge", false),
        ("i128", "Eq.ne", true),
        ("char", "Eq.eq", true),
        ("char", "Ord.lt", false),
        ("utf8char", "Eq.eq", true),
        ("utf8char", "Ord.lt", false),
        ("f64", "Eq.eq", false),
        ("f32", "Eq.ne", false),
        ("f64", "Ord.lt", false),
        ("bool", "Eq.eq", false),
        ("(i8 * i64)", "Eq.eq", false),
        ("(ubyte * ubyte)", "Ord.lt", false),
        ("Named", "Eq.eq", false),
        ("Derived", "Eq.eq", false),
        ("Derived", "Ord.lt", false),
        ("[f64]", "Eq.eq", false),
    ] {
        let source = format!(
            "{named}def compare :: ref [{element}] -> ref [{element}] -> bool\nfn compare left right = {operator} left right\n"
        );
        let module = analyze(&source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
            let expected = usize::from(bytes && !wasm);
            assert_eq!(
                ir.matches("call i32 @memcmp(").count(),
                expected,
                "{element} {operator} wasm={wasm}"
            );
            assert_eq!(
                ir.matches("declare i32 @memcmp(ptr, ptr, i64)").count(),
                expected,
                "{element} {operator} wasm={wasm}"
            );
        }
    }
    // Several comparisons share the one declaration; a borrowed array and an owned one take the same path.
    let source = "def run :: ref [ubyte] -> [i64] -> [i64] -> bool\nfn run bytes left right = Eq.eq bytes bytes && Ord.lt bytes bytes && left == right && Array.equal bytes bytes\n";
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    assert_eq!(ir.matches("call i32 @memcmp(").count(), 3, "{ir}");
    assert_eq!(ir.matches("declare i32 @memcmp(").count(), 1);
    // `Array.equal` is that comparison, without a `while` loop.
    analyze("@terminates\ndef same :: ref [f64] -> ref [f64] -> bool\nfn same left right = Array.equal left right\n")
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
}
