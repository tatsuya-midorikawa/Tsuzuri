use tsuzuri::syntax::Edition;
use tsuzuri::{analyze, analyze_all, analyze_with_edition, llvm};

fn accepts(source: &str) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    for wasm in [true, false] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "{source}"
        );
    }
    llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
}

fn rejects(source: &str, code: &str, fragment: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    assert!(
        error.message.contains(fragment),
        "{source}\nexpected '{fragment}' in: {}",
        error.message
    );
}

const FILL: &str = "def fill :: ref mut [i64..] -> i64 -> unit = \\values value ->\n    for index in 0i64 .. (values.length - 1) do Array.write index value values\n";
const CONFLICT: &str = "access conflicts with a live borrow";

#[test]
fn exclusive_slice_types_resolve_only_after_ref_mut() {
    accepts(
        "def total :: ref mut [i64..] -> i64 = \\values ->\n    let mut sum = 0i64\n    for value in values do sum = sum + value\n    sum + values.length + values[0]\n\ndef count :: ref mut ['a..] -> i64 = \\values -> values.length\n\nlet mut values: [i64] = [1, 2]\ntotal (ref mut values[0..]) + count (ref mut values[1..])\n",
    );
    accepts(
        "def count {r} :: ref mut {r} ['a..] -> i64 = \\values -> values.length\n\nlet mut values: [i64] = [1]\ncount (ref mut values[0..])\n",
    );
    for source in [
        "def f :: [i64..] -> i64 = \\values -> 0\n",
        "def f :: ref [i64..] -> i64 = \\values -> 0\n",
        "def f :: Vec<[i64..]> -> i64 = \\values -> 0\n",
        "def f :: [[i64..]] -> i64 = \\values -> 0\n",
        "let values: [i64..] = [1]\n()\n",
    ] {
        rejects(
            source,
            "E1005",
            "'[T..]' is only valid directly after 'ref mut'",
        );
    }
    rejects(
        "def f :: [ref mut [i64..]] -> i64 = \\values -> 0\n",
        "E1005",
        "collections cannot hold exclusive borrows",
    );
    let error = analyze("def f :: ref mut [i64..] -> unit = \\values ->\n    let g = \\x -> Array.write 0 x values\n    g 1\n").expect_err("capture");
    assert!(
        error.message.contains("ref mut [i64..]"),
        "{}",
        error.message
    );
}

#[test]
fn exclusive_slices_borrow_named_mutable_arrays() {
    accepts(
        "let mut values: [i64] = [1, 2, 3, 4]\nlet a = ref mut values[1..3]\nArray.write 0 9 a\nlet b = ref mut values[1..]\nArray.write 0 8 b\nlet c = &mut values[..2]\nArray.write 0 7 c\nlet d = ref mut values[1..values.length - 1]\nd.length\n",
    );
    accepts(
        "let mut values: [i64] = [1, 2, 3, 4]\nlet part = ref mut values[1..3]\nArray.write 0 9 part\nlet size = values.length\nlet again = ref mut values[0..1]\nArray.write 0 5 again\nsize + again.length\n",
    );
    rejects(
        "let mut values: [i64] = [1, 2]\nlet part = ref mut values[..]\npart.length\n",
        "E0002",
        "write 'ref mut xs[0..]'",
    );
    rejects(
        "let values: [i64] = [1, 2]\nlet part = values[1..2]\npart.length\n",
        "E0002",
        "array slices must be borrows",
    );
    rejects(
        "let mut values: [i64] = [1, 2, 3]\nlet left = ref mut values[0..1]\nlet right = ref mut values[1..3]\nArray.write 0 5 left\nright.length\n",
        "E1014",
        CONFLICT,
    );
    rejects(
        "let values: [i64] = [1, 2, 3]\nlet part = ref mut values[0..1]\npart.length\n",
        "E1014",
        "mutable access requires 'let mut'",
    );
    rejects(
        "def f :: ref [i64] -> i64 = \\shared ->\n    let part = ref mut shared[0..1]\n    part.length\n",
        "E1014",
        "cannot mutate or exclusively reborrow through a shared reference",
    );
    rejects(
        "let part = ref mut [1, 2, 3][0..2]\npart.length\n",
        "E1014",
        "an exclusive slice must borrow a named array",
    );
    rejects(
        "let mut values: [i64] = [1, 2, 3]\nlet part = ref mut values[0..2]\nvalues.length + part.length\n",
        "E1014",
        CONFLICT,
    );
    rejects(
        "let mut values: [i64] = [1, 2, 3]\nlet part = ref mut values[{ values = [3]; 0 }..1]\npart.length\n",
        "E1014",
        CONFLICT,
    );
    rejects(
        "let mut values: [i64] = [1, 2, 3]\nlet part = ref mut values[0..]\nlet moved = values\npart.length + moved.length\n",
        "E1014",
        CONFLICT,
    );
}

#[test]
fn exclusive_slices_reborrow_and_read_like_shared_slices() {
    accepts(&format!(
        "{FILL}let mut values: [i64] = [1, 2, 3]\nlet part = ref mut values[0..]\nfill part 1\nfill part 2\nlet again = ref mut *part\nfill again 3\nlet keyword = ref mut part\nfill keyword 4\nlet shared = ref part[0..1]\nlet copy = deref part\nshared[0] + part.length + copy[0]\n"
    ));
    accepts(
        "def tail :: ref mut [i64..] -> ref mut [i64..] = \\values -> ref mut values[1..]\n\ndef whole :: ref mut [i64] -> ref mut [i64..] = \\values -> ref mut values[0..]\n\nlet mut values: [i64] = [1, 2, 3]\nlet rest = tail (whole (ref mut values))\nArray.write 0 5 rest\nrest.length\n",
    );
    for (source, code, fragment) in [
        (
            "def f :: ref mut [i64..] -> unit = \\values -> deref values = [1]\n",
            "E1014",
            "cannot replace an exclusive slice as a whole",
        ),
        (
            "def f :: ref mut [i64..] -> unit = \\values -> *values = [1]\n",
            "E1014",
            "cannot replace an exclusive slice as a whole",
        ),
        (
            "def f :: ref mut [i64..] -> unit = \\values ->\n    let g = \\x -> Array.write 0 x values\n    g 1\n",
            "E1005",
            "cannot capture ref mut [i64..] in a reusable function",
        ),
        (
            "def f :: ref mut [i64..] -> i64 = \\values ->\n    tzroutine {\n        let _n = values.length\n    }\n    0\n",
            "E1013",
            "ref mut [i64..] contains a reference",
        ),
        (
            "export def f :: ref mut [i64..] -> i64 = \\values -> 0\n",
            "E1008",
            "",
        ),
        (
            "def f :: unit -> ref mut [i64..] = \\_unit ->\n    let mut values: [i64] = [1]\n    ref mut values[0..1]\n",
            "E1013",
            "",
        ),
        (
            "def f :: ref mut [i64..] -> unit = \\values ->\n    for value in values do Array.write 0 value values\n",
            "E1014",
            CONFLICT,
        ),
        (
            "let mut items: Vec<i64> = Vec.empty()\nlet part = ref mut items[0..1]\npart.length\n",
            "E1005",
            "a slice requires an array",
        ),
        (
            "def f :: ref mut [string..] -> i64 = \\values ->\n    let first = values[0]\n    first.length\n",
            "E1012",
            "",
        ),
        (
            "def f :: ref mut [i64..] -> i64 = \\values ->\n    let element = ref mut values[0]\n    deref element\n",
            "E1014",
            "",
        ),
    ] {
        rejects(source, code, fragment);
    }
}

#[test]
fn call_arguments_convert_to_exclusive_slices() {
    accepts(&format!(
        "{FILL}def whole :: ref mut [i64] -> unit = \\array -> fill array 1\n\nlet mut values: [i64] = [1, 2, 3, 4, 5]\nfill (ref mut values) 7\nfill values 7\nfill &mut values 7\nwhole (ref mut values)\nlet converted: ref mut [i64..] = ref mut values\nArray.write 0 9 converted\nvalues.length\n"
    ));
    accepts(
        "def sum_shared :: ref [i64] -> i64 = \\values -> Array.sum values\n\nlet mut values: [i64] = [1, 2, 3]\nlet part = ref mut values[1..]\nsum_shared part + Array.sum part + Array.len part\n",
    );
    let ir = accepts(
        "def pass :: 'a -> 'a = \\value -> value\n\nlet mut values: [i64] = [1, 2, 3]\nlet whole = pass (ref mut values)\nlet size = whole.length\nlet part = pass (ref mut values[1..])\nArray.write 0 5 part\nsize + part.length\n",
    );
    let definitions = ir
        .lines()
        .filter(|line| line.starts_with("define internal") && line.contains("@tz.fn.Main.pass."))
        .count();
    assert_eq!(definitions, 2, "{ir}");
    let replace = "def replace :: ref mut [i64] -> unit = \\values -> deref values = [7]\n\n";
    for call in [
        "replace values",
        "replace (ref mut *values)",
        "replace (ref mut values)",
    ] {
        rejects(
            &format!("{replace}def f :: ref mut [i64..] -> unit = \\values -> {call}\n"),
            "E1005",
            "an exclusive slice cannot be passed as 'ref mut [T]'",
        );
    }
    rejects(
        "def touch :: ref mut 'a -> unit = \\value -> ()\n\ndef f :: ref mut [i64..] -> unit = \\values -> touch values\n",
        "E1005",
        "an exclusive slice cannot be passed as 'ref mut [T]'",
    );
    rejects(
        &format!("{FILL}def f :: ref [i64] -> unit = \\shared -> fill shared 1\n"),
        "E1014",
        "cannot mutate or exclusively reborrow through a shared reference",
    );
}

#[test]
fn in_place_writes_check_bounds_before_drop_and_store() {
    accepts(
        "def run :: unit -> i64 = \\_unit ->\n    let mut values: [i64] = [1, 2, 3, 4]\n    let mut texts: [string] = [\"a\", \"b\", \"c\"]\n    let part = ref mut values[0..]\n    let mut index = 0i64\n    while index < 4 do\n        Array.write index (index * 10) part\n        index = index + 1\n    Array.swap_in 0 3 part\n    let words = ref mut texts[0..]\n    Array.write 0 \"xyz\" words\n    Array.swap_in 1 2 words\n    part[0] + words[0].length\n",
    );
    // The slice is the last argument, so the value reads it before it is lent to the write.
    accepts(
        "let mut values: [i64] = [1, 2, 3]\nlet tail = ref mut values[1..]\nArray.write 1 (tail[1] * 10) tail\ntail.length\n",
    );
    // Under A47 (OWN-035), direct exclusive-slice arguments are reserved until activation, so a
    // later argument may read `tail` temporarily while mutating `tail` during reservation stays E1014.
    accepts(
        "def put :: ref mut [i64..] -> i64 -> i64 -> unit = \\values index value -> Array.write index value values\n\nlet mut values: [i64] = [1, 2, 3]\nlet tail = ref mut values[1..]\nput tail 1 (tail[1] * 10)\ntail.length\n",
    );
    rejects(
        "def put :: ref mut [i64..] -> i64 -> i64 -> unit = \\values index value -> Array.write index value values\ndef bump :: ref mut [i64..] -> i64 = \\values ->\n    Array.write 0 9 values\n    0\n\nlet mut values: [i64] = [1, 2, 3]\nlet tail = ref mut values[1..]\nput tail 1 (bump tail)\ntail.length\n",
        "E1014",
        CONFLICT,
    );
    let ir = accepts(
        "def put :: ref mut [string..] -> i64 -> string -> unit = \\values index text -> Array.write index text values\n",
    );
    let write = ir
        .split("\ndefine ")
        .find(|function| function.starts_with("internal i8 @tz.builtin.Array.write."))
        .unwrap_or_else(|| panic!("{ir}"));
    let check = write.find("icmp ult i64").expect("bounds check");
    let free = write.find("call void @tz.free").expect("old element drop");
    let store = write.rfind("store %tz.string").expect("store");
    assert!(check < free && free < store, "{write}");
}

#[test]
fn split_halves_share_one_loan() {
    accepts(
        "def rec negate_all :: ref mut [i64..] -> unit = \\values ->\n    let length = Array.len values\n    if length == 1 then\n        let value = values[0]\n        Array.write 0 (0 - value) values\n    elif length > 1 then\n        match Array.split_at_mut (length / 2) values with\n        | (left, right) ->\n            negate_all left\n            negate_all right\n\ndef alternate :: ref mut [i64..] -> unit = \\values ->\n    match Array.split_at_mut 2 values with\n    | (left, right) ->\n        Array.write 0 10 left\n        Array.write 0 30 right\n        Array.write 1 20 left\n        Array.write 1 40 right\n",
    );
    rejects(
        "def f :: ref mut [i64..] -> unit = \\values ->\n    match Array.split_at_mut 1 values with\n    | (left, right) ->\n        Array.write 0 1 values\n        Array.write 0 2 left\n        Array.write 0 3 right\n",
        "E1014",
        CONFLICT,
    );
    rejects(
        "def f :: ref mut [i64..] -> unit = \\values ->\n    match Array.split_at_mut 1 values with\n    | (left, right) ->\n        let inner = ref mut left[0..1]\n        Array.write 0 1 right\n        Array.write 0 2 inner\n",
        "E1014",
        CONFLICT,
    );
}

#[test]
fn sort_in_place_specializes_only_when_used() {
    let ir = accepts(
        "let mut numbers: [i64] = [3, 1, 2]\nlet mut words: [string] = [\"b\", \"a\"]\nArray.sort_mut (ref mut numbers)\nArray.sort_mut (ref mut words)\nnumbers[0] + words[0].length\n",
    );
    assert!(ir.contains("sort_in_place"), "{ir}");
    let ir = accepts("let values: [i64] = [3, 1, 2]\nvalues[0]\n");
    assert!(!ir.contains("sort_in_place"));
}

#[test]
fn exclusive_slice_ir_is_deterministic_and_allocation_free() {
    let ir = accepts(&format!(
        "{FILL}def rec negate_all :: ref mut [i64..] -> unit = \\values ->\n    let length = Array.len values\n    if length == 1 then\n        let value = values[0]\n        Array.write 0 (0 - value) values\n    elif length > 1 then\n        match Array.split_at_mut (length / 2) values with\n        | (left, right) ->\n            negate_all left\n            negate_all right\n"
    ));
    for name in ["fill", "negate_all"] {
        let function = ir
            .split("\ndefine ")
            .find(|function| function.contains(&format!("@tz.fn.Main.{name}(%tz.array")))
            .unwrap_or_else(|| panic!("{name}\n{ir}"));
        assert!(!function.contains("@tz.alloc"), "{function}");
    }
}

#[test]
fn parallel_chunks_lend_disjoint_exclusive_slices() {
    let ir = accepts(
        "def scale :: i64 -> ref mut [i64..] -> unit = \\start chunk ->\n    for index in 0i64 .. (chunk.length - 1) do Array.write index (start + index) chunk\n\nlet mut values: [i64] = [1, 2, 3]\nlet offset = 7i64\nParallel.for_each_chunk 2 scale (ref mut values)\nParallel.for_each_chunk 2 (\\start chunk -> Array.write 0 (start + offset) chunk) (ref mut values)\nlet mut words: [string] = [\"b\", \"a\"]\nParallel.for_each_chunk 1 (\\_start chunk -> Array.sort_mut chunk) (ref mut words)\nvalues[0]\n",
    );
    assert!(ir.contains("@tsuzuri_tz_parallel("), "{ir}");
    for (source, code, fragment) in [
        (
            "let mut values: [i64] = [1, 2, 3]\nlet other: [i64] = [5]\nlet shared = ref other\nParallel.for_each_chunk 2 (\\start chunk -> Array.write 0 shared[0] chunk) (ref mut values)\nvalues[0]\n",
            "E1013",
            "parallel callbacks and values cannot retain borrowed environments",
        ),
        (
            "let mut values: [i64] = [1, 2, 3]\nlet run = Parallel.for_each_chunk 2\nrun (\\start chunk -> ()) (ref mut values)\n",
            "E1013",
            "must be fully applied directly",
        ),
        (
            "let text = \"a\"\nlet mut values: [ref string] = [ref text]\nParallel.for_each_chunk 1 (\\start chunk -> ()) (ref mut values)\n",
            "E1013",
            "ref string contains a reference",
        ),
        (
            "let mut values: [i64] = [1, 2, 3]\nlet shared = ref values\nParallel.for_each_chunk 2 (\\start chunk -> ()) (ref mut values)\nshared.length\n",
            "E1014",
            CONFLICT,
        ),
        (
            "def f :: ref [i64] -> unit = \\values -> Parallel.for_each_chunk 2 (\\start chunk -> ()) values\n",
            "E1014",
            "cannot mutate or exclusively reborrow through a shared reference",
        ),
        (
            "let mut values: [i64] = [1, 2, 3]\nParallel.for_each_chunk 2 (\\start chunk -> Array.write 0 1 values) (ref mut values)\n",
            "E1014",
            "",
        ),
    ] {
        rejects(source, code, fragment);
    }
}

fn rejects_with_kind(source: &str, code: &str, kind: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    assert_eq!(error.kind, Some(kind), "{source}\n{}", error.message);
}

/// A28 review: `Array.write`, and the std functions that write through it, store a function that
/// borrows `text` in `arr`, and `stash` returns it, so `text` stays lent while `leak`'s result
/// lives. Without that, `leak` freed `text` and the call `f ()` read freed memory. A28 gave a body
/// that lends an exclusive borrow to a call no facts; since A31 the store facts put what the write
/// stores in `arr`'s loans, and the facts of `stash` keep `text` in its result. The A30 tip rejects
/// each program at the same place with the same kind.
#[test]
fn a_function_that_writes_in_place_keeps_its_arguments_loans() {
    for write in [
        "Array.write 0 (\\() -> String.len text) (ref mut arr)",
        "Array.set 0 (\\() -> String.len text) (ref mut arr)",
        "Array.fill 0 1 (\\() -> String.len text) (ref mut arr)",
        "Array.write 0 (\\() -> String.len text) (ref mut arr[0..1])",
        "ref mut arr |> Array.write 0 (\\() -> String.len text)",
        "Array.blit 0 0 1 [\\() -> String.len text] (ref mut arr)",
    ] {
        let stash = format!(
            "def stash :: ref string -> own (unit -> i64) -> (unit -> i64)\nfn stash text g =\n    let mut arr = [g]\n    {write}\n    arr[0]\n"
        );
        rejects_with_kind(
            &format!(
                "{stash}def leak :: own i64 -> (unit -> i64)\nfn leak n =\n    let text = str n\n    stash (ref text) (\\() -> 1)\nlet f = leak 123456789\nf ()\n"
            ),
            "E1013",
            "borrow_outlives_block",
        );
        // While `text` lives, the result may hold its borrow.
        accepts(&format!(
            "{stash}let text = str 123456789\nlet f = stash (ref text) (\\() -> 1)\nf ()\n"
        ));
    }
    // A function that only passes the borrow to a writer that keeps it lends it too.
    rejects_with_kind(
        "def helper :: ref string -> (unit -> i64)\nfn helper text =\n    let mut a = [\\() -> 0]\n    Array.write 0 (\\() -> String.len text) (ref mut a)\n    a[0]\ndef stash :: ref string -> own (unit -> i64) -> (unit -> i64)\nfn stash text _g = helper text\ndef leak :: own i64 -> (unit -> i64)\nfn leak n =\n    let text = str n\n    stash (ref text) (\\() -> 1)\nlet f = leak 123456789\nf ()\n",
        "E1013",
        "borrow_outlives_block",
    );
    // A callback that writes into the exclusive borrow that its caller lends it.
    rejects_with_kind(
        "def with_local :: own (ref mut [(unit -> i64)..] -> unit) -> (unit -> i64)\nfn with_local w =\n    let mut a = [\\() -> 0]\n    w (ref mut a)\n    a[0]\ndef stash :: ref string -> (unit -> i64)\nfn stash text = with_local (\\slot -> Array.write 0 (\\() -> String.len text) slot)\ndef leak :: own i64 -> (unit -> i64)\nfn leak n =\n    let text = str n\n    stash (ref text)\nlet f = leak 123456789\nf ()\n",
        "E1013",
        "borrow_outlives_block",
    );
}

/// A28 review: programs that main accepts and that the attempt to track the in-place writes on
/// this branch (now A31) rejected: std writers on reference elements, generic writers of the
/// program (also with a declared region, or `ref 'a` elements), writers without type variables,
/// `MatrixView`'s writers and wrappers of them, and partial applications. A28 leaves them as main
/// has them.
#[test]
fn in_place_writes_that_main_accepts_stay_accepted() {
    for source in [
        "let a = 1\nlet b = 2\nlet mut arr = [ref a]\nArray.set 0 (ref b) (ref mut arr)\nderef arr[0]\n",
        "let a = 1\nlet b = 2\nlet c = 3\nlet mut arr = [ref a, ref b]\nArray.fill 0 1 (ref c) (ref mut arr)\nref mut arr |> Array.set 1 (ref c)\nderef arr[0] + deref arr[1]\n",
        "def pick :: ref i64 -> ref i64 -> i64\nfn pick a b =\n    let mut arr = [a]\n    Array.set 0 b (ref mut arr)\n    deref arr[0]\nlet x = 1\nlet y = 7\npick (ref x) (ref y)\n",
        "def put :: own 'a -> ref mut ['a..] -> unit\nfn put x arr = Array.write 0 x arr\nlet base = 5\nlet mut a = [\\() -> 1]\nput (\\() -> 9) (ref mut a)\nref mut a |> put (\\() -> base)\nlet p = 1\nlet q = 2\nlet mut refs = [ref p]\nput (ref q) (ref mut refs)\na[0] () + deref refs[0]\n",
        "def g {r} :: own 'a -> ref mut {r} ['a..] -> unit\nfn g x d = Array.write 0 x d\nlet base = 4\nlet mut data = [\\() -> 1]\ng (\\() -> base) (ref mut data)\ndata[0] ()\n",
        "def put :: ref 'a -> ref mut [ref 'a..] -> unit\nfn put x arr = Array.write 0 x arr\nlet p = 1\nlet q = 2\nlet mut a = [ref p]\nput (ref q) (ref mut a)\nderef a[0]\n",
        "def store {s} :: ref {s} string -> ref mut {s} [ref {s} string..] -> unit = \\x arr -> Array.write 0 x arr\nlet a = \"ab\"\nlet b = \"cde\"\nlet mut arr = [ref a]\nstore (ref b) (ref mut arr)\narr[0].length\n",
        "def put :: own (unit -> i64) -> ref mut [(unit -> i64)..] -> unit\nfn put f target = Array.write 0 f target\nlet base = 4\nlet mut arr = [\\() -> 1]\nput (\\() -> base) (ref mut arr)\narr[0] ()\n",
        "def rotate :: ref mut [(unit -> i64)..] -> unit\nfn rotate arr =\n    let second = arr[1]\n    Array.write 0 second arr\nlet mut a = [\\() -> 1, \\() -> 2]\nrotate (ref mut a)\na[0] ()\n",
        "def g {r} :: own 'a -> ref mut MatrixView.Mut<'a> {r} -> unit\nfn g x m = MatrixView.write 0 0 x m\nlet a = 1\nlet b = 2\nlet base = 4\nlet mut data = [\\() -> 1, \\() -> 2]\nlet mut grid = MatrixView.of_array_mut 1 2 (ref mut data)\ng (\\() -> base) (ref mut grid)\nlet mut cells = [ref a, ref a]\nlet mut row = MatrixView.of_array_mut 1 2 (ref mut cells)\ng (ref b) (ref mut row)\ndata[0] () + deref cells[0]\n",
        "let base = 1000\nlet source = [\\() -> 7, \\() -> 8]\nlet mut data = [\\() -> 1, \\() -> 2]\nlet mut grid = MatrixView.of_array_mut 1 2 (ref mut data)\nMatrixView.write 0 1 (\\() -> 20) (ref mut grid)\nMatrixView.fill (\\() -> base) (ref mut grid)\nMatrixView.copy_from (MatrixView.of_array 1 2 source) (ref mut grid)\nMatrixView.map_mut (\\f -> \\() -> f () + 1) (ref mut grid)\nref mut grid |> MatrixView.write 0 0 (\\() -> base)\ndata[0] () + data[1] ()\n",
        "def put :: own 'a -> ref mut ['a..] -> unit\nfn put x arr = Array.write 0 x arr\nlet f = put (\\() -> 1)\nlet mut a = [\\() -> 2]\nf (ref mut a)\nlet w = Array.set 0 (\\() -> 5)\nw (ref mut a)\na[0] ()\n",
    ] {
        accepts(source);
    }
}

/// The 1-based line and column of the byte `offset` of `source`.
fn position(source: &str, offset: usize) -> (usize, usize) {
    let before = &source[..offset];
    (
        before.matches('\n').count() + 1,
        before.len() - before.rfind('\n').map_or(0, |at| at + 1) + 1,
    )
}

/// A31: the first error of `source`, in both editions, has `code` and `kind` and starts at
/// `line:column` of `source`.
fn rejects_at(source: &str, code: &str, kind: &str, at: (usize, usize)) {
    for edition in [Edition::E2026, Edition::E2027] {
        let error = analyze_with_edition(source, edition).expect_err(source);
        assert_eq!(
            (error.code, error.kind),
            (code, Some(kind)),
            "edition {edition}\n{source}\n{}",
            error.message
        );
        assert_eq!(
            position(source, error.span.start),
            at,
            "edition {edition}\n{source}\n{}",
            error.message
        );
    }
}

/// A31: `source` is accepted in both editions, with deterministic IR.
fn accepts_in_both(source: &str) {
    accepts(source);
    let module = analyze_with_edition(source, Edition::E2027)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    assert_eq!(
        ir,
        llvm::emit_target(&module, llvm::Entry::Library, false).unwrap(),
        "{source}"
    );
}

/// A31: `Array.write`, and `Array.set`, `Array.fill` and a slice of the array that write through
/// it, keep the borrows of the written value in the owner of the target, as `arr[0] = v` does: the
/// array that holds a function borrowing `text` cannot leave the block that frees `text`. Each
/// program is the reproduction of the ticket (`h1` to `h4`, `h7`), which main accepts and which
/// then reads freed memory; the diagnostic is the one of the assignment `arr[0] = ...` in the same
/// place (`h0`, `Main.tz:7:5`).
#[test]
fn an_in_place_write_keeps_the_written_borrow_in_the_owner() {
    for write in [
        "Array.write 0 (\\() -> String.len borrowed) (ref mut arr)",
        "Array.set 0 (\\() -> String.len borrowed) (ref mut arr)",
        "Array.fill 0 1 (\\() -> String.len borrowed) (ref mut arr)",
        "Array.write 0 (\\() -> String.len borrowed) (ref mut arr[0..1])",
    ] {
        rejects_at(
            &format!(
                "def leak :: i64 -> (unit -> i64)\nfn leak n =\n    let text = str n\n    let borrowed = ref text\n    let mut arr = [\\() -> 1]\n    {write}\n    arr[0]\nlet f = leak 123456789\nf ()"
            ),
            "E1013",
            "borrow_outlives_block",
            (7, 5),
        );
    }
    // h7: the array itself leaves the block.
    rejects_at(
        "def leak :: i64 -> [(unit -> i64)]\nfn leak n =\n    let text = str n\n    let borrowed = ref text\n    let mut arr = [\\() -> 1]\n    Array.write 0 (\\() -> String.len borrowed) (ref mut arr)\n    arr\nlet f = leak 123456789\nf[0] ()",
        "E1013",
        "borrow_outlives_block",
        (7, 5),
    );
    // h9: a reference element that `Array.set` writes outlives the block of its owner, as with
    // `arr[0] = ref local` (`Main.tz:4:19`).
    rejects_at(
        "def leak :: i64 -> ref string -> i64\nfn leak n other =\n    let mut arr = [other]\n    if n > 0 then {\n        let local = str n;\n        Array.set 0 (ref local) (ref mut arr)\n    } else ()\n    arr[0].length\nlet o = \"ab\"\nleak 123456789 (ref o)",
        "E1013",
        "assignment_extends_borrow",
        (4, 19),
    );
}

/// A31: while the array holds what a write stored, the borrowed `text` cannot move (`h6`; main
/// accepts it and `arr[0] ()` reads the moved string). The same holds for a generic writer of the
/// program and one without type variables (their bodies write with `Array.write`, and the facts of
/// the call store the value in the caller's array), and for `MatrixView.write` through a window of
/// `data`, which reaches the owner of the window's array. Each diagnostic is the one of
/// `arr[0] = ...` (or `data[0] = ...`) in place of the write.
#[test]
fn a_written_borrow_keeps_its_source_from_moving() {
    for last in ["arr[0] ()", "arr[0] () * 100 + moved.length"] {
        rejects_at(
            &format!(
                "let text = str 123456789\nlet borrowed = ref text\nlet mut arr = [\\() -> 1]\nArray.write 0 (\\() -> String.len borrowed) (ref mut arr)\nlet moved = text\n{last}"
            ),
            "E1014",
            "borrow_conflict",
            (5, 13),
        );
    }
    for put in [
        "def put :: own 'a -> ref mut ['a..] -> unit\nfn put x arr = Array.write 0 x arr\n",
        "def put :: own (unit -> i64) -> ref mut [(unit -> i64)..] -> unit\nfn put f target = Array.write 0 f target\n",
    ] {
        rejects_at(
            &format!(
                "{put}let text = str 123456789\nlet borrowed = ref text\nlet mut arr = [\\() -> 1]\nput (\\() -> String.len borrowed) (ref mut arr)\nlet moved = text\narr[0] () * 100 + moved.length"
            ),
            "E1014",
            "borrow_conflict",
            (7, 13),
        );
    }
    rejects_at(
        "let text = str 123456789\nlet borrowed = ref text\nlet mut data = [\\() -> 1, \\() -> 2]\nlet mut grid = MatrixView.of_array_mut 1 2 (ref mut data)\nMatrixView.write 0 0 (\\() -> String.len borrowed) (ref mut grid)\nlet moved = text\ndata[0] () * 100 + moved.length",
        "E1014",
        "borrow_conflict",
        (6, 13),
    );
}

#[test]
fn a51_array_at_mut_try_at_mut_and_element_exclusive_borrows() {
    use tsuzuri::syntax::Edition;

    let emit_ed = |source: &str, edition: Edition, wasm: bool| -> String {
        let module = tsuzuri::analyze_with_edition(source, edition)
            .unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
    };

    // 1. `Array.at_mut` and `Array.try_at_mut` work across all editions, satisfy `@no_alloc` /
    // `@no_copy` (and `@no_trap` / `pure` for `try_at_mut`), and use `Niche::NullPointer` on native
    // (`ptr`) vs `{ i8, ptr }` on WASM.
    let builtins_prog = "\
@no_alloc
@no_copy
def bump_at :: own i64 -> ref mut [i64..] -> unit = \\idx slice ->
    let elem = Array.at_mut idx slice
    deref elem = deref elem + 10

@no_alloc
@no_copy
@no_trap
def try_bump_at :: own i64 -> ref mut [i64..] -> bool = \\idx slice ->
    match Array.try_at_mut idx slice with
    | Some elem ->
        deref elem = deref elem + 100
        true
    | None -> false

@no_trap
pure def pure_local_try :: own i64 -> i64 = \\idx ->
    let mut arr = [10, 20]
    match Array.try_at_mut idx (ref mut arr) with
    | Some elem ->
        deref elem = deref elem + 5
        arr[0] + arr[1]
    | None -> 0

def run_all :: i64
fn run_all =
    let mut arr = [1, 2, 3]
    let mut fix: [i64; 3] = [10, 20, 30]
    bump_at 1 (ref mut arr)
    bump_at 2 (ref mut fix)
    let ok1 = try_bump_at 0 (ref mut arr)
    let ok2 = ref mut fix |> try_bump_at 1
    let bad = try_bump_at (-1) (ref mut arr)
    arr[0] + arr[1] + fix[1] + fix[2] + (if ok1 && ok2 && not bad then 1 else 0)
";
    let native_ir = emit_ed(builtins_prog, Edition::E2026, false);
    let wasm_ir = emit_ed(builtins_prog, Edition::E2026, true);
    assert!(llvm::duplicate_declarations(&native_ir).is_empty());
    assert!(llvm::duplicate_declarations(&wasm_ir).is_empty());
    assert!(
        !native_ir.contains("tz.union.Maybe.Maybe[refmut[i64]]")
            && native_ir.contains("define internal ptr @tz.builtin.Array.try_at_mut."),
        "{native_ir}"
    );
    assert!(
        wasm_ir.contains("%\"tz.union.Maybe.Maybe[refmut[i64]]\" = type { i8, ptr }")
            && wasm_ir.contains(
                "define internal %\"tz.union.Maybe.Maybe[refmut[i64]]\" @tz.builtin.Array.try_at_mut."
            ),
        "{wasm_ir}"
    );

    // `Array.at_mut` traps on out-of-bounds, so `@no_trap` rejects it.
    let no_trap_err = tsuzuri::analyze(
        "@no_trap\ndef bad :: ref mut [i64..] -> ref mut i64 = \\s -> Array.at_mut 0 s\n0",
    )
    .expect_err("Array.at_mut may trap");
    assert_eq!(no_trap_err.code, "E1031");

    // 2. Edition 2027+ place exclusive borrows (`ref mut arr[i]`, `&mut arr[i]`, `ref mut slice[i]`,
    // `ref mut fix[i]`, `ref mut arr[i].field`, `ref mut arr[i].buf[0..]`, `ref mut arr[^1]`, and
    // implicit argument / pipeline forms), while edition 2026 keeps rejecting `ref mut arr[i]`.
    let place_2027 = "\
record Conn { state: i64, rlen: i64, rbuf: [ubyte], peer: string }

def handle_conn :: own ubyte -> ref mut Conn -> unit = \\byte c ->
    c.state = c.state + 1
    Array.write c.rlen byte c.rbuf
    c.rlen = c.rlen + 1

def bump :: ref mut i64 -> unit = \\p -> deref p = deref p + 1

def run_slab :: ref mut [Conn..] -> ref mut [i64; 3] -> i64 = \\slab fix ->
    let mut conns = [
        Conn { state: 0, rlen: 0, rbuf: [0ubyte, 0ubyte], peer: \"a\" },
        Conn { state: 10, rlen: 0, rbuf: [0ubyte, 0ubyte], peer: \"b\" }
    ]
    handle_conn 42ubyte (ref mut conns[0])
    handle_conn 99ubyte (ref mut conns[1])
    handle_conn 43ubyte conns[0]
    conns[1] |> handle_conn 100ubyte
    bump (ref mut conns[0].state)
    Array.write 0 7ubyte (ref mut conns[1].rbuf[0..])
    handle_conn 5ubyte (ref mut slab[0])
    bump (ref mut fix[2])
    conns[0].state + conns[1].state + (conns[0].rbuf[1] as i64) + fix[2]
";
    for wasm in [false, true] {
        let ir = emit_ed(place_2027, Edition::E2027, wasm);
        assert!(llvm::duplicate_declarations(&ir).is_empty());
    }
    let place_2028 = "\
def run28 :: i64
fn run28 =
    let mut xs = [10, 20, 30]
    let p = ref mut xs[^1]
    deref p = deref p + 5
    xs[2]
";
    for wasm in [false, true] {
        let ir = emit_ed(place_2028, Edition::E2028, wasm);
        assert!(llvm::duplicate_declarations(&ir).is_empty());
    }

    let err_2026 = tsuzuri::analyze("let mut arr = [1, 2]\nlet p = ref mut arr[0]\nderef p")
        .expect_err("2026 rejects ref mut arr[0]");
    assert_eq!(err_2026.code, "E1014");
    assert_eq!(err_2026.kind, Some("mutate_immutable_value"));
    assert!(
        err_2026
            .help
            .as_deref()
            .unwrap_or("")
            .contains("edition 2027"),
        "help={:?}",
        err_2026.help
    );

    // 3. Soundness & aliasing rejections in edition 2027+:
    for (bad, expected_code, expected_kind) in [
        // Live element borrow blocks reading, writing, moving, or taking another element borrow.
        (
            "let mut arr = [1, 2, 3]\nlet e = ref mut arr[0]\nlet n = arr.length\nderef e = n\narr[0]",
            "E1014",
            "borrow_conflict",
        ),
        (
            "let mut arr = [1, 2, 3]\nlet e = ref mut arr[0]\nlet x = arr[1]\nderef e = x\narr[0]",
            "E1014",
            "borrow_conflict",
        ),
        (
            "let mut arr = [1, 2, 3]\nlet e = ref mut arr[0]\narr[1] = 9\nderef e = 5\narr[0]",
            "E1014",
            "borrow_conflict",
        ),
        (
            "let mut arr = [\"a\", \"b\"]\nlet e = ref mut arr[0]\nlet moved = arr\nderef e = \"x\"\nmoved.length",
            "E1014",
            "borrow_conflict",
        ),
        (
            "let mut arr = [1, 2, 3]\nlet e0 = ref mut arr[0]\nlet e1 = ref mut arr[1]\nderef e0 = deref e1\narr[0]",
            "E1014",
            "borrow_conflict",
        ),
        (
            "let mut arr = [1, 2, 3]\nlet e0 = Array.at_mut 0 (ref mut arr)\nlet e1 = Array.at_mut 1 (ref mut arr)\nderef e0 = deref e1\narr[0]",
            "E1014",
            "borrow_conflict",
        ),
        (
            "let mut arr = [1, 2, 3]\nmatch Array.try_at_mut 0 (ref mut arr) with\n| Some e ->\n    let x = arr[1]\n    deref e = x\n    0\n| None -> 0",
            "E1014",
            "borrow_conflict",
        ),
        // A38: mutating or exclusively borrowing base inside index expression -> E1014.
        (
            "def mutate :: ref mut [i64] -> i64 = \\xs -> { Array.write 0 9 xs; 0 }\nlet mut arr = [1, 2]\nlet e = ref mut arr[mutate (ref mut arr)]\nderef e",
            "E1014",
            "borrow_conflict",
        ),
        (
            "let mut arr = [1, 2]\nlet e = ref mut arr[{ arr = [3, 4]; 0 }]\nderef e",
            "E1014",
            "borrow_conflict",
        ),
        // Immutable binding, shared reference, const, temporary, list, Vec, and Drop.drop.
        (
            "let arr = [1, 2]\nlet e = ref mut arr[0]\nderef e",
            "E1014",
            "mutate_immutable_value",
        ),
        (
            "def f :: ref [i64] -> i64 = \\arr -> { let e = ref mut arr[0]; deref e }\n0",
            "E1014",
            "mutate_through_shared_reference",
        ),
        (
            "const C: [i64] = [1, 2]\nlet e = ref mut C[0]\nderef e",
            "E1014",
            "mutate_through_shared_reference",
        ),
        (
            "def mk :: unit -> [i64] = \\() -> [1, 2]\nlet e = ref mut (mk ())[0]\nderef e",
            "E1013",
            "borrow_of_temporary",
        ),
        (
            "let mut list = [|1, 2|]\nlet e = ref mut list[0]\nderef e",
            "E1014",
            "mutate_immutable_value",
        ),
        (
            "let mut v = Vec.of_array [1, 2]\nlet e = ref mut v[0]\nderef e",
            "E1014",
            "mutate_immutable_value",
        ),
        (
            "record Holder { xs: [i64] }\ninstance Drop<Holder> {\n    fn drop self =\n        let e = ref mut self.xs[0]\n        deref e = 0\n}\n0",
            "E1012",
            "drop_replace_whole_value",
        ),
        // Escaping local borrows and A31 stored-borrow tracking.
        (
            "def bad :: unit -> ref mut i64 = \\() -> { let mut arr = [1, 2]; ref mut arr[0] }\n0",
            "E1013",
            "borrow_outlives_block",
        ),
        (
            "def bad :: unit -> ref mut i64 = \\() -> { let mut arr = [1, 2]; Array.at_mut 0 (ref mut arr) }\n0",
            "E1013",
            "borrow_outlives_block",
        ),
        (
            "def bad :: unit -> Maybe<ref mut i64> = \\() -> { let mut arr = [1, 2]; Array.try_at_mut 0 (ref mut arr) }\n0",
            "E1013",
            "borrow_outlives_block",
        ),
        (
            "def leak :: own i64 -> i64 = \\n ->\n    let outer = n\n    let mut slots: [ref i64] = [ref outer]\n    if n > 0 then\n        let local = n + 1\n        deref (Array.at_mut 0 (ref mut slots)) = ref local\n    deref slots[0]\nleak 1",
            "E1013",
            "assignment_extends_borrow",
        ),
        (
            "def leak :: own i64 -> i64 = \\n ->\n    let outer = n\n    let mut slots: [ref i64] = [ref outer]\n    if n > 0 then\n        let local = n + 1\n        match Array.try_at_mut 0 (ref mut slots) with\n        | Some slot -> deref slot = ref local\n        | None -> ()\n    deref slots[0]\nleak 1",
            "E1013",
            "assignment_extends_borrow",
        ),
        (
            "record RefSlot { r: ref i64 }\ndef leak :: own i64 -> i64 = \\n ->\n    let outer = n\n    let mut slots = [RefSlot { r: ref outer }]\n    if n > 0 then\n        let local = n + 1\n        deref (ref mut slots[0]) = RefSlot { r: ref local }\n    deref slots[0].r\nleak 1",
            "E1013",
            "assignment_extends_borrow",
        ),
        (
            "let x = 1\nlet mut slots: [ref i64] = [ref x]\nlet p = ref mut slots[0]\nderef p",
            "E1014",
            "mutate_through_shared_reference",
        ),
        (
            "let text = str 12345\nlet borrowed = ref text\nlet mut fns: [unit -> i64] = [\\() -> 0]\nderef (ref mut fns[0]) = (\\() -> String.len borrowed)\nlet moved = text\nfns[0] () + moved.length",
            "E1014",
            "borrow_conflict",
        ),
    ] {
        let err = tsuzuri::analyze_with_edition(bad, Edition::E2027).expect_err(bad);
        assert_eq!(err.code, expected_code, "{bad}\n{}", err.message);
        assert_eq!(err.kind, Some(expected_kind), "{bad}\n{}", err.message);
    }

    // `None` arm releases the temporary borrow of `Array.try_at_mut`, allowing mutation in `None`.
    let none_releases = "\
def fallback :: own i64 -> i64 = \\idx ->
    let mut arr = [10, 20]
    match Array.try_at_mut idx (ref mut arr) with
    | Some elem ->
        deref elem = 99
        arr[0]
    | None ->
        arr[0] = 77
        arr[0]
";
    for wasm in [false, true] {
        let ir = emit_ed(none_releases, Edition::E2027, wasm);
        assert!(llvm::duplicate_declarations(&ir).is_empty());
    }
}

#[test]
fn a51_element_exclusive_borrows_allocate_zero_bytes_native() {
    run_a51_zero_alloc_e2e(tsuzuri::driver::Target::Native);
}

#[test]
fn a51_element_exclusive_borrows_allocate_zero_bytes_wasm() {
    run_a51_zero_alloc_e2e(tsuzuri::driver::Target::Wasm32);
}

fn run_a51_zero_alloc_e2e(target: tsuzuri::driver::Target) {
    use tsuzuri::syntax::Edition;
    // Native & WASM (-O0 / -O3) execution with `Alloc.snapshot` / `Alloc.since` verifying 0 heap
    // allocations during in-place `Conn` slab mutations and exact `try_at_mut` boundary handling.
    let e2e = r#"
record Conn { state: i64, rlen: i64, rbuf: [ubyte], label: string }

def advance :: own ubyte -> ref mut Conn -> unit
fn advance b c =
    c.state = c.state + 1
    Array.write c.rlen b c.rbuf
    c.rlen = c.rlen + 1

test "A51 element exclusive borrows allocate zero bytes across native and WASM" =
    let mut conns = Array.init 3 (\i -> Conn {
        state: i * 10,
        rlen: 0,
        rbuf: Array.zero_create 4,
        label: str (i + 100)
    })
    let mut fixed: [i64; 3] = [5, 6, 7]
    let mut empty: [i64] = []
    let before = Alloc.snapshot ()

    advance 11ubyte (ref mut conns[0])
    advance 22ubyte (Array.at_mut 1 (ref mut conns))
    match Array.try_at_mut 2 (ref mut conns) with
    | Some c -> advance 33ubyte c
    | None -> Test.is_true false
    Test.is_true (Maybe.is_none (ref (Array.try_at_mut (-1) (ref mut conns))))
    Test.is_true (Maybe.is_none (ref (Array.try_at_mut 3 (ref mut conns))))
    Test.is_true (Maybe.is_none (ref (Array.try_at_mut 9223372036854775807 (ref mut conns))))
    Test.is_true (Maybe.is_none (ref (Array.try_at_mut 0 (ref mut empty))))
    deref (ref mut fixed[1]) = 60
    deref (Array.at_mut 2 (ref mut fixed)) = 70
    deref (ref mut conns[^0].state) = 99

    let used = Alloc.since before
    Test.is_true (used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && used.bytes == 0)
    Test.is_true (conns[0].state == 1 && conns[0].rbuf[0] == 11ubyte)
    Test.is_true (conns[1].state == 11 && conns[1].rbuf[0] == 22ubyte)
    Test.is_true (conns[2].state == 99 && conns[2].rbuf[0] == 33ubyte)
    Test.is_true (fixed[1] == 60 && fixed[2] == 70)
"#;
    let e2e_mod = tsuzuri::analyze_with_edition(e2e, Edition::E2028).unwrap();
    for optimization in [0, 3] {
        let report = tsuzuri::driver::run_tests(
            &e2e_mod,
            &tsuzuri::driver::TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
        assert_eq!(report.results.len(), 1);
        assert!(
            report.results[0].failure.is_none(),
            "{target:?} -O{optimization}: {:?}",
            report.results[0]
        );
    }
}

/// A31: a function that writes a borrow of its own local into the target of its `ref mut`
/// parameter hands the caller a borrow that dies when the function returns. No fact of the call
/// can keep it alive, so the definition is rejected where it writes (main accepts it, and
/// `arr[0] ()` reads the freed `s`). The assignment `target[0] = ...` is rejected there too
/// (`store_region_unnamed`).
#[test]
fn a_write_of_a_local_borrow_through_a_parameter_is_rejected_where_it_is_made() {
    rejects_at(
        "def bad :: ref mut [(unit -> i64)..] -> unit\nfn bad target =\n    let s = str 123456789\n    let b = ref s\n    Array.write 0 (\\() -> String.len b) target\nlet mut arr = [\\() -> 1]\nbad (ref mut arr)\narr[0] ()",
        "E1013",
        "store_local_borrow_through_reference",
        (5, 5),
    );
}

/// A31: a read parameter of edition 2027 is a shared reference to the caller's value. A function
/// value given to one is called through `deref`, and a value given to one is lent as a borrowed
/// temporary, whose value is what the temporary holds. The facts follow both: `apply_read` calls
/// its function-valued read parameter with its array (a higher-order fact, as for an `own`
/// parameter), and `put_read` stores the value behind its read parameter (the temporary's
/// contents). Each program reads the freed `text` with the stage 3 compiler in edition 2027 (and
/// is rejected in edition 2026, whose parameters are values); the diagnostic is the one of
/// `arr[0] = ...` in place of the write: the array that holds a function borrowing `text` leaves
/// the block that frees it. A function value that writes an owned function, or that only reads
/// what it captured, stays accepted (13 and 6 by hand).
#[test]
fn a_read_parameter_keeps_what_its_writer_stores() {
    const APPLY: &str = "def apply_read :: (ref mut [(unit -> i64)..] -> unit) -> ref mut [(unit -> i64)..] -> unit\nfn apply_read w arr = w arr\n";
    const PUT: &str = "def put_read :: (unit -> i64) -> ref mut [(unit -> i64)..] -> unit\nfn put_read x arr = Array.write 0 x arr\n";
    const PUT_GENERIC: &str =
        "def put_read :: 'a -> ref mut ['a..] -> unit\nfn put_read x arr = Array.write 0 x arr\n";
    for (header, write) in [
        (
            APPLY,
            "apply_read (Array.set 0 (\\() -> String.len borrowed)) (ref mut arr)",
        ),
        (
            APPLY,
            "apply_read (\\a -> Array.write 0 (\\() -> String.len borrowed) a) (ref mut arr)",
        ),
        (
            APPLY,
            "apply_read (Array.write 0 (\\() -> String.len borrowed)) (ref mut arr)",
        ),
        (PUT, "put_read (\\() -> String.len borrowed) (ref mut arr)"),
        (
            PUT_GENERIC,
            "put_read (\\() -> String.len borrowed) (ref mut arr)",
        ),
    ] {
        rejects_at(
            &format!(
                "{header}def leak :: i64 -> (unit -> i64)\nfn leak n =\n    let text = str n\n    let borrowed = ref text\n    let mut arr = [\\() -> 1]\n    {write}\n    arr[0]\nlet f = leak 123456789\nf ()"
            ),
            "E1013",
            "borrow_outlives_block",
            (9, 5),
        );
    }
    // A partial application of a named writer over a reference parameter.
    rejects_at(
        &format!(
            "def put :: ref string -> ref mut [(unit -> i64)..] -> unit\nfn put t a = Array.write 0 (\\() -> String.len t) a\n{APPLY}def leak :: i64 -> (unit -> i64)\nfn leak n =\n    let text = str n\n    let mut arr = [\\() -> 1]\n    apply_read (put (ref text)) (ref mut arr)\n    arr[0]\nlet f = leak 123456789\nf ()"
        ),
        "E1013",
        "borrow_outlives_block",
        (10, 5),
    );
    // The borrowed `text` moves while `arr` lives.
    rejects_at(
        &format!(
            "{APPLY}let text = str 123\nlet b = ref text\nlet mut arr = [\\() -> 1]\napply_read (Array.set 0 (\\() -> String.len b)) (ref mut arr)\nlet moved = text\narr[0] () + moved.length"
        ),
        "E1014",
        "borrow_conflict",
        (7, 13),
    );
    for source in [
        format!(
            "{APPLY}let text = str 123\nlet b = ref text\nlet mut arr = [\\() -> 1]\napply_read (\\_a -> ()) (ref mut arr)\napply_read (\\a -> Array.write 0 (\\() -> 7) a) (ref mut arr)\nlet n = b.length\nlet moved = text\nn + moved.length + arr[0] ()"
        ),
        format!(
            "{APPLY}let text = str 123\nlet b = ref text\nlet mut arr = [\\() -> 1]\napply_read (\\a -> {{ let k = b.length; Array.write 0 (\\() -> k) a }}) (ref mut arr)\nlet moved = text\nmoved.length + arr[0] ()"
        ),
    ] {
        accepts_in_both(&source);
    }
}

/// A31: writes that store nothing new in the owner stay accepted (main accepts them; the values
/// are checked by the `in_place_writes` suite of `tests/features.mjs`): reference elements written
/// with std writers, partial applications of writers, `MatrixView` wrappers, write-backs of an
/// element read from the same target (`put_last_first`, `bump`, two `rotate`s before the array
/// moves), `Array.blit` before its source is written (the source's element, not the borrow of the
/// source, goes into `dst`), `Array.copy_within` of borrowed elements and of functions that borrow
/// (C13: what the array holds moves inside it), and a function value that only reads what it captured.
#[test]
fn writes_that_store_nothing_new_stay_accepted() {
    for source in [
        "let a = \"a\"\nlet b = \"abc\"\nlet mut arr = [ref a, ref a]\nArray.set 1 (ref b) (ref mut arr)\narr[1].length",
        "let a = 1\nlet b = 2\nlet c = 3\nlet mut arr = [ref a, ref b, ref a]\nref mut arr |> Array.set 0 (ref c)\nderef arr[0] * 100 + deref arr[1] * 10 + deref arr[2] + 2",
        "let a = 1\nlet b = 2\nlet c = 3\nlet mut arr = [ref a, ref b, ref b]\nArray.fill 0 1 (ref c) (ref mut arr)\nderef arr[0] * 100 + deref arr[1] * 10 + deref arr[2]",
        "let mut a = [\\() -> 2]\nlet w = Array.set 0 (\\() -> 5)\nw (ref mut a)\na[0] ()",
        "def put :: own 'a -> ref mut ['a..] -> unit\nfn put x arr = Array.write 0 x arr\nlet f = put (\\() -> 1)\nlet mut a = [\\() -> 2]\nf (ref mut a)\na[0] ()",
        "let mut data = [\\() -> 1]\nlet mut grid = MatrixView.of_array_mut 1 1 (ref mut data)\nlet w = MatrixView.write 0 0 (\\() -> 2)\nw (ref mut grid)\ndata[0] ()",
        "def g :: own 'a -> ref mut MatrixView.Mut<'a> -> unit\nfn g x m = MatrixView.write 0 0 x m\nlet base = 4\nlet mut data = [\\() -> 1, \\() -> 2]\nlet mut grid = MatrixView.of_array_mut 1 2 (ref mut data)\ng (\\() -> base) (ref mut grid)\ndata[0] ()",
        "def g {r} :: Copy<'a> => own 'a -> ref mut MatrixView.Mut<'a> {r} -> unit\nfn g x m = MatrixView.fill x m\nlet base = 4\nlet mut data = [\\() -> 1, \\() -> 2]\nlet mut grid = MatrixView.of_array_mut 1 2 (ref mut data)\ng (\\() -> base) (ref mut grid)\nlet a = 1\nlet b = 2\nlet mut cells = [ref a, ref a]\nlet mut row = MatrixView.of_array_mut 1 2 (ref mut cells)\ng (ref b) (ref mut row)\ndata[0] () + deref cells[0]",
        "def put_last_first :: ref mut [(unit -> i64)..] -> unit\nfn put_last_first arr =\n    let last = arr[arr.length - 1]\n    Array.write 0 last arr\nlet mut a = [\\() -> 1, \\() -> 2]\nput_last_first (ref mut a)\na[0] ()",
        "def bump :: ref mut [(unit -> i64)..] -> unit\nfn bump arr =\n    for i in 0 ..= (arr.length - 1) do\n        let f = arr[i]\n        Array.write i (\\() -> f () + 1) arr\nlet mut a = [\\() -> 1, \\() -> 2]\nbump (ref mut a)\na[0] () + a[1] ()",
        "def rotate :: ref mut [(unit -> i64)..] -> unit\nfn rotate arr =\n    let second = arr[1]\n    Array.write 0 second arr\nlet mut a = [\\() -> 1, \\() -> 2]\nrotate (ref mut a)\nrotate (ref mut a)\nlet b = a\nb[0] () + b[1] ()",
        "let a = 1\nlet b = 2\nlet mut src = [ref a]\nlet mut dst = [ref b]\nArray.blit 0 0 1 (ref src) (ref mut dst)\nArray.set 0 (ref b) (ref mut src)\nderef dst[0] * 10 + deref src[0]",
        "let a = 1\nlet b = 2\nlet mut arr = [ref a, ref b, ref a]\nArray.copy_within 0 1 2 (ref mut arr)\nlet moved = arr\nderef moved[0] * 100 + deref moved[1] * 10 + deref moved[2]",
        "let text = str 123456789\nlet borrowed = ref text\nlet mut arr = [\\() -> 1, \\() -> String.len borrowed]\nArray.copy_within 1 0 1 (ref mut arr)\narr[0] () + arr[1] ()",
        "def apply :: own (ref mut [(unit -> i64)..] -> i64) -> ref mut [(unit -> i64)..] -> i64\nfn apply g arr = g arr\nlet text = str 123456789\nlet borrowed = ref text\nlet mut arr = [\\() -> 3]\nlet n = apply (\\a -> a[0] () + String.len borrowed) (ref mut arr)\nlet moved = text\narr[0] () + n + moved.length",
    ] {
        accepts_in_both(source);
    }
}

/// A31: the writes that main rejects stay rejected with the same diagnostics, and tracking the
/// writes adds none: function elements sorted in place (rejected inside std, and reported at the
/// call with the std place as a note, GA27), slices whose element region a type cannot name, stores
/// through a `ref mut` parameter without a named target region (also of values that hold no
/// borrow), and a parallel callback that borrows its environment.
#[test]
fn writes_that_main_rejects_keep_their_diagnostics() {
    let array = include_str!("../std/Array.tz");
    for (source, expected) in [
        (
            "let mut arr = [\\() -> 2, \\() -> 1]\nArray.sort_with_mut (\\x y -> x () - y ()) (ref mut arr)\narr[0] ()",
            &[("E1014", "borrow_conflict", (2, 1), Some((1986, 15)))][..],
        ),
        (
            "let mut arr = [\\() -> 2, \\() -> 1]\nArray.sort_by_mut (\\x -> x ()) (ref mut arr)\narr[0] ()",
            &[("E1014", "borrow_conflict", (2, 1), Some((1999, 15)))][..],
        ),
    ] {
        // The place in the source, and the place in std/Array.tz that the note keeps.
        let at = |error: &tsuzuri::diagnostic::Diagnostic| {
            (
                error.code,
                error.kind.unwrap_or(""),
                position(source, error.span.start),
                error
                    .related
                    .iter()
                    .find(|related| related.role == tsuzuri::diagnostic::RelatedRole::Note)
                    .map(|related| position(array, related.span.start)),
            )
        };
        let found: Vec<_> = analyze_all(source)
            .expect_err(source)
            .diagnostics
            .iter()
            .map(at)
            .collect();
        assert_eq!(found, expected, "{source}");
        let first = analyze_with_edition(source, Edition::E2027).expect_err(source);
        assert_eq!(at(&first), expected[0], "edition 2027\n{source}");
    }
    for (source, code, kind, at) in [
        (
            "def store {r s} :: ref {s} string -> ref mut {r} [ref {s} string..] {s} -> unit = \\x arr -> Array.write 0 x arr\n0",
            "E1005",
            "unsized_slice_type_position",
            (1, 50),
        ),
        (
            "def store {r s} :: ref {s} string -> ref mut {r} [ref {s} string..] -> unit = \\x arr -> Array.write 0 x arr\n0",
            "E1013",
            "field_mixes_regions",
            (1, 38),
        ),
        (
            "def push :: ref mut Vec<(unit -> i64)> -> unit\nfn push v = Vec.push_mut (\\() -> 1) v\n0",
            "E1013",
            "store_region_unnamed",
            (2, 13),
        ),
        (
            "def set_ref :: own 'a -> ref mut 'a -> unit\nfn set_ref v r = deref r = v\nlet base = 2\nlet mut x = \\() -> 1\nset_ref (\\() -> base) (ref mut x)\nx ()",
            "E1013",
            "store_region_unnamed",
            (2, 18),
        ),
        (
            "def push :: own 'a -> ref mut Vec<'a> -> unit\nfn push x v = Vec.push_mut x v\nlet base = 2\nlet mut v: Vec<(unit -> i64)> = Vec.empty()\npush (\\() -> base) (ref mut v)\nVec.len (ref v)",
            "E1013",
            "store_region_unnamed",
            (2, 15),
        ),
        (
            "let text = str 123456789\nlet borrowed = ref text\nlet mut arr = [\\() -> 1, \\() -> 2]\nParallel.for_each_chunk 1 (\\_start chunk -> Array.write 0 (\\() -> String.len borrowed) chunk) (ref mut arr)\nlet moved = text\narr[0] () * 100 + moved.length",
            "E1013",
            "parallel_callback_borrows_environment",
            (4, 27),
        ),
    ] {
        rejects_at(source, code, kind, at);
    }
}

/// A31, review round 1 (finding 9): a call of a function value keeps the other arguments' borrows
/// only where a place can hold them: a `ref mut [i64..]` or a `ref mut i64` cannot. An immutable
/// local that is bound to a lambda, a named function or a partial application is called with the
/// facts of that code. The programs are safe and main accepts them, whatever else the program
/// stores in place.
#[test]
fn a_call_of_a_function_value_stores_only_where_a_borrow_fits() {
    for source in [
        // r15_local_lambda_std_seed
        "def run :: i64 -> i64\nfn run n =\n    let mut fs = [\\() -> 0]\n    Array.set 0 (\\() -> 1) (ref mut fs)\n    let name = str n\n    let mut buf = [0]\n    let add = \\(out: ref mut [i64..]) (s: ref string) -> Array.write 0 (out[0] + String.len s) out\n    add (ref mut buf) (ref name)\n    let moved = name\n    buf[0] + String.len moved + fs[0] ()\nrun 12345",
        // r13_local_lambda_acc
        "def keep :: ref mut [(unit -> i64)..] -> unit\nfn keep arr = Array.write 0 (\\() -> 1) arr\ndef run :: i64 -> i64\nfn run n =\n    let mut fs = [\\() -> 0]\n    keep (ref mut fs)\n    let name = str n\n    let mut buf = [0]\n    let add = \\(out: ref mut [i64..]) (s: ref string) -> Array.write 0 (out[0] + String.len s) out\n    add (ref mut buf) (ref name)\n    let moved = name\n    buf[0] + String.len moved + fs[0] ()\nrun 12345",
        // r16_local_lambda_vec_seed
        "def run :: i64 -> i64\nfn run n =\n    let mut v = Vec.of_array [\\() -> 0]\n    Vec.push_mut (\\() -> 1) (ref mut v)\n    let name = str n\n    let mut buf = [0]\n    let add = \\(out: ref mut [i64..]) (s: ref string) -> Array.write 0 (out[0] + String.len s) out\n    add (ref mut buf) (ref name)\n    let moved = name\n    buf[0] + String.len moved + Vec.len (ref v)\nrun 12345",
        // r17_local_lambda_refs_seed
        "def run :: i64 -> i64\nfn run n =\n    let p = 1\n    let q = 2\n    let mut refs = [ref p]\n    Array.set 0 (ref q) (ref mut refs)\n    let name = str n\n    let mut buf = [0]\n    let add = \\(out: ref mut [i64..]) (s: ref string) -> Array.write 0 (out[0] + String.len s) out\n    add (ref mut buf) (ref name)\n    let moved = name\n    buf[0] + String.len moved + deref refs[0]\nrun 12345",
        // r01_fnvalue_int_acc
        "def add_len :: ref mut [i64..] -> ref string -> unit\nfn add_len out s = Array.write 0 (out[0] + String.len s) out\ndef add_twice :: ref mut [i64..] -> ref string -> unit\nfn add_twice out s = Array.write 0 (out[0] + 2 * String.len s) out\ndef keep :: ref mut [(unit -> i64)..] -> unit\nfn keep arr = Array.write 0 (\\() -> 1) arr\ndef run :: i64 -> i64\nfn run n =\n    let mut fs = [\\() -> 0]\n    keep (ref mut fs)\n    let name = str n\n    let mut buf = [0]\n    let f = if n > 0 then add_len else add_twice\n    f (ref mut buf) (ref name)\n    let moved = name\n    buf[0] + String.len moved + fs[0] ()\nrun 12345",
        // r03_handlers_array
        "def add_len :: ref mut [i64..] -> ref string -> unit\nfn add_len out s = Array.write 0 (out[0] + String.len s) out\ndef keep :: ref mut [(unit -> i64)..] -> unit\nfn keep arr = Array.write 0 (\\() -> 1) arr\ndef run :: i64 -> i64\nfn run n =\n    let mut fs = [\\() -> 0]\n    keep (ref mut fs)\n    let hs = [add_len, add_len]\n    let mut buf = [0]\n    { let name = str n; hs[0] (ref mut buf) (ref name); hs[1] (ref mut buf) (ref name) }\n    buf[0] + fs[0] ()\nrun 12345",
        // r18_local_lambda_scalar
        "def keep :: ref mut [(unit -> i64)..] -> unit\nfn keep arr = Array.write 0 (\\() -> 1) arr\ndef bump :: ref mut i64 -> ref string -> unit\nfn bump acc s = deref acc = deref acc + String.len s\ndef run :: i64 -> i64\nfn run n =\n    let mut fs = [\\() -> 0]\n    keep (ref mut fs)\n    let name = str n\n    let mut total = 0\n    let hs = [bump]\n    hs[0] (ref mut total) (ref name)\n    let moved = name\n    total + String.len moved + fs[0] ()\nrun 12345",
        // r12_callback_param_acc
        "def with_each :: own (ref mut i64 -> ref string -> unit) -> ref mut i64 -> ref [string] -> unit\nfn with_each f acc xs =\n    for i in 0 ..= (xs.length - 1) do\n        f acc (ref xs[i])\ndef add :: ref mut i64 -> ref string -> unit\nfn add acc s = deref acc = deref acc + String.len s\ndef keep :: ref mut [(unit -> i64)..] -> unit\nfn keep arr = Array.write 0 (\\() -> 1) arr\ndef run :: i64 -> i64\nfn run n =\n    let mut fs = [\\() -> 0]\n    keep (ref mut fs)\n    let xs = [str n, str (n + 1)]\n    let mut acc = 0\n    let f = if n > 0 then add else add\n    with_each f (ref mut acc) (ref xs)\n    let moved = xs\n    acc + moved.length + fs[0] ()\nrun 12345",
        // r14_local_lambda_acc_noseed
        "def run :: i64 -> i64\nfn run n =\n    let name = str n\n    let mut buf = [0]\n    let add = \\(out: ref mut [i64..]) (s: ref string) -> Array.write 0 (out[0] + String.len s) out\n    add (ref mut buf) (ref name)\n    let moved = name\n    buf[0] + String.len moved\nrun 12345",
        // r09_two_arrays_fnvalue
        "def copy_first :: ref mut [(unit -> i64)..] -> ref [(unit -> i64)] -> unit\nfn copy_first dst src = Array.write 0 src[0] dst\ndef run :: i64 -> i64\nfn run n =\n    let src = [\\() -> n]\n    let mut dst = [\\() -> 0]\n    let f = if n > 0 then copy_first else copy_first\n    f (ref mut dst) (ref src)\n    let moved = src\n    dst[0] () + moved[0] ()\nrun 12345",
        // r10_named_two_arrays
        "def copy_first :: ref mut [(unit -> i64)..] -> ref [(unit -> i64)] -> unit\nfn copy_first dst src = Array.write 0 src[0] dst\ndef run :: i64 -> i64\nfn run n =\n    let src = [\\() -> n]\n    let mut dst = [\\() -> 0]\n    copy_first (ref mut dst) (ref src)\n    let moved = src\n    dst[0] () + moved[0] ()\nrun 12345",
    ] {
        accepts_in_both(source);
    }
    // A function value that does store keeps the borrow, as before.
    for (source, code, kind, at) in [
        // s01_two_arrays_fnvalue_bad
        (
            "def copy_first :: ref mut [(unit -> i64)..] -> ref [(unit -> i64)] -> unit\nfn copy_first dst src = Array.write 0 src[0] dst\ndef run :: i64 -> i64\nfn run n =\n    let mut dst = [\\() -> 0]\n    let f = if n > 0 then copy_first else copy_first\n    { let text0 = str n; let text = ref text0; let src = [\\() -> String.len text]; f (ref mut dst) (ref src) }\n    let other = [str 777777, str 88888888]\n    dst[0] () + other.length * 0\nrun 123456789",
            "E1013",
            "assignment_extends_borrow",
            (7, 5),
        ),
        // s02_two_arrays_fnvalue_move
        (
            "def copy_first :: ref mut [(unit -> i64)..] -> ref [(unit -> i64)] -> unit\nfn copy_first dst src = Array.write 0 src[0] dst\ndef run :: i64 -> i64\nfn run n =\n    let name = str n\n    let nr = ref name\n    let src = [\\() -> String.len nr]\n    let mut dst = [\\() -> 0]\n    let f = if n > 0 then copy_first else copy_first\n    f (ref mut dst) (ref src)\n    let moved = name\n    dst[0] () + String.len moved\nrun 12345",
            "E1014",
            "borrow_conflict",
            (11, 17),
        ),
        // s03_named_two_arrays_move
        (
            "def copy_first :: ref mut [(unit -> i64)..] -> ref [(unit -> i64)] -> unit\nfn copy_first dst src = Array.write 0 src[0] dst\ndef run :: i64 -> i64\nfn run n =\n    let name = str n\n    let nr = ref name\n    let src = [\\() -> String.len nr]\n    let mut dst = [\\() -> 0]\n    copy_first (ref mut dst) (ref src)\n    let moved = name\n    dst[0] () + String.len moved\nrun 12345",
            "E1014",
            "borrow_conflict",
            (10, 17),
        ),
    ] {
        rejects_at(source, code, kind, at);
    }
}

/// A31, review round 1 (finding 8): the substitution of the facts of nested function values
/// makes each application of the same facts to the same arguments once per pass, so a combinator
/// that calls its function parameter several times does not multiply the work by the nesting
/// (fourteen levels took hours before; no time is asserted).
#[test]
fn nested_function_values_are_substituted_once() {
    let nested = format!("{}base{}", "p (".repeat(14), ")".repeat(14));
    let source = format!(
        "def base :: ref i64 -> ref i64 -> ref i64 -> unit\nfn base x y z = ()\ndef p :: own (ref i64 -> ref i64 -> ref i64 -> unit) -> ref i64 -> ref i64 -> ref i64 -> unit\nfn p f x y z =\n    f x y z\n    f x z y\n    f y x z\n    f y z x\n    f z x y\n    f z y x\ndef seed :: ref mut [(unit -> i64)..] -> unit\nfn seed arr = Array.write 0 (\\() -> 1) arr\ndef run :: i64 -> i64\nfn run n =\n    let a = n\n    let b = n + 1\n    let c = n + 2\n    let mut arr = [\\() -> 0]\n    seed (ref mut arr)\n    {nested} (ref a) (ref b) (ref c)\n    arr[0] () + a + b + c\nrun 1"
    );
    accepts_in_both(&source);
}

#[test]
fn gd20_exclusive_arguments_and_holders_conflict_with_kept_shared_borrows() {
    let base = "\
record Doc { prices: [i64], rev: i64 }
record Cursor { r } { doc: ref mut { r } Doc, at: i64 }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def note :: ref mut Doc -> ref mut [ref i64..] -> unit = \\doc seen -> Array.write 0 (ref doc.prices[0]) seen
def finish :: own Cursor -> unit = \\c -> c.doc.prices = []
";
    for (source, at) in [
        // Main.tz
        (
            format!("{base}let mut doc = Doc {{ prices: numbers 10, rev: 0 }}\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet c = Cursor {{ doc: ref mut doc, at: 0 }}\nnote c.doc (ref mut seen[0..])\nfinish c\nderef seen[0]"),
            (11, 8),
        ),
        // Pipe left side
        (
            format!("{base}let mut doc = Doc {{ prices: numbers 10, rev: 0 }}\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet c = Cursor {{ doc: ref mut doc, at: 0 }}\nnote c.doc (ref mut seen[0..])\nc |> finish\nderef seen[0]"),
            (11, 1),
        ),
        // Pipe right arg
        (
            "record Doc { prices: [i64], rev: i64 }\nrecord Cursor { r } { doc: ref mut { r } Doc, at: i64 }\ndef numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef note :: ref mut Doc -> ref mut [ref i64..] -> unit = \\doc seen -> Array.write 0 (ref doc.prices[0]) seen\ndef finish :: own Cursor -> i64 -> unit = \\c _n -> c.doc.prices = []\nlet mut doc = Doc { prices: numbers 10, rev: 0 }\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet c = Cursor { doc: ref mut doc, at: 0 }\nnote c.doc (ref mut seen[0..])\n1 |> finish c\nderef seen[0]".to_owned(),
            (11, 13),
        ),
        // Function value arg
        (
            format!("{base}let mut doc = Doc {{ prices: numbers 10, rev: 0 }}\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet c = Cursor {{ doc: ref mut doc, at: 0 }}\nnote c.doc (ref mut seen[0..])\nlet f = finish\nf c\nderef seen[0]"),
            (12, 3),
        ),
        // Composed function arg
        (
            format!("{base}let mut doc = Doc {{ prices: numbers 10, rev: 0 }}\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet c = Cursor {{ doc: ref mut doc, at: 0 }}\nnote c.doc (ref mut seen[0..])\n(finish >> (\\() -> ())) c\nderef seen[0]"),
            (11, 25),
        ),
        // Rebuilt record
        (
            format!("{base}let mut doc = Doc {{ prices: numbers 10, rev: 0 }}\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet c = Cursor {{ doc: ref mut doc, at: 0 }}\nnote c.doc (ref mut seen[0..])\nfinish (Cursor {{ doc: c.doc, at: 1 }})\nderef seen[0]"),
            (11, 8),
        ),
        // Tuple holding Cursor
        (
            format!("{base}def finish2 :: own (Cursor * i64) -> unit = \\pair -> match pair with | (c, _) -> finish c\nlet mut doc = Doc {{ prices: numbers 10, rev: 0 }}\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet c = Cursor {{ doc: ref mut doc, at: 0 }}\nnote c.doc (ref mut seen[0..])\nfinish2 (c, 1)\nderef seen[0]"),
            (12, 9),
        ),
        // Exclusive borrow of Cursor (`ref mut c`)
        (
            "record Doc { prices: [i64], rev: i64 }\nrecord Cursor { r } { doc: ref mut { r } Doc, at: i64 }\ndef numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef note :: ref mut Doc -> ref mut [ref i64..] -> unit = \\doc seen -> Array.write 0 (ref doc.prices[0]) seen\ndef finish :: ref mut Cursor -> unit = \\c -> c.doc.prices = []\nlet mut doc = Doc { prices: numbers 10, rev: 0 }\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet mut c = Cursor { doc: ref mut doc, at: 0 }\nnote c.doc (ref mut seen[0..])\nfinish (ref mut c)\nderef seen[0]".to_owned(),
            (11, 8),
        ),
        // `let mut r = ref mut doc` passed via `if`
        (
            "record Doc { prices: [i64], rev: i64 }\ndef numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef note :: ref mut Doc -> ref mut [ref i64..] -> unit = \\doc seen -> Array.write 0 (ref doc.prices[0]) seen\ndef wipe :: ref mut Doc -> unit = \\doc -> doc.prices = []\nlet mut doc = Doc { prices: numbers 10, rev: 0 }\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet mut r = ref mut doc\nnote r (ref mut seen[0..])\nwipe (if seen.length > 0 then r else r)\nderef seen[0]".to_owned(),
            (10, 6),
        ),
        // Self-cell borrow passed via `if`
        (
            "record Page { cell: Mutex<[unit -> i64]>, prices: [i64] }\ndef numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef zero :: unit -> i64 = \\() -> 0\ndef watch :: ref mut Page -> unit = \\page ->\n    let first = ref page.prices[0]\n    Mutex.with_lock (ref page.cell) (\\slot -> Array.write 0 (\\() -> deref first) slot)\ndef flush :: ref mut Page -> i64 = \\page ->\n    page.prices = []\n    Mutex.with_lock (ref page.cell) (\\slot -> slot[0] ())\nlet mut page = Page { cell: Mutex.create [zero], prices: numbers 10 }\nlet r = ref mut page\nwatch r\nflush (if r.prices.length > 0 then r else r)".to_owned(),
            (13, 7),
        ),
        // By-value Cursor wrapper `noted`
        (
            format!("{base}def noted {{ r }} :: own Cursor {{ r }} -> ref mut [ref {{ r }} i64..] -> Cursor {{ r }} = \\c seen -> {{ note c.doc seen; c }}\nlet mut doc = Doc {{ prices: numbers 10, rev: 0 }}\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet c = noted (Cursor {{ doc: ref mut doc, at: 0 }}) (ref mut seen[0..])\nfinish c\nderef seen[0]"),
            (11, 8),
        ),
        (
            format!("{base}def noted {{ r }} :: own Cursor {{ r }} -> ref mut [ref {{ r }} i64..] -> Cursor {{ r }} = \\c seen -> {{ note c.doc seen; c }}\nlet mut doc = Doc {{ prices: numbers 10, rev: 0 }}\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet c = noted (Cursor {{ doc: ref mut doc, at: 0 }}) (ref mut seen[0..])\nc.doc.prices = []\nderef seen[0]"),
            (11, 1),
        ),
    ] {
        for edition in [Edition::E2027, Edition::E2028] {
            let error = analyze_with_edition(&source, edition).expect_err(&source);
            assert_eq!(
                (error.code, error.kind),
                ("E1014", Some("borrow_conflict")),
                "edition {edition}\n{source}\n{}",
                error.message
            );
            assert_eq!(
                position(&source, error.span.start),
                at,
                "edition {edition}\n{source}\n{}",
                error.message
            );
        }
    }
    for source in [
        "record Doc { prices: [i64], rev: i64 }\nrecord Cursor { r } { doc: ref mut { r } Doc, at: i64 }\ndef numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef note :: ref mut Doc -> ref mut [ref i64..] -> unit = \\doc seen -> Array.write 0 (ref doc.prices[0]) seen\ndef finish :: own Cursor -> i64 = \\c -> { c.doc.prices = []; c.at }\nlet mut doc = Doc { prices: numbers 10, rev: 0 }\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet c = Cursor { doc: ref mut doc, at: 0 }\nnote c.doc (ref mut seen[0..])\nfinish c",
        "record Doc { prices: [i64], rev: i64 }\nrecord Cursor { r } { doc: ref mut { r } Doc, at: i64 }\ndef numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef note :: ref mut Doc -> ref mut [ref i64..] -> unit = \\doc seen -> Array.write 0 (ref doc.prices[0]) seen\ndef noted { r } :: own Cursor { r } -> ref mut [ref { r } i64..] -> Cursor { r } = \\c seen -> { note c.doc seen; c }\nlet mut doc = Doc { prices: numbers 10, rev: 0 }\nlet zero = 0i64\nlet mut seen = [ref zero]\nlet c = noted (Cursor { doc: ref mut doc, at: 0 }) (ref mut seen[0..])\nlet at = c.at\nderef seen[0] + at",
        "record Page { cell: Mutex<[unit -> i64]>, prices: [i64] }\ndef numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)\ndef zero :: unit -> i64 = \\() -> 0\ndef watch :: ref mut Page -> unit = \\page ->\n    let first = ref page.prices[0]\n    Mutex.with_lock (ref page.cell) (\\slot -> Array.write 0 (\\() -> deref first) slot)\ndef watched :: ref mut Page -> ref mut Page = \\page -> { watch page; page }\nlet mut page = Page { cell: Mutex.create [zero], prices: numbers 10 }\nlet _ = watched (ref mut page)\nMutex.with_lock (ref page.cell) (\\slot -> slot[0] ())",
    ] {
        for edition in [Edition::E2027, Edition::E2028] {
            let module = analyze_with_edition(source, edition).unwrap_or_else(|error| {
                panic!(
                    "edition {edition}\n{source}\n{}: {}",
                    error.code, error.message
                )
            });
            let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
            );
        }
    }
    // `m[1..] += ref m[..^1]` must still emit only a single E1014.
    let overlap_src = "def main :: unit -> i32 = \\() ->\n    let mut raw = [0, 10, 20, 30, 40]\n    let mut m = Tensor.borrow_mut [5] (ref mut raw)\n    m[1..] += ref m[..^1]\n    0i32\n";
    let dir = std::env::temp_dir().join(format!("tsuzuri-gd20-overlap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Main.tz");
    std::fs::write(&file, overlap_src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["check", file.to_str().unwrap()])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        stderr.matches("error[E1014]").count(),
        1,
        "expected exactly 1 E1014, got:\n{stderr}"
    );
}

#[test]
fn gd23_lender_parameter_rejects_outer_local_storage() {
    let main_tz = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def put :: ref i64 -> ref mut [ref i64..] -> unit = \\price out -> Array.write 0 price out

def open_page :: ref mut [ref i64..] -> (ref i64 -> ref mut [ref i64..] -> unit) -> unit = \\out use ->
    let page = numbers 10
    use (ref page[0]) out

def first :: (ref mut [ref i64..] -> (ref i64 -> ref mut [ref i64..] -> unit) -> unit) -> i64 = \\each ->
    let zero = 0i64
    let mut seen = [ref zero]
    each (ref mut seen[0..]) put
    let other = numbers 900
    deref seen[0] + 0 * other[0]

def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{first open_page}\"
    0
";
    let main_lambda = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def put :: ref i64 -> ref mut [ref i64..] -> unit = \\price out -> Array.write 0 price out

def first :: (ref mut [ref i64..] -> (ref i64 -> ref mut [ref i64..] -> unit) -> unit) -> i64 = \\each ->
    let zero = 0i64
    let mut seen = [ref zero]
    each (ref mut seen[0..]) put
    let other = numbers 900
    deref seen[0] + 0 * other[0]

def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{first (\\out use -> { let page = numbers 10; use (ref page[0]) out })}\"
    0
";
    let collect_each_page = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def each_page :: (ref i64 -> unit) -> i64 -> unit = \\use first -> { let page = numbers first; use (ref page[0]) }

def collect :: ((ref i64 -> unit) -> i64 -> unit) -> i64 = \\each ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    each (\\price -> keep rseen price) 10
    let other = numbers 900
    Mutex.with_lock rseen (\\slot -> slot[0] ()) + 0 * other[0]

def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{collect each_page}\"
    0
";
    let collect_same = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def same :: own (ref i64 -> unit) -> (ref i64 -> unit) = \\f -> f

def each_page :: (ref i64 -> unit) -> i64 -> unit = \\use first -> { let page = numbers first; use (ref page[0]) }

def collect :: ((ref i64 -> unit) -> i64 -> unit) -> i64 = \\each ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    each (same (\\price -> keep rseen price)) 10
    let other = numbers 900
    Mutex.with_lock rseen (\\slot -> slot[0] ()) + 0 * other[0]

def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{collect each_page}\"
    0
";
    let collect_locked = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def locked :: ref Mutex<[i64]> -> (ref mut [i64] -> unit) -> unit = \\prices use -> Mutex.with_lock prices use

def collect :: (ref Mutex<[i64]> -> (ref mut [i64] -> unit) -> unit) -> i64 = \\edit ->
    let prices = Mutex.create (numbers 10)
    let seen = Mutex.create [zero]
    let rseen = ref seen
    edit (ref prices) (\\all -> keep rseen (ref all[0]))
    edit (ref prices) (\\all -> deref all = [])
    let other = numbers 900
    Mutex.with_lock rseen (\\slot -> slot[0] ()) + 0 * other[0]

def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{collect locked}\"
    0
";
    let collect_lend_first = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def lend_first :: ref mut [i64] -> (ref i64 -> unit) -> unit = \\all use -> { use (ref all[0]); deref all = [] }

def collect :: (ref mut [i64] -> (ref i64 -> unit) -> unit) -> i64 = \\lend ->
    let mut prices = numbers 10
    let seen = Mutex.create [zero]
    let rseen = ref seen
    lend (ref mut prices) (\\price -> keep rseen price)
    let other = numbers 900
    Mutex.with_lock rseen (\\slot -> slot[0] ()) + 0 * other[0]

def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{collect lend_first}\"
    0
";
    for (source, at, expected_kind) in [
        (main_tz, (17, 20), "store_local_borrow_through_reference"),
        (
            main_lambda,
            (13, 20),
            "store_local_borrow_through_reference",
        ),
        (
            collect_each_page,
            (18, 20),
            "store_local_borrow_through_reference",
        ),
        (
            collect_same,
            (20, 20),
            "store_local_borrow_through_reference",
        ),
        (
            collect_locked,
            (20, 20),
            "store_local_borrow_through_reference",
        ),
        (
            collect_lend_first,
            (19, 20),
            "store_local_borrow_through_reference",
        ),
    ] {
        for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
            let error = analyze_with_edition(source, edition).expect_err(source);
            assert_eq!(
                (error.code, error.kind),
                ("E1013", Some(expected_kind)),
                "edition {edition}\n{source}\n{}",
                error.message
            );
            assert_eq!(
                position(source, error.span.start),
                at,
                "edition {edition}\n{source}\n{}",
                error.message
            );
        }
    }
    let ok_caller = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def put :: ref i64 -> ref mut [ref i64..] -> unit = \\price out -> Array.write 0 price out
def lend :: ref i64 -> ref mut [ref i64..] -> (ref i64 -> ref mut [ref i64..] -> unit) -> unit = \\price out use -> use price out
def first :: (ref i64 -> ref mut [ref i64..] -> (ref i64 -> ref mut [ref i64..] -> unit) -> unit) -> i64 = \\each ->
    let page = numbers 10
    let zero = 0i64
    let mut seen = [ref zero]
    each (ref page[0]) (ref mut seen[0..]) put
    let other = numbers 900
    deref seen[0] + 0 * other[0]
def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{first lend}\"
    0
";
    let ok_same_body = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def put :: ref i64 -> ref mut [ref i64..] -> unit = \\price out -> Array.write 0 price out
def fill :: (ref i64 -> ref mut [ref i64..] -> unit) -> i64 = \\use ->
    let page = numbers 10
    let zero = 0i64
    let mut mine = [ref zero]
    use (ref page[0]) (ref mut mine[0..])
    deref mine[0]
def go :: ((ref i64 -> ref mut [ref i64..] -> unit) -> i64) -> i64 = \\f -> f put
def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{go fill}\"
    0
";
    let ok_total = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def each_page :: (ref i64 -> unit) -> i64 -> unit = \\use first -> { let page = numbers first; use (ref page[0]) }
def total :: ((ref i64 -> unit) -> i64 -> unit) -> i64 = \\each ->
    let sum = Mutex.create [0i64]
    let rsum = ref sum
    each (\\price -> Mutex.with_lock rsum (\\slot -> Array.write 0 (slot[0] + deref price) slot)) 10
    Mutex.with_lock rsum (\\slot -> slot[0])
def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{total each_page}\"
    0
";
    let ok_total_same = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def same :: own (ref i64 -> unit) -> (ref i64 -> unit) = \\f -> f
def each_page :: (ref i64 -> unit) -> i64 -> unit = \\use first -> { let page = numbers first; use (ref page[0]) }
def total :: ((ref i64 -> unit) -> i64 -> unit) -> i64 = \\each ->
    let sum = Mutex.create [0i64]
    let rsum = ref sum
    each (same (\\price -> Mutex.with_lock rsum (\\slot -> Array.write 0 (slot[0] + deref price) slot))) 10
    Mutex.with_lock rsum (\\slot -> slot[0])
def main :: unit -> i32 = \\() ->
    do! IO.puts $\"{total each_page}\"
    0
";
    for source in [ok_caller, ok_same_body, ok_total, ok_total_same] {
        for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
            let module = analyze_with_edition(source, edition).unwrap_or_else(|error| {
                panic!(
                    "edition {edition}\n{source}\n{}: {}",
                    error.code, error.message
                )
            });
            let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
            );
        }
    }
}

#[test]
fn gd24_function_value_handing_out_writer_counts_as_sink() {
    let main_tz = "\
record Log { with_writer: ((ref i64 -> unit) -> unit) -> unit }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def log_of :: ref Mutex<[unit -> i64]> -> Log = \\seen -> Log { with_writer: \\use -> use (\\price -> keep seen price) }

def main :: unit -> i32 = \\() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let seen = Mutex.create [zero]
    let log = log_of (ref seen)
    log.with_writer (\\write -> write first)
    prices = []
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let with_unused = format!(
        "def unused :: ref Mutex<[unit -> i64]> -> ref i64 -> Log = \\seen price -> Log {{ with_writer: \\_use -> keep seen price }}\n{main_tz}"
    );
    let partial_use = "\
record Log { with_writer: ((ref i64 -> unit) -> unit) -> unit }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def log_of :: ref Mutex<[unit -> i64]> -> Log = \\seen -> Log { with_writer: \\use -> use (keep seen) }

def main :: unit -> i32 = \\() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let seen = Mutex.create [zero]
    let log = log_of (ref seen)
    log.with_writer (\\write -> write first)
    prices = []
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let indirect_writer = "\
record Log { with_writer: ((ref i64 -> unit) -> unit) -> unit }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def writer :: ref Mutex<[unit -> i64]> -> (ref i64 -> unit) = \\seen -> (\\price -> keep seen price)

def log_of :: ref Mutex<[unit -> i64]> -> Log = \\seen -> Log { with_writer: \\use -> { let w = writer seen; use w } }

def main :: unit -> i32 = \\() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let seen = Mutex.create [zero]
    let log = log_of (ref seen)
    log.with_writer (\\write -> write first)
    prices = []
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    for (source, at) in [
        (main_tz, (18, 5)),
        (with_unused.as_str(), (19, 5)),
        (partial_use, (18, 5)),
        (indirect_writer, (20, 5)),
    ] {
        for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
            let error = analyze_with_edition(source, edition).expect_err(source);
            assert_eq!(
                (error.code, error.kind),
                ("E1014", Some("borrow_conflict")),
                "edition {edition}\n{source}\n{}",
                error.message
            );
            assert_eq!(
                position(source, error.span.start),
                at,
                "edition {edition}\n{source}\n{}",
                error.message
            );
        }
    }
    let ok_immutable = "\
record Log { with_writer: ((ref i64 -> unit) -> unit) -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def zero :: unit -> i64 = \\() -> 0
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)
def log_of :: ref Mutex<[unit -> i64]> -> Log = \\seen -> Log { with_writer: \\use -> use (\\price -> keep seen price) }
def main :: unit -> i32 = \\() ->
    let prices = numbers 10
    let first = ref prices[0]
    let seen = Mutex.create [zero]
    let log = log_of (ref seen)
    log.with_writer (\\write -> write first)
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let ok_sum = "\
record Log { with_writer: ((ref i64 -> unit) -> unit) -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def add :: ref Mutex<[i64]> -> ref i64 -> unit = \\sum price ->
    Mutex.with_lock sum (\\slot -> Array.write 0 (slot[0] + deref price) slot)
def log_of :: ref Mutex<[i64]> -> Log = \\sum -> Log { with_writer: \\use -> use (\\price -> add sum price) }
def main :: unit -> i32 = \\() ->
    let mut prices = numbers 7
    let first = ref prices[0]
    let sum = Mutex.create [0i64]
    let log = log_of (ref sum)
    log.with_writer (\\write -> write first)
    prices = []
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref sum) (\\slot -> slot[0])} {other.length}\"
    0
";
    let ok_view = "\
record Slots { hooks: Mutex<[unit -> i64]>, names: [i64] }
record View { each: (ref i64 -> unit) -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def zero :: unit -> i64 = \\() -> 0
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)
def view :: ref Slots -> View = \\slots -> View { each: \\use -> use (ref slots.names[0]) }
def main :: unit -> i32 = \\() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let base = numbers 7
    let slots = Slots { hooks: Mutex.create [zero], names: numbers 1 }
    keep (ref slots.hooks) (ref base[0])
    let v = view (ref slots)
    v.each (\\name -> { let _sum = deref name + deref first; () })
    prices = []
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref slots.hooks) (\\hooks -> hooks[0] ())} {other.length}\"
    0
";
    for source in [ok_immutable, ok_sum, ok_view] {
        for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
            let module = analyze_with_edition(source, edition).unwrap_or_else(|error| {
                panic!(
                    "edition {edition}\n{source}\n{}: {}",
                    error.code, error.message
                )
            });
            let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
            );
        }
    }
}

#[test]
fn gd21_callback_store_through_local_wrapper_keeps_borrow() {
    let main_tz = "\
record Sink { r } { slots: ref mut { r } [ref i64..], used: i64 }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def with_sink :: ref mut [ref i64..] -> (ref mut Sink -> unit) -> unit = \\slots fill ->
    let mut sink = Sink { slots: slots, used: 0 }
    fill (ref mut sink)

def main :: unit -> i32 = \\() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let zero = 0i64
    let mut seen = [ref zero]
    with_sink (ref mut seen[0..]) (\\sink -> Array.write 0 first sink.slots)
    prices = []
    let other = numbers 900
    do! IO.puts $\"{deref seen[0]} {other.length}\"
    0
";
    let partial_fill = "\
record Sink { r } { slots: ref mut { r } [ref i64..], used: i64 }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def fill :: ref i64 -> ref mut Sink -> unit = \\price sink -> Array.write 0 price sink.slots

def with_sink :: ref mut [ref i64..] -> (ref mut Sink -> unit) -> unit = \\slots cb ->
    let mut sink = Sink { slots: slots, used: 0 }
    cb (ref mut sink)

def main :: unit -> i32 = \\() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let zero = 0i64
    let mut seen = [ref zero]
    with_sink (ref mut seen[0..]) (fill first)
    prices = []
    let other = numbers 900
    do! IO.puts $\"{deref seen[0]} {other.length}\"
    0
";
    let by_value_sink = "\
record Sink { r } { slots: ref mut { r } [ref i64..], used: i64 }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def with_sink :: own Sink -> (ref mut Sink -> unit) -> unit = \\given fill ->
    let mut sink = given
    fill (ref mut sink)

def main :: unit -> i32 = \\() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let zero = 0i64
    let mut seen = [ref zero]
    with_sink (Sink { slots: ref mut seen[0..], used: 0 }) (\\sink -> Array.write 0 first sink.slots)
    prices = []
    let other = numbers 900
    do! IO.puts $\"{deref seen[0]} {other.length}\"
    0
";
    let relay = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def relay :: own (ref i64 -> unit) -> (ref (ref i64 -> unit) -> unit) -> unit = \\k g -> g (ref k)

def main :: unit -> i32 = \\() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let seen = Mutex.create [zero]
    let rseen = ref seen
    relay (\\price -> keep rseen price) (\\k -> (deref k) first)
    prices = []
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let with_cell = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def with_cell :: own Arc<Mutex<[unit -> i64]>> -> (ref Arc<Mutex<[unit -> i64]>> -> unit) -> unit = \\cell use -> use (ref cell)

def main :: unit -> i32 = \\() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let seen = Arc.new (Mutex.create [zero])
    with_cell (Arc.share (ref seen)) (\\cell -> keep (Arc.get cell) first)
    prices = []
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (Arc.get (ref seen)) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let source_each = "\
record Source { each: (ref i64 -> unit) -> i64 -> unit }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def feed :: ref i64 -> (ref i64 -> unit) -> i64 -> unit = \\price use _times -> use price

def main :: unit -> i32 = \\() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let store = \\(price: ref i64) -> keep rseen price
    let source = Source { each: feed first }
    source.each store 1
    prices = []
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    for (source, at) in [
        (main_tz, (15, 5)),
        (partial_fill, (17, 5)),
        (by_value_sink, (15, 5)),
        (relay, (16, 5)),
        (with_cell, (15, 5)),
        (source_each, (20, 5)),
    ] {
        for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
            let error = analyze_with_edition(source, edition).expect_err(source);
            assert_eq!(
                (error.code, error.kind),
                ("E1014", Some("borrow_conflict")),
                "edition {edition}\n{source}\n{}",
                error.message
            );
            assert_eq!(
                position(source, error.span.start),
                at,
                "edition {edition}\n{source}\n{}",
                error.message
            );
        }
    }
    let ok_sink = "\
record Sink { r } { slots: ref mut { r } [ref i64..], used: i64 }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def with_sink :: ref mut [ref i64..] -> (ref mut Sink -> unit) -> unit = \\slots fill ->
    let mut sink = Sink { slots: slots, used: 0 }
    fill (ref mut sink)
def main :: unit -> i32 = \\() ->
    let prices = numbers 10
    let first = ref prices[0]
    let zero = 0i64
    let mut seen = [ref zero]
    with_sink (ref mut seen[0..]) (\\sink -> Array.write 0 first sink.slots)
    let other = numbers 900
    do! IO.puts $\"{deref seen[0]} {other.length}\"
    0
";
    let ok_source_each = "\
record Source { each: (ref i64 -> unit) -> i64 -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def zero :: unit -> i64 = \\() -> 0
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)
def feed :: ref i64 -> (ref i64 -> unit) -> i64 -> unit = \\price use _times -> use price
def main :: unit -> i32 = \\() ->
    let prices = numbers 10
    let first = ref prices[0]
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let store = \\(price: ref i64) -> keep rseen price
    let source = Source { each: feed first }
    source.each store 1
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    for source in [ok_sink, ok_source_each] {
        for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
            let module = analyze_with_edition(source, edition).unwrap_or_else(|error| {
                panic!(
                    "edition {edition}\n{source}\n{}: {}",
                    error.code, error.message
                )
            });
            let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
            );
        }
    }
}

#[test]
fn gd22_unseen_function_values_and_bound_calls_reject_escaping_borrows() {
    let a_main = "\
record Host { with_page: (ref i64 -> unit) -> unit }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def host :: i64 -> Host = \\first -> Host { with_page: \\use -> { let page = numbers first; use (ref page[0]) } }

def main :: unit -> i32 = \\() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let h = host 10
    h.with_page (\\price -> keep rseen price)
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let a_record_cb = "\
record Callback { run: ref i64 -> unit }
record Host { with_page: Callback -> unit }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def host :: i64 -> Host = \\first -> Host { with_page: \\callback -> { let page = numbers first; callback.run (ref page[0]) } }

def main :: unit -> i32 = \\() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let h = host 10
    h.with_page (Callback { run: \\price -> keep rseen price })
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let a_lock = "\
record Store { edit: (ref mut [i64] -> unit) -> unit }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def store :: ref Mutex<[i64]> -> Store = \\prices -> Store { edit: \\use -> Mutex.with_lock prices use }

def main :: unit -> i32 = \\() ->
    let prices = Mutex.create (numbers 10)
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let s = store (ref prices)
    s.edit (\\all -> keep rseen (ref all[0]))
    s.edit (\\all -> deref all = [])
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let b_main = "\
record Desk { open_day: ((ref i64 -> unit) -> unit) -> unit }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def desk :: ref Mutex<[unit -> i64]> -> Desk = \\seen -> Desk { open_day: \\work -> work (\\price -> keep seen price) }

def main :: unit -> i32 = \\() ->
    let seen = Mutex.create [zero]
    let d = desk (ref seen)
    d.open_day (\\later -> { let page = numbers 10; later (ref page[0]) })
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let b_lock = "\
record Desk { open_day: ((ref i64 -> unit) -> unit) -> unit }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def desk :: ref Mutex<[unit -> i64]> -> Desk = \\seen -> Desk { open_day: \\work -> work (\\price -> keep seen price) }

def main :: unit -> i32 = \\() ->
    let prices = Mutex.create (numbers 10)
    let rprices = ref prices
    let seen = Mutex.create [zero]
    let d = desk (ref seen)
    d.open_day (\\later -> Mutex.with_lock rprices (\\all -> later (ref all[0])))
    Mutex.with_lock rprices (\\all -> deref all = [])
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let b_partial = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def open_day :: ref Mutex<[unit -> i64]> -> ((ref i64 -> unit) -> unit) -> unit = \\seen work -> work (\\price -> keep seen price)
def work_day :: i64 -> (ref i64 -> unit) -> unit = \\first later -> { let page = numbers first; later (ref page[0]) }

def main :: unit -> i32 = \\() ->
    let seen = Mutex.create [zero]
    open_day (ref seen) (work_day 10)
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let c_main = "\
record Job { go: unit -> unit }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def later :: own (ref i64 -> unit) -> Job = \\use -> Job { go: \\() -> { let page = numbers 10; use (ref page[0]) } }

def main :: unit -> i32 = \\() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let job = later (\\price -> keep rseen price)
    job.go ()
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let c_feed = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def hold :: ref Mutex<[unit -> i64]> -> ref [i64] -> unit = \\seen prices ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> prices[0]) slot)

def feed :: ([i64] -> unit) -> i64 -> unit = \\use first -> use (numbers first)

def main :: unit -> i32 = \\() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    feed (hold rseen) 10
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock rseen (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let c_last = "\
record Job { go: unit -> i64 }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def zero :: unit -> i64 = \\() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)

def last :: ((ref i64 -> unit) -> unit) -> i64 = \\each ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    each (\\price -> keep rseen price)
    let other = numbers 900
    Mutex.with_lock rseen (\\slot -> slot[0] ()) + 0 * other[0]

def later :: own ((ref i64 -> unit) -> unit) -> Job = \\each -> Job { go: \\() -> last each }

def main :: unit -> i32 = \\() ->
    let job = later (\\use -> { let page = numbers 10; use (ref page[0]) })
    do! IO.puts $\"{job.go ()}\"
    0
";
    let mut_open_it = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def put :: ref i64 -> ref mut [ref i64..] -> unit = \\price out -> Array.write 0 price out
def open_page :: ref mut [ref i64..] -> (ref i64 -> ref mut [ref i64..] -> unit) -> unit = \\out use ->
    let page = numbers 10
    use (ref page[0]) out

def main :: unit -> i32 = \\() ->
    let zero = 0i64
    let mut seen = [ref zero]
    let store = put
    let mut open_it = open_page
    open_it (ref mut seen[0..]) store
    let other = numbers 900
    do! IO.puts $\"{deref seen[0]} {other.length}\"
    0
";
    let runner_src = "\
record Runner { run: (ref i64 -> ref mut [ref i64..] -> unit) -> ref mut [ref i64..] -> ((ref i64 -> ref mut [ref i64..] -> unit) -> ref mut [ref i64..] -> unit) -> unit }

def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)

def put :: ref i64 -> ref mut [ref i64..] -> unit = \\price out -> Array.write 0 price out

def runner :: unit -> Runner = \\() -> Runner { run: \\use out lend -> lend use out }

def main :: unit -> i32 = \\() ->
    let zero = 0i64
    let mut seen = [ref zero]
    let r = runner ()
    r.run put (ref mut seen[0..]) (\\use out -> { let page = numbers 10; use (ref page[0]) out })
    let other = numbers 900
    do! IO.puts $\"{deref seen[0]} {other.length}\"
    0
";
    for (source, expected_kind, at, editions) in [
        (
            a_main,
            "store_local_borrow_through_reference",
            (16, 5),
            &[Edition::E2026, Edition::E2027, Edition::E2028][..],
        ),
        (
            a_record_cb,
            "store_local_borrow_through_reference",
            (17, 5),
            &[Edition::E2026, Edition::E2027, Edition::E2028][..],
        ),
        (
            a_lock,
            "mutex_result_retains_borrow",
            (17, 5),
            &[Edition::E2026, Edition::E2027, Edition::E2028][..],
        ),
        (
            b_main,
            "store_local_borrow_through_reference",
            (15, 5),
            &[Edition::E2026, Edition::E2027, Edition::E2028][..],
        ),
        (
            b_lock,
            "mutex_result_retains_borrow",
            (17, 5),
            &[Edition::E2026, Edition::E2027, Edition::E2028][..],
        ),
        (
            b_partial,
            "store_local_borrow_through_reference",
            (13, 5),
            &[Edition::E2026, Edition::E2027, Edition::E2028][..],
        ),
        (
            c_main,
            "store_local_borrow_through_reference",
            (15, 15),
            &[Edition::E2026, Edition::E2027, Edition::E2028][..],
        ),
        (
            c_feed,
            "store_local_borrow_through_reference",
            (13, 10),
            &[Edition::E2027, Edition::E2028][..],
        ),
        (
            c_last,
            "store_local_borrow_through_reference",
            (20, 15),
            &[Edition::E2026, Edition::E2027, Edition::E2028][..],
        ),
        (
            mut_open_it,
            "store_local_borrow_through_reference",
            (13, 5),
            &[Edition::E2026, Edition::E2027, Edition::E2028][..],
        ),
        (
            runner_src,
            "store_local_borrow_through_reference",
            (13, 5),
            &[Edition::E2026, Edition::E2027, Edition::E2028][..],
        ),
    ] {
        for &edition in editions {
            let error = analyze_with_edition(source, edition).expect_err(source);
            assert_eq!(
                (error.code, error.kind),
                ("E1013", Some(expected_kind)),
                "edition {edition}\n{source}\n{}",
                error.message
            );
            assert_eq!(
                position(source, error.span.start),
                at,
                "edition {edition}\n{source}\n{}",
                error.message
            );
        }
    }
    let ok_sum = "\
record Host { with_page: (ref i64 -> unit) -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def host :: i64 -> Host = \\first -> Host { with_page: \\use -> { let page = numbers first; use (ref page[0]) } }
def main :: unit -> i32 = \\() ->
    let sum = Mutex.create [0i64]
    let rsum = ref sum
    let h = host 10
    h.with_page (\\price -> Mutex.with_lock rsum (\\slot -> Array.write 0 (slot[0] + deref price) slot))
    do! IO.puts $\"{Mutex.with_lock rsum (\\slot -> slot[0])}\"
    0
";
    let ok_rows = "\
record Rows { each: (ref i64 -> unit) -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def zero :: unit -> i64 = \\() -> 0
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)
def rows_of :: ref [i64] -> Rows = \\prices -> Rows { each: \\use -> use (ref prices[0]) }
def main :: unit -> i32 = \\() ->
    let prices = numbers 10
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let rows = rows_of (ref prices)
    rows.each (\\price -> keep rseen price)
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let ok_job = "\
record Job { go: unit -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def later :: own (ref i64 -> unit) -> Job = \\use -> Job { go: \\() -> { let page = numbers 10; use (ref page[0]) } }
def main :: unit -> i32 = \\() ->
    let sum = Mutex.create [0i64]
    let rsum = ref sum
    let job = later (\\price -> Mutex.with_lock rsum (\\slot -> Array.write 0 (slot[0] + deref price) slot))
    job.go ()
    job.go ()
    do! IO.puts $\"{Mutex.with_lock rsum (\\slot -> slot[0])}\"
    0
";
    let ok_work_day = "\
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def zero :: unit -> i64 = \\() -> 0
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)
def note :: ref Mutex<[unit -> i64]> -> ref [i64] -> unit = \\seen prices -> { let use = \\(price: ref i64) -> keep seen price; use (ref prices[0]) }
def work_day :: i64 -> (ref i64 -> unit) -> unit = \\first later -> { let page = numbers first; later (ref page[0]) }
def total :: ((ref i64 -> unit) -> unit) -> i64 = \\each ->
    let sum = Mutex.create [0i64]
    let rsum = ref sum
    each (\\price -> Mutex.with_lock rsum (\\slot -> Array.write 0 (slot[0] + deref price) slot))
    Mutex.with_lock rsum (\\slot -> slot[0])
def main :: unit -> i32 = \\() ->
    let prices = numbers 5
    let seen = Mutex.create [zero]
    note (ref seen) (ref prices)
    do! IO.puts $\"{total (work_day 10)} {Mutex.with_lock (ref seen) (\\slot -> slot[0] ())}\"
    0
";
    for source in [ok_sum, ok_rows, ok_job, ok_work_day] {
        for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
            let module = analyze_with_edition(source, edition).unwrap_or_else(|error| {
                panic!(
                    "edition {edition}\n{source}\n{}: {}",
                    error.code, error.message
                )
            });
            let ir = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
            );
        }
    }

    // PR #378 review: callback and writable destination bundled in one aggregate argument.
    let sibling_dest = "\
record Args { r } { put: ref i64 -> ref mut { r } [ref i64..] -> unit, out: ref mut { r } [ref i64..] }
record Host { run: Args -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def host :: i64 -> Host = \\first -> Host { run: \\args -> { let page = numbers first; args.put (ref page[0]) args.out } }
def main :: unit -> i32 = \\() ->
    let zero = 0i64
    let mut seen = [ref zero]
    let h = host 10
    h.run (Args { put: Array.write 0, out: ref mut seen[0..] })
    let other = numbers 900
    do! IO.puts $\"{deref seen[0]} {other.length}\"
    0
";
    let err = analyze_with_edition(sibling_dest, Edition::E2028).expect_err(sibling_dest);
    assert_eq!(err.code, "E1013", "{}: {}", err.code, err.message);

    // PR #378 review: nested unseen calls (depth 2 and 3) and wrapper nesting (6 and 7).
    let deep_unseen_2 = "\
record H { f: (ref i64 -> unit) -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def zero :: unit -> i64 = \\() -> 0
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)
def make_h :: i64 -> H = \\first -> H { f: \\cb -> { let page = numbers first; cb (ref page[0]) } }
def main :: unit -> i32 = \\() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let h1 = make_h 10
    let h2 = make_h 20
    h1.f (\\p1 -> h2.f (\\p2 -> keep rseen p1))
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let err = analyze_with_edition(deep_unseen_2, Edition::E2028).expect_err(deep_unseen_2);
    assert_eq!(err.code, "E1013", "{}: {}", err.code, err.message);

    let deep_unseen_3 = "\
record H { f: (ref i64 -> unit) -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def zero :: unit -> i64 = \\() -> 0
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)
def make_h :: i64 -> H = \\first -> H { f: \\cb -> { let page = numbers first; cb (ref page[0]) } }
def main :: unit -> i32 = \\() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let h1 = make_h 10
    let h2 = make_h 20
    let h3 = make_h 30
    h1.f (\\p1 -> h2.f (\\p2 -> h3.f (\\p3 -> keep rseen p3)))
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let err = analyze_with_edition(deep_unseen_3, Edition::E2028).expect_err(deep_unseen_3);
    assert_eq!(err.code, "E1013", "{}: {}", err.code, err.message);

    let deep_wrap_6 = "\
record W1 { w: (ref i64 -> unit) }
record W2 { w: W1 }
record W3 { w: W2 }
record W4 { w: W3 }
record W5 { w: W4 }
record W6 { w: W5 }
record Host { run: W6 -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def zero :: unit -> i64 = \\() -> 0
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)
def make_host :: i64 -> Host = \\first -> Host { run: \\x -> { let page = numbers first; x.w.w.w.w.w.w (ref page[0]) } }
def main :: unit -> i32 = \\() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let h = make_host 10
    h.run (W6 { w: W5 { w: W4 { w: W3 { w: W2 { w: W1 { w: \\price -> keep rseen price } } } } } })
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let err = analyze_with_edition(deep_wrap_6, Edition::E2028).expect_err(deep_wrap_6);
    assert_eq!(err.code, "E1013", "{}: {}", err.code, err.message);

    let deep_wrap_7 = "\
record W1 { w: (ref i64 -> unit) }
record W2 { w: W1 }
record W3 { w: W2 }
record W4 { w: W3 }
record W5 { w: W4 }
record W6 { w: W5 }
record W7 { w: W6 }
record Host { run: W7 -> unit }
def numbers :: i64 -> [i64] = \\first -> Array.init 20 (\\i -> first + i)
def zero :: unit -> i64 = \\() -> 0
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \\seen price ->
    Mutex.with_lock seen (\\slot -> Array.write 0 (\\() -> deref price) slot)
def make_host :: i64 -> Host = \\first -> Host { run: \\x -> { let page = numbers first; x.w.w.w.w.w.w.w (ref page[0]) } }
def main :: unit -> i32 = \\() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let h = make_host 10
    h.run (W7 { w: W6 { w: W5 { w: W4 { w: W3 { w: W2 { w: W1 { w: \\price -> keep rseen price } } } } } } })
    let other = numbers 900
    do! IO.puts $\"{Mutex.with_lock (ref seen) (\\slot -> slot[0] ())} {other.length}\"
    0
";
    let err = analyze_with_edition(deep_wrap_7, Edition::E2028).expect_err(deep_wrap_7);
    assert_eq!(err.code, "E1013", "{}: {}", err.code, err.message);
}
