//! D18: `Bytes.load_u{16,32,64}_{le,be}` and `Bytes.store_*` read and write one unaligned word of a byte array.
//! The bytes are the last argument (a shared borrow for a load, an exclusive slice for a store), and each call is
//! one bounds check and one access. tests/features.mjs (`bytes`) runs them natively and on WebAssembly.
//! C16: `Bytes.push_*` append one word to a `Vec<ubyte>`, the last argument; tests/features.mjs (`vec_extend_words`)
//! runs them too.
//! D25: `Bytes.find`, `find_byte_from`, `find_byte2`, `find_byte3`, `rfind_byte`, `find_slice` and `rfind_slice`
//! search the bytes, the last argument, without a bounds check, a trap or an allocation; tests/fixtures/bytes_search
//! compares them with references here and in tests/features.mjs (`bytes_search`).

use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::{analyze, llvm};

const SEARCHES: [&str; 7] = [
    "find",
    "find_from",
    "find_byte2",
    "find_byte3",
    "rfind",
    "find_sub",
    "rfind_sub",
];

const WORDS: [(&str, &str); 6] = [
    ("u16_le", "i16u"),
    ("u16_be", "i16u"),
    ("u32_le", "i32u"),
    ("u32_be", "i32u"),
    ("u64_le", "i64u"),
    ("u64_be", "i64u"),
];

/// Every load and store takes the position first and the bytes last: a whole array, a slice, a fixed-length array or
/// the whole exclusive slice of `ref mut`, also in a pipeline. The arguments before the bytes may read them. A load
/// is pure and every word satisfies `@no_alloc`, `@no_copy` and `@terminates`.
#[test]
fn words_take_the_bytes_last() {
    for (name, word) in WORDS {
        let source = format!(
            "let mut xs: [ubyte] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]\n\
             let a = Bytes.load_{name} 1 (ref xs)\n\
             let b = Bytes.load_{name} 0 (ref xs[2..])\n\
             let c = ref xs |> Bytes.load_{name} 2\n\
             Bytes.store_{name} 0 a (ref mut xs)\n\
             Bytes.store_{name} 1 (Bytes.load_{name} 0 (ref xs)) (ref mut xs[1..])\n\
             ref mut xs |> Bytes.store_{name} 2 b\n\
             Bytes.store_{name} 0 c xs\n\
             let fixed: [ubyte; 8] = FixedArray.init (\\i -> i as ubyte)\n\
             let d: {word} = Bytes.load_{name} 0 fixed\n\
             (d as i64) + (Bytes.load_{name} 0 xs as i64)"
        );
        analyze(&source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    }
    for source in [
        "pure def peek :: own i64 -> ref [ubyte] -> i64\nfn peek position bytes = Bytes.load_u32_be position bytes as i64\nlet xs: [ubyte] = [1, 2, 3, 4]\npeek 0 (ref xs)",
        "@no_alloc @no_copy @terminates\ndef copy_word :: own i64 -> ref [ubyte] -> ref mut [ubyte..] -> unit\nfn copy_word position source target = Bytes.store_u64_le position (Bytes.load_u64_be position source) target\nlet xs: [ubyte] = [1, 2, 3, 4, 5, 6, 7, 8]\nlet mut ys: [ubyte] = [0, 0, 0, 0, 0, 0, 0, 0]\ncopy_word 0 (ref xs) (ref mut ys)\nys[0] as i64",
    ] {
        analyze(source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    }
}

/// The bytes are `[ubyte]`, the word has the unsigned type of its width, and the position is an `i64` that comes
/// first. A store needs an exclusive slice, and a check that may trap is not `@no_trap`.
#[test]
fn words_reject_other_types_orders_and_borrows() {
    for (source, code) in [
        (
            "let xs: [ubyte] = [1, 2]\nBytes.load_u16_le (ref xs) 0",
            "E1003",
        ),
        (
            "let xs: [i64] = [1, 2]\nBytes.load_u16_le 0 (ref xs)",
            "E1003",
        ),
        (
            "let xs: [i8] = [1, 2]\nBytes.load_u16_le 0 (ref xs)",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nBytes.load_u16_le 0i32 (ref xs)",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nlet x: i16 = Bytes.load_u16_le 0 (ref xs)\n0",
            "E1003",
        ),
        (
            "let mut xs: [ubyte] = [1, 2, 3, 4]\nBytes.store_u32_le 0 1i64u (ref mut xs)\n0",
            "E1003",
        ),
        (
            "let mut xs: [ubyte] = [1, 2, 3, 4]\nBytes.store_u32_le 0 1i32 (ref mut xs)\n0",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nBytes.store_u16_le 0 1i16u (ref xs)\n0",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nBytes.store_u16_le 0 1i16u xs\n0",
            "E1014",
        ),
        // The pipeline lends the bytes first, so a later argument cannot read them.
        (
            "let mut xs: [ubyte] = [1, 2, 3, 4]\nref mut xs |> Bytes.store_u16_le 0 (Bytes.load_u16_le 2 (ref xs))\n0",
            "E1014",
        ),
        (
            "@no_trap\ndef peek :: ref [ubyte] -> i16u\nfn peek bytes = Bytes.load_u16_le 0 bytes\n0",
            "E1031",
        ),
        ("Bytes.load_u24_le 0", "E1002"),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
    }
}

/// Each builtin is one check of the whole word against the length, then one unaligned access through
/// `getelementptr inbounds i8`. Every target is little-endian, so only the big-endian words call `llvm.bswap`,
/// declared once per width. The IR is deterministic and the same natively and on WebAssembly.
#[test]
fn words_lower_to_one_check_and_one_unaligned_access() {
    let mut source = String::from(
        "def all :: own i64 -> ref [ubyte] -> ref mut [ubyte..] -> i64\nfn all position source target =\n",
    );
    for (name, _) in WORDS {
        source.push_str(&format!(
            "    Bytes.store_{name} position (Bytes.load_{name} position source) target\n    Bytes.store_{name} (position + 1) (Bytes.load_{name} (position + 1) source) target\n"
        ));
    }
    source.push_str("    source.length\n");
    let module =
        analyze(&source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let native = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    assert_eq!(
        native,
        llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
    );
    let wasm = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    for bits in [16, 32, 64] {
        assert_eq!(
            native
                .matches(&format!("declare i{bits} @llvm.bswap.i{bits}(i{bits})"))
                .count(),
            1,
            "{native}"
        );
    }
    let body = |ir: &str, header: &str| -> String {
        let start = ir
            .find(header)
            .unwrap_or_else(|| panic!("no {header}\n{ir}"));
        ir[start..start + ir[start..].find("\n}").unwrap()].to_owned()
    };
    for (name, word) in WORDS {
        let bits = &word[1..word.len() - 1];
        let width = bits.parse::<u32>().unwrap() / 8;
        let swaps = usize::from(name.ends_with("be"));
        for (operation, result, bytes) in [
            ("load", format!("i{bits}"), "%arg1"),
            ("store", "i8".to_owned(), "%arg2"),
        ] {
            let header = format!("define internal {result} @tz.builtin.Bytes.{operation}_{name}(");
            let text = body(&native, &header);
            assert_eq!(text, body(&wasm, &header), "{header}");
            for expected in [
                format!("extractvalue %tz.array {bytes}, 1"),
                format!("icmp uge i64 %v0, {width}"),
                format!("sub i64 %v0, {width}"),
                "icmp ule i64 %arg0, %v2".to_owned(),
                "and i1 %v1, %v3".to_owned(),
                "call void @llvm.trap()".to_owned(),
                format!("extractvalue %tz.array {bytes}, 0"),
                "getelementptr inbounds i8, ptr %v5, i64 %arg0".to_owned(),
            ] {
                assert!(text.contains(&expected), "{header}: {expected}\n{text}");
            }
            let access = if operation == "load" {
                format!("load i{bits}, ptr %v6, align 1")
            } else {
                format!(
                    "store i{bits} {}, ptr %v6, align 1",
                    if swaps == 1 { "%v7" } else { "%arg1" }
                )
            };
            assert_eq!(text.matches(&access).count(), 1, "{header}\n{text}");
            assert_eq!(
                text.matches(" = load ").count() + text.matches("  store ").count(),
                1,
                "{header}\n{text}"
            );
            assert_eq!(
                text.matches(&format!("@llvm.bswap.i{bits}(")).count(),
                swaps,
                "{header}\n{text}"
            );
        }
    }
}

/// C16: every push takes the word first and the `Vec<ubyte>` last (a `let mut` lends itself exclusively), also in a
/// pipeline; the word before the `Vec` may read it. A push may grow the buffer, so it is not `@no_alloc`, but it checks
/// nothing else: `@no_trap`, `@no_copy` and `@terminates` hold.
#[test]
fn pushes_take_the_vec_last() {
    for (name, word) in WORDS {
        let source = format!(
            "let mut out: Vec<ubyte> = Vec.empty()\n\
             Bytes.push_{name} 1{word} (ref mut out)\n\
             Bytes.push_{name} (Vec.len (ref out) as {word}) (ref mut out)\n\
             ref mut out |> Bytes.push_{name} 2{word}\n\
             Bytes.push_{name} 3{word} out\n\
             (Bytes.load_{name} 2 (Vec.as_slice (ref out)) as i64) + Vec.len (ref out)"
        );
        analyze(&source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    }
    let source = "@no_trap @no_copy @terminates\ndef put :: own i64u -> ref mut Vec<ubyte> -> unit\nfn put word out =\n    Bytes.push_u64_be word out\n    Bytes.push_u32_le (word as i32u) out\n    Bytes.push_u16_be (word as i16u) out\nlet mut out: Vec<ubyte> = Vec.with_cap 14\nput 1i64u (ref mut out)\nVec.len (ref out)";
    analyze(source).unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
}

/// C16: the word has the unsigned type of its width and comes first; the bytes are a `Vec<ubyte>` that the push borrows
/// exclusively. A pipeline lends the `Vec` first, so the word cannot read it; a live slice of the `Vec` keeps it from
/// growing.
#[test]
fn pushes_reject_other_types_orders_and_borrows() {
    for (source, code) in [
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nBytes.push_u16_le (ref mut out) 1i16u\n0",
            "E1003",
        ),
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nBytes.push_u16_le 1i32u (ref mut out)\n0",
            "E1003",
        ),
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nBytes.push_u32_be 1i32 (ref mut out)\n0",
            "E1003",
        ),
        (
            "let out: Vec<ubyte> = Vec.empty()\nBytes.push_u16_le 1i16u (ref out)\n0",
            "E1003",
        ),
        (
            "let mut out: Vec<i8> = Vec.empty()\nBytes.push_u16_le 1i16u (ref mut out)\n0",
            "E1003",
        ),
        (
            "let mut out: [ubyte] = [1, 2]\nBytes.push_u64_le 1i64u (ref mut out)\n0",
            "E1003",
        ),
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nref mut out |> Bytes.push_u16_be (Vec.len (ref out) as i16u)\n0",
            "E1014",
        ),
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nlet s = Vec.as_slice (ref out)\nBytes.push_u32_le 1i32u (ref mut out)\ns.length",
            "E1014",
        ),
        (
            "@no_alloc\ndef put :: own i64u -> ref mut Vec<ubyte> -> unit\nfn put word out = Bytes.push_u64_le word out\n0",
            "E1031",
        ),
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nBytes.push_u24_le 1i32u (ref mut out)\n0",
            "E1002",
        ),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
    }
}

/// C16: with room for the word (`length + W <= capacity`) a push is one comparison, then one unaligned store of the word
/// and one store of the length; only the other branch grows the buffer, and the word goes into the buffer after that
/// branch. Only the big-endian words call `llvm.bswap`. The IR is deterministic and the same natively and on
/// WebAssembly.
#[test]
fn pushes_lower_to_one_comparison_and_two_stores() {
    let mut source =
        String::from("def all :: own i64u -> ref mut Vec<ubyte> -> i64\nfn all word out =\n");
    for (name, ty) in WORDS {
        source.push_str(&format!("    Bytes.push_{name} (word as {ty}) out\n"));
    }
    source.push_str("    Vec.len out\n");
    let module =
        analyze(&source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let native = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    assert_eq!(
        native,
        llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
    );
    let wasm = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    let body = |ir: &str, header: &str| -> String {
        let start = ir
            .find(header)
            .unwrap_or_else(|| panic!("no {header}\n{ir}"));
        ir[start..start + ir[start..].find("\n}").unwrap()].to_owned()
    };
    for (name, word) in WORDS {
        let bits = &word[1..word.len() - 1];
        let width = bits.parse::<u32>().unwrap() / 8;
        let swaps = usize::from(name.ends_with("be"));
        let header =
            format!("define internal i8 @tz.builtin.Bytes.push_{name}(i{bits} %arg0, ptr %arg1)");
        let text = body(&native, &header);
        assert_eq!(text, body(&wasm, &header), "{header}");
        // The path with room: the length and the capacity, one comparison and the branch.
        let entry = &text[..text.find("\nb0:").unwrap()];
        for expected in [
            "%v0 = load %tz.vec, ptr %arg1".to_owned(),
            format!("%v4 = add i64 %v2, {width}"),
            "%v5 = icmp ule i64 %v4, %v3".to_owned(),
            "br i1 %v5, label %b1, label %b0".to_owned(),
        ] {
            assert!(entry.contains(&expected), "{header}: {expected}\n{text}");
        }
        assert_eq!(entry.matches(" icmp ").count(), 1, "{header}\n{text}");
        // The growth stores the grown vector; the word and the length go into the buffer after the branch.
        let join = text.find(" = phi ptr [ %v1, %entry ]").unwrap();
        let (grow, append) = text.split_at(join);
        assert_eq!(
            grow.matches("call ptr @tz.realloc(").count(),
            1,
            "{header}\n{text}"
        );
        assert_eq!(append.matches("  store ").count(), 2, "{header}\n{text}");
        let stored = if swaps == 1 { "%v31" } else { "%arg0" };
        assert!(
            append.contains(&format!("store i{bits} {stored}, ptr %v30, align 1")),
            "{header}\n{text}"
        );
        let length = if swaps == 1 { "%v32" } else { "%v31" };
        for expected in [
            "%v30 = getelementptr inbounds i8, ptr %v29, i64 %v2".to_owned(),
            format!("{length} = getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 1"),
            format!("store i64 %v4, ptr {length}"),
        ] {
            assert!(append.contains(&expected), "{header}: {expected}\n{text}");
        }
        assert_eq!(
            text.matches(&format!("@llvm.bswap.i{bits}(")).count(),
            swaps,
            "{header}\n{text}"
        );
    }
}

/// C16: with room reserved, the pushes allocate nothing, and the words read back with the loads of the same order at
/// their (unaligned) positions; one byte short of room grows the buffer once, on the last word, to twice the capacity.
/// On native and WASM at -O0 and -O3.
#[test]
fn pushes_into_reserved_room_allocate_nothing() {
    let source = "test \"pushes into reserved room allocate nothing\" =\n    let mut out: Vec<ubyte> = Vec.with_cap 29\n    let start = Alloc.snapshot ()\n    Vec.push_mut 0xAA (ref mut out)\n    Bytes.push_u16_le 0x0102i16u (ref mut out)\n    Bytes.push_u16_be 0x0304i16u (ref mut out)\n    Bytes.push_u32_le 0x05060708i32u (ref mut out)\n    Bytes.push_u32_be 0x090A0B0Ci32u (ref mut out)\n    Bytes.push_u64_le 0x1112131415161718i64u (ref mut out)\n    Bytes.push_u64_be 0x2122232425262728i64u (ref mut out)\n    let used = Alloc.since start\n    let bytes = Vec.as_slice (ref out)\n    Test.is_true (used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && Vec.len (ref out) == 29 && Vec.cap (ref out) == 29 && Bytes.load_u16_le 1 bytes == 0x0102i16u && Bytes.load_u16_be 3 bytes == 0x0304i16u && Bytes.load_u32_le 5 bytes == 0x05060708i32u && Bytes.load_u32_be 9 bytes == 0x090A0B0Ci32u && Bytes.load_u64_le 13 bytes == 0x1112131415161718i64u && Bytes.load_u64_be 21 bytes == 0x2122232425262728i64u && out[1] == 2 && out[2] == 1 && out[3] == 3 && out[28] == 0x28)\n\ntest \"one byte short grows once, on the last word\" =\n    let mut out: Vec<ubyte> = Vec.with_cap 15\n    let start = Alloc.snapshot ()\n    Bytes.push_u64_le 1i64u (ref mut out)\n    let first = Alloc.since start\n    Bytes.push_u64_be 2i64u (ref mut out)\n    let used = Alloc.since start\n    Test.is_true (first.reallocs == 0 && used.allocs == 0 && used.reallocs == 1 && used.frees == 0 && Vec.cap (ref out) == 30 && Vec.len (ref out) == 16 && out[0] == 1 && out[7] == 0 && out[8] == 0 && out[15] == 2)\n";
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
}

/// D25: each search takes the bytes that it searches last (a whole array, a slice, a fixed-length array, also in a
/// pipeline), after the start, the bytes or the needle that it looks for, which may read the same bytes. A search
/// neither allocates, copies nor traps: `pure def`, `@no_alloc`, `@no_copy`, `@no_trap` and `@terminates` accept it.
#[test]
fn searches_take_the_bytes_last() {
    let source = "let xs: [ubyte] = [104, 101, 108, 108, 111, 13, 10]\n\
                  let crlf: [ubyte] = [13, 10]\n\
                  let fixed: [ubyte; 4] = FixedArray.init (\\i -> (i + 104) as ubyte)\n\
                  let a = Bytes.find 108 (ref xs) |> Maybe.or (-1)\n\
                  let b = Bytes.find_from 3 xs[2] (ref xs[1..]) |> Maybe.or (-1)\n\
                  let c = ref xs |> Bytes.find_byte2 13 10 |> Maybe.or (-1)\n\
                  let d = Bytes.find_byte3 1 2 105 fixed |> Maybe.or (-1)\n\
                  let e = Bytes.rfind 108 xs |> Maybe.or (-1)\n\
                  let f = Bytes.find_sub (ref crlf) (ref xs) |> Maybe.or (-1)\n\
                  let g = ref xs |> Bytes.rfind_sub (ref xs[2 ..< 4]) |> Maybe.or (-1)\n\
                  a + b + c + d + e + f + g";
    analyze(source).unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    for source in [
        "pure def line_end :: ref [ubyte] -> i64\nfn line_end bytes = Maybe.or (-1) (Bytes.find_byte2 13 10 bytes)\nlet xs: [ubyte] = [1, 13]\nline_end (ref xs)",
        "@no_alloc @no_copy @no_trap @terminates\ndef positions :: ref [ubyte] -> ref [ubyte] -> i64\nfn positions needle bytes =\n    let found = \\result -> Maybe.or (-1) result\n    found (Bytes.find 1 bytes) + found (Bytes.find_from 2 1 bytes) + found (Bytes.find_byte2 1 2 bytes) + found (Bytes.find_byte3 1 2 3 bytes) + found (Bytes.rfind 1 bytes) + found (Bytes.find_sub needle bytes) + found (Bytes.rfind_sub needle bytes)\nlet xs: [ubyte] = [1, 2, 3]\npositions (ref xs[1..]) (ref xs)",
    ] {
        analyze(source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    }
}

/// D25: the bytes are `[ubyte]` and come last, a byte is a `ubyte`, a start an `i64`, a needle bytes too, and the
/// result a `Maybe<i64>`. A `Vec<ubyte>` lends its bytes through `Vec.as_slice`.
#[test]
fn searches_reject_other_types_and_orders() {
    for (source, code) in [
        (
            "let xs: [ubyte] = [1, 2]\nBytes.find (ref xs) 1ubyte",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nBytes.find 1i64 (ref xs)",
            "E1003",
        ),
        ("let xs: [i8] = [1, 2]\nBytes.rfind 1 (ref xs)", "E1003"),
        (
            "let xs: [ubyte] = [1, 2]\nBytes.find_from 1i32 1 (ref xs)",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nlet ns: [i64] = [1]\nBytes.find_sub (ref ns) (ref xs)",
            "E1003",
        ),
        (
            "let v: Vec<ubyte> = Vec.empty()\nBytes.find_byte2 1 2 (ref v)",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nlet x: i64 = Bytes.find_byte3 1 2 3 (ref xs)\nx",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nBytes.find_byte4 1 (ref xs)",
            "E1002",
        ),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
    }
}

/// D25: natively (and on WebAssembly with simd128) a search reads 16-byte vectors with `align 1`, four blocks per step
/// and one `llvm.vector.reduce.or` of their union; on WebAssembly without simd128 it reads 8-byte words and masks their
/// matching bytes (SWAR), where LLVM would split a vector into its bytes. No body traps, allocates or calls anything but
/// intrinsics (so no bounds check is left in a loop), each intrinsic is declared once, and the IR is deterministic.
#[test]
fn searches_lower_to_block_scans_without_checks() {
    let source = "def all :: ref [ubyte] -> ref [ubyte] -> i64\n\
                  fn all needle bytes =\n    \
                  let found = \\result -> Maybe.or (-1) result\n    \
                  found (Bytes.find 1 bytes) + found (Bytes.find_from 2 1 bytes) + found (Bytes.find_byte2 1 2 bytes) + found (Bytes.find_byte3 1 2 3 bytes) + found (Bytes.rfind 1 bytes) + found (Bytes.find_sub needle bytes) + found (Bytes.rfind_sub needle bytes)\n";
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let native = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    assert_eq!(
        native,
        llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
    );
    let wasm = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    let simd = llvm::emit_with_options(
        &module,
        llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm: true,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: true,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        },
    )
    .unwrap();
    let body = |ir: &str, name: &str| -> String {
        let header = format!("@tz.builtin.Bytes.{name}(");
        let start = ir
            .lines()
            .position(|line| line.starts_with("define") && line.contains(&header))
            .unwrap_or_else(|| panic!("no {header}\n{ir}"));
        let text = ir.lines().skip(start).collect::<Vec<_>>().join("\n");
        text[..text.find("\n}").unwrap()].to_owned()
    };
    for name in SEARCHES {
        let text = body(&native, name);
        assert_eq!(text, body(&simd, name), "{name}");
        for expected in [
            "load <16 x i8>, ptr %v",
            ", align 1",
            "icmp eq <16 x i8>",
            "call i1 @llvm.vector.reduce.or.v16i1(<16 x i1>",
        ] {
            assert!(text.contains(expected), "{name}: {expected}\n{text}");
        }
        for call in text.lines().filter(|line| line.contains("call ")) {
            assert!(
                call.contains("call i") && call.contains(" @llvm."),
                "{name}: {call}"
            );
        }
        assert!(
            !text.contains("@llvm.trap") && !text.contains("unreachable"),
            "{name}\n{text}"
        );
        let scalar = body(&wasm, name);
        assert!(!scalar.contains('<'), "{name}\n{scalar}");
        for expected in [
            "load i64, ptr %v",
            "and i64 %v",
            ", 9187201950435737471",
            "xor i64 %v",
        ] {
            assert!(scalar.contains(expected), "{name}: {expected}\n{scalar}");
        }
        assert!(!scalar.contains("@llvm.trap"), "{name}\n{scalar}");
    }
    // Two-Way: the maximal suffixes for both orders of the bytes, then the filter of the needle's first and last bytes.
    for name in ["find_sub", "rfind_sub"] {
        let text = body(&native, name);
        assert!(
            text.contains("icmp ult i8") && text.contains("icmp ugt i8"),
            "{name}\n{text}"
        );
    }
    for declaration in [
        "declare i1 @llvm.vector.reduce.or.v16i1(<16 x i1>)",
        "declare i16 @llvm.cttz.i16(i16, i1)",
        "declare i64 @llvm.cttz.i64(i64, i1)",
        "declare i16 @llvm.ctlz.i16(i16, i1)",
        "declare i64 @llvm.ctlz.i64(i64, i1)",
    ] {
        assert_eq!(native.matches(declaration).count(), 1, "{declaration}");
    }
}

/// D25: tests/fixtures/bytes_search, natively and on WebAssembly without simd128 at -O0 and -O3 (tests/features.mjs
/// runs its exports with simd128 too): every length from 0 to 200 of slices from offsets 0 to 16 with the byte at every
/// position or nowhere and the byte in every byte around the slice, two bytes at distances across the 16- and 64-byte
/// blocks, every haystack of up to 10 letters a and b against every needle of up to 5, pseudo-random haystacks against
/// the naive searches, and the periodic inputs of 4 MiB with needles of 512 KiB that make a naive search compare about
/// 10^12 bytes. No test measures time: a quadratic search would not finish, so the run is the check.
#[test]
fn searches_agree_with_the_references_and_finish_on_periodic_inputs() {
    // The edition of a project without a manifest, as `tsuzuri test` and tests/features.mjs read the fixture.
    let module = tsuzuri::analyze_with_edition(
        include_str!("fixtures/bytes_search/Main.tz"),
        tsuzuri::syntax::Edition::LATEST,
    )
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

/// D20: all 13 ASCII integer parse/read/digits/write functions in `Bytes` satisfy D-59, effect
/// attributes (`@no_alloc @no_copy @terminates`, plus `@no_trap` and `pure` for parse/read/digits),
/// private-builtin encapsulation, and deterministic single-bounds-check IR lowering.
#[test]
fn ascii_integer_functions_satisfy_types_effects_and_ir_contracts() {
    let source = r#"
@no_alloc @no_copy @no_trap @terminates
pure def check_parse :: ref [ubyte] -> i64
fn check_parse bytes =
    let a = Maybe.or 0 (Bytes.parse_i64 bytes)
    let b = Maybe.or 0i64u (Bytes.parse_u64 bytes)
    let c = Maybe.or 0i64u (Bytes.parse_hex bytes)
    let d = match Bytes.read_i64 0 bytes with | Maybe.Some (v, n) -> v + n | Maybe.None -> 0
    let e = match Bytes.read_u64 0 bytes with | Maybe.Some (v, n) -> (v as i64) + n | Maybe.None -> 0
    let f = match Bytes.read_hex 0 bytes with | Maybe.Some (v, n) -> (v as i64) + n | Maybe.None -> 0
    let g = Bytes.digits_i64 a + Bytes.digits_u64 b + Bytes.hex_digits c
    a + (b as i64) + (c as i64) + d + e + f + g

@no_alloc @no_copy @terminates
def check_write :: own i64 -> own i64u -> ref mut [ubyte..] -> i64
fn check_write signed_val unsigned_val target =
    let p1 = Bytes.put_i64 0 signed_val target
    let p2 = Bytes.put_u64 p1 unsigned_val target
    let p3 = Bytes.put_hex p2 unsigned_val target
    Bytes.put_hex_up p3 unsigned_val target

export def entry :: own i64 -> i64
fn entry seed =
    let mut buf = new [ubyte](80, \_ -> 48ubyte)
    let p = check_write seed (seed as i64u) (ref mut buf)
    let p_pipe = ref mut buf |> Bytes.put_hex_up 0 (seed as i64u)
    let fixed: [ubyte; 4] = FixedArray.init (\_ -> 49ubyte)
    let from_fixed = Bytes.parse_i64 fixed |> Maybe.or 0
    let from_slice = ref buf[0 ..< 1] |> Bytes.parse_i64 |> Maybe.or 0
    let leading = Int.leading_zeros (seed as i64u)
    p + p_pipe + from_fixed + from_slice + check_parse (ref buf) + leading
"#;
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        assert_eq!(
            llvm::duplicate_declarations(&ir),
            Vec::<String>::new(),
            "wasm={wasm}\n{ir}"
        );
        for symbol in [
            "@tz.builtin.Bytes.__write_i64_ascii(",
            "@tz.builtin.Bytes.__write_u64_ascii(",
            "@tz.builtin.Bytes.__write_u64_hex_ascii(",
            "@tz.integer.digits_u64(",
            "@tz.integer.digits(",
            "@tz.integer.format(",
            "@tz.integer.radix(",
            "@tz.integer.pairs",
        ] {
            assert!(ir.contains(symbol), "wasm={wasm}: missing {symbol}\n{ir}");
        }
    }

    // Wrong argument order, wrong slice/integer types, private writers, and `@no_trap` on writers are rejected.
    for (bad, code) in [
        (
            "let mut buf: [ubyte] = [0, 0]\nBytes.put_i64 (ref mut buf) 0 1\n0",
            "E1003",
        ),
        ("let xs: [ubyte] = [49]\nBytes.read_i64 (ref xs) 0", "E1003"),
        (
            "let xs: [ubyte] = [49]\nBytes.put_u64 0 1i64u (ref xs)\n0",
            "E1003",
        ),
        (
            "let mut buf: [ubyte] = [0, 0]\nBytes.put_u64 0 1 (ref mut buf)\n0",
            "E1003",
        ),
        (
            "@no_trap\ndef w :: ref mut [ubyte..] -> i64\nfn w b = Bytes.put_i64 0 1 b\n0",
            "E1031",
        ),
        (
            "@no_trap\ndef w :: ref mut [ubyte..] -> i64\nfn w b = Bytes.put_u64 0 1i64u b\n0",
            "E1031",
        ),
        (
            "@no_trap\ndef w :: ref mut [ubyte..] -> i64\nfn w b = Bytes.put_hex 0 1i64u b\n0",
            "E1031",
        ),
        (
            "let mut buf: [ubyte] = [0, 0]\nBytes.__write_i64_ascii 0 1 (ref mut buf)",
            "E1022",
        ),
        (
            "let mut buf: [ubyte] = [0, 0]\nBytes.__write_u64_ascii 0 1i64u (ref mut buf)",
            "E1022",
        ),
        (
            "let mut buf: [ubyte] = [0, 0]\nBytes.__write_u64_hex_ascii 0 1i64u false (ref mut buf)",
            "E1022",
        ),
    ] {
        let error = analyze(bad).expect_err(bad);
        assert_eq!(error.code, code, "{bad}\n{}", error.message);
    }
}

/// D20: all 13 `Bytes` ASCII integer functions allocate zero heap blocks (`Alloc.since` == 0)
/// natively and on WebAssembly at `-O0` and `-O3`, and match `str`/format across all widths.
#[test]
fn ascii_integer_functions_allocate_nothing_at_runtime() {
    let source = r#"
test "Bytes ASCII parse, read, digits, and write allocate 0 blocks" =
    let s_min = Utf8String.to_bytes u8"-9223372036854775808"
    let s_max = Utf8String.to_bytes u8"9223372036854775807"
    let s_umax = Utf8String.to_bytes u8"18446744073709551615"
    let s_hex = Utf8String.to_bytes u8"deadBEEF01234567"
    let s_stream = Utf8String.to_bytes u8"x=-42;u=1024;h=fFf!"
    let mut buf = new [ubyte](64, \_ -> 0ubyte)
    let start = Alloc.snapshot ()
    let p_min = Bytes.parse_i64 (ref s_min)
    let p_max = Bytes.parse_i64 (ref s_max)
    let p_umax = Bytes.parse_u64 (ref s_umax)
    let p_hex = Bytes.parse_hex (ref s_hex)
    let r_i = Bytes.read_i64 2 (ref s_stream)
    let r_u = Bytes.read_u64 8 (ref s_stream)
    let r_h = Bytes.read_hex 15 (ref s_stream)
    let d_i = Bytes.digits_i64 (-9223372036854775808)
    let d_u = Bytes.digits_u64 18446744073709551615i64u
    let d_h = Bytes.hex_digits 18446744073709551615i64u
    let n1 = Bytes.put_i64 0 (-9223372036854775808) (ref mut buf)
    let n2 = Bytes.put_u64 n1 18446744073709551615i64u (ref mut buf)
    let n3 = Bytes.put_hex n2 3735928559i64u (ref mut buf)
    let n4 = Bytes.put_hex_up n3 3735928559i64u (ref mut buf)
    let round_min = Bytes.parse_i64 (ref buf[0 ..< n1])
    let round_umax = Bytes.parse_u64 (ref buf[n1 ..< n2])
    let round_lo = Bytes.parse_hex (ref buf[n2 ..< n3])
    let round_hi = Bytes.parse_hex (ref buf[n3 ..< n4])
    let used = Alloc.since start
    Test.is_true (
        used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && used.bytes == 0
        && p_min == Maybe.Some (-9223372036854775808)
        && p_max == Maybe.Some 9223372036854775807
        && p_umax == Maybe.Some 18446744073709551615i64u
        && p_hex == Maybe.Some 0xdeadbeef01234567i64u
        && r_i == Maybe.Some (-42, 5)
        && r_u == Maybe.Some (1024i64u, 12)
        && r_h == Maybe.Some (4095i64u, 18)
        && d_i == 20 && d_u == 20 && d_h == 16
        && n1 == 20 && n2 == 40 && n3 == 48 && n4 == 56
        && round_min == Maybe.Some (-9223372036854775808)
        && round_umax == Maybe.Some 18446744073709551615i64u
        && round_lo == Maybe.Some 3735928559i64u
        && round_hi == Maybe.Some 3735928559i64u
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
            assert_eq!(report.results.len(), 1);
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

/// D30: all 12 zero-copy split/trim/prefix/suffix/ASCII-case functions satisfy D-59,
/// `@no_alloc @no_copy @no_trap @terminates pure`, A28/A12 borrow transparency (returned slices
/// borrow only the last `bytes` argument, not temporary/shorter-lived `delimiter`/`prefix`/`suffix`),
/// and deterministic native/WASM IR contracts (`@memcmp` on native, 16-byte SIMD in
/// `eq_ignore_ascii_case`, zero `@llvm.trap` in all 12 functions).
#[test]
fn zero_copy_slice_ops_satisfy_types_effects_borrows_and_ir_contracts() {
    let source = r#"
@no_alloc @no_copy @no_trap @terminates
pure def parse_request { r } :: ref { r } [ubyte] -> Maybe<(ref [ubyte] * ref [ubyte])> { r }
fn parse_request line =
    let cleaned = Bytes.trim line
    match Bytes.strip_prefix "GET "B cleaned with
    | Maybe.Some after_get ->
        match Bytes.strip_suffix " HTTP/1.1"B after_get with
        | Maybe.Some target -> Bytes.split_once " "B target
        | Maybe.None -> Bytes.split_byte '?'B after_get
    | Maybe.None -> Bytes.rsplit_byte '/'B cleaned

@no_alloc @no_copy @no_trap @terminates
pure def check_all :: ref [ubyte] -> ref [ubyte] -> i64
fn check_all other bytes =
    let mut score = 0
    if Bytes.has_pfx other bytes then score = score + 1
    if Bytes.has_sfx other bytes then score = score + 2
    if Bytes.eq_fold other bytes then score = score + 4
    if Bytes.has_pfx_fold other bytes then score = score + 8
    let s1 = Bytes.trim_start bytes
    let s2 = Bytes.trim_end bytes
    let s3 = bytes |> Bytes.trim
    let s4 = match Bytes.strip_prefix "ab"B bytes with | Maybe.Some rest -> rest.length | Maybe.None -> 0
    let s5 = match Bytes.strip_suffix "yz"B bytes with | Maybe.Some head -> head.length | Maybe.None -> 0
    let s6 = match Bytes.split_once "::"B bytes with | Maybe.Some (a, b) -> a.length + b.length | Maybe.None -> 0
    let s7 = match Bytes.split_byte ':'B bytes with | Maybe.Some (a, b) -> a.length + b.length | Maybe.None -> 0
    let s8 = match Bytes.rsplit_byte ':'B bytes with | Maybe.Some (a, b) -> a.length + b.length | Maybe.None -> 0
    score + s1.length + s2.length + s3.length + s4 + s5 + s6 + s7 + s8

export def entry :: own i64 -> i64
fn entry _seed =
    let line = "  GET /catalog?q=1 HTTP/1.1  "B
    let fixed: [ubyte; 4] = FixedArray.init (\i -> (65 + i) as ubyte)
    // Shorter-lived local delimiter/prefix/suffix dropped before returned slices are used:
    let stripped_pre = { let local_pre: [ubyte] = [32, 32, 71, 69, 84, 32]; Bytes.strip_prefix (ref local_pre) (ref line) }
    let stripped_suf = { let local_suf: [ubyte] = [32, 32]; Bytes.strip_suffix (ref local_suf) (ref line) }
    let split_res = { let local_sep: [ubyte] = [63]; Bytes.split_once (ref local_sep) (ref line) }
    let p = match parse_request (ref line) with
        | Maybe.Some (a, b) -> a.length + b.length
        | Maybe.None -> 0
    let a = match stripped_pre with | Maybe.Some r -> r.length | Maybe.None -> 0
    let b = match stripped_suf with | Maybe.Some r -> r.length | Maybe.None -> 0
    let c = match split_res with | Maybe.Some (l, r) -> l.length + r.length | Maybe.None -> 0
    p + a + b + c + check_all "abcd"B fixed
"#;
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let native = llvm::emit_target(&module, llvm::Entry::Library, false).unwrap();
    assert_eq!(
        native,
        llvm::emit_target(&module, llvm::Entry::Library, false).unwrap()
    );
    let wasm = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    assert_eq!(
        wasm,
        llvm::emit_target(&module, llvm::Entry::Library, true).unwrap()
    );
    for (label, ir) in [("native", &native), ("wasm", &wasm)] {
        assert_eq!(
            llvm::duplicate_declarations(ir),
            Vec::<String>::new(),
            "{label}\n{ir}"
        );
    }
    // Native slice equality lowers to `@memcmp`; WebAssembly has no libc import.
    assert!(native.contains("call i32 @memcmp("), "{native}");
    assert!(!wasm.contains("@memcmp"), "{wasm}");
    // Inspect each of the 12 Bytes functions: no traps in any of them, and 16B SIMD in eq_ignore_ascii_case.
    let body = |ir: &str, name: &str| -> String {
        let needle = format!("@tz.fn.Bytes.{name}(");
        let start = ir
            .lines()
            .position(|line| line.starts_with("define") && line.contains(&needle))
            .unwrap_or_else(|| panic!("missing {needle}\n{ir}"));
        let rest = ir.lines().skip(start).collect::<Vec<_>>().join("\n");
        rest[..rest.find("\n}").unwrap()].to_owned()
    };
    for name in [
        "has_pfx",
        "has_sfx",
        "strip_prefix",
        "strip_suffix",
        "trim_start",
        "trim_end",
        "trim",
        "eq_fold",
        "has_pfx_fold",
    ] {
        for (label, ir) in [("native", &native), ("wasm", &wasm)] {
            let fn_ir = body(ir, name);
            assert!(
                !fn_ir.contains("@llvm.trap"),
                "{label} Bytes.{name} must have no traps or bounds checks:\n{fn_ir}"
            );
        }
    }
    // `split_byte`, `rsplit_byte`, and `split_once` have zero slice bounds checks (`icmp ule i64`);
    // only the exhaustive `Maybe` tag switch default (removed in `proven`) and an optional
    // `TSUZURI_TAG_FACTS=audit` tag-range check may trap.
    let max_traps = match llvm::TagFacts::from_environment().unwrap() {
        llvm::TagFacts::Audit => 2,
        llvm::TagFacts::Off | llvm::TagFacts::Proven => 1,
    };
    for name in ["split_byte", "rsplit_byte", "split_once"] {
        for (label, ir) in [("native", &native), ("wasm", &wasm)] {
            let fn_ir = body(ir, name);
            assert!(
                !fn_ir.contains("icmp ule i64")
                    && fn_ir.matches("@llvm.trap()").count() <= max_traps,
                "{label} Bytes.{name} must have zero slice bounds checks:\n{fn_ir}"
            );
        }
    }
    for (label, ir) in [("native", &native), ("wasm", &wasm)] {
        let eq_ir = body(ir, "eq_fold");
        for expected in ["load <16 x i8>", "xor <16 x i8>"] {
            assert!(
                eq_ir.contains(expected),
                "{label} eq_fold missing {expected}:\n{eq_ir}"
            );
        }
        assert!(
            eq_ir.contains("icmp ule <16 x i8>")
                || (label == "wasm"
                    && eq_ir.contains("@tz.fn.$builtin.Simd.le.")
                    && ir.contains("icmp ule <16 x i8>")),
            "{label} eq_fold missing icmp ule <16 x i8>:\n{eq_ir}"
        );
        assert!(
            ir.contains("@llvm.vector.reduce.and.v16i1"),
            "{label} missing horizontal vector reduction for Simd.all"
        );
    }

    // Borrow safety & D-59 type checks: returning a slice of a shorter-lived `bytes` input must
    // still fail with E1013, and swapped argument order fails with E1003.
    for (bad, code) in [
        (
            "let escaped = { let inner = \"GET /\"B; Bytes.strip_prefix \"GET \"B (ref inner) }\nmatch escaped with | Maybe.Some s -> s.length | Maybe.None -> 0",
            "E1013",
        ),
        (
            "let escaped = { let inner = \"a:b\"B; Bytes.split_once \":\"B (ref inner) }\nmatch escaped with | Maybe.Some (a, _) -> a.length | Maybe.None -> 0",
            "E1013",
        ),
        (
            "let escaped = { let inner = \"a/b\"B; Bytes.strip_suffix \"/b\"B (ref inner) }\nmatch escaped with | Maybe.Some s -> s.length | Maybe.None -> 0",
            "E1013",
        ),
        (
            "match Bytes.strip_prefix \"GET \"B \"GET /\"B with | Maybe.Some s -> s.length | Maybe.None -> 0",
            "E1013",
        ),
        (
            "match Bytes.split_once \":\"B \"a:b\"B with | Maybe.Some (a, _) -> a.length | Maybe.None -> 0",
            "E1013",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nBytes.split_byte (ref xs) 1ubyte",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nBytes.rsplit_byte (ref xs) 1ubyte",
            "E1003",
        ),
    ] {
        let error = analyze(bad).expect_err(bad);
        assert_eq!(error.code, code, "{bad}\n{}", error.message);
    }
}

/// D30: boundary and edge-case tests for `split_once_byte`, `rsplit_once_byte`, `split_once`,
/// `starts_with`, `ends_with`, `strip_prefix`, `strip_suffix`, `trim_ascii*`, and borrow
/// transparency with zero heap allocations (`Alloc.since` == 0) on native and WASM at `-O0` and `-O3`.
#[test]
fn zero_copy_slice_ops_edge_cases_and_zero_alloc_at_runtime() {
    let source = r#"
def pair_eq :: Maybe<(ref [ubyte] * ref [ubyte])> -> ref [ubyte] -> ref [ubyte] -> bool
fn pair_eq actual exp_left exp_right =
    match actual with
    | Maybe.Some (l, r) -> l == exp_left && r == exp_right
    | Maybe.None -> false

def opt_eq :: Maybe<ref [ubyte]> -> ref [ubyte] -> bool
fn opt_eq actual expected =
    match actual with
    | Maybe.Some s -> s == expected
    | Maybe.None -> false

def opt_none_pair :: Maybe<(ref [ubyte] * ref [ubyte])> -> bool
fn opt_none_pair actual =
    match actual with
    | Maybe.Some _ -> false
    | Maybe.None -> true

def opt_none :: Maybe<ref [ubyte]> -> bool
fn opt_none actual =
    match actual with
    | Maybe.Some _ -> false
    | Maybe.None -> true

test "split_once_byte, rsplit_once_byte, and split_once edge cases with 0 allocs" =
    let empty: [ubyte] = []
    let single = ":"B
    let lead = ":abc"B
    let trail = "abc:"B
    let rep = "a::b"B
    let miss = "abc"B
    let lead2 = "::abc"B
    let trail2 = "abc::"B
    let only2 = "::"B
    let rep2 = "a::::b"B
    let overlap = "aaa"B
    let req = "GET /catalog?search=x HTTP/1.1"B
    let hdr = "Content-Length: 4096"B
    let start = Alloc.snapshot ()
    let ok_byte =
        opt_none_pair (Bytes.split_byte ':'B (ref empty))
        && opt_none_pair (Bytes.rsplit_byte ':'B (ref empty))
        && pair_eq (Bytes.split_byte ':'B (ref single)) (ref empty) (ref empty)
        && pair_eq (Bytes.rsplit_byte ':'B (ref single)) (ref empty) (ref empty)
        && pair_eq (Bytes.split_byte ':'B (ref lead)) (ref empty) "abc"B
        && pair_eq (Bytes.rsplit_byte ':'B (ref lead)) (ref empty) "abc"B
        && pair_eq (Bytes.split_byte ':'B (ref trail)) "abc"B (ref empty)
        && pair_eq (Bytes.rsplit_byte ':'B (ref trail)) "abc"B (ref empty)
        && pair_eq (Bytes.split_byte ':'B (ref rep)) "a"B ":b"B
        && pair_eq (Bytes.rsplit_byte ':'B (ref rep)) "a:"B "b"B
        && opt_none_pair (Bytes.split_byte ':'B (ref miss))
        && opt_none_pair (Bytes.rsplit_byte ':'B (ref miss))
    let ok_slice =
        opt_none_pair (Bytes.split_once "::"B (ref empty))
        && pair_eq (Bytes.split_once (ref empty) (ref empty)) (ref empty) (ref empty)
        && pair_eq (Bytes.split_once (ref empty) (ref miss)) (ref empty) "abc"B
        && pair_eq (Bytes.split_once "::"B (ref lead2)) (ref empty) "abc"B
        && pair_eq (Bytes.split_once "::"B (ref trail2)) "abc"B (ref empty)
        && pair_eq (Bytes.split_once "::"B (ref only2)) (ref empty) (ref empty)
        && pair_eq (Bytes.split_once "::"B (ref rep2)) "a"B "::b"B
        && pair_eq (Bytes.split_once "aa"B (ref overlap)) (ref empty) "a"B
        && opt_none_pair (Bytes.split_once "abcd"B (ref miss))
        && opt_none_pair (Bytes.split_once "::"B (ref miss))
        && pair_eq (Bytes.split_once ": "B (ref hdr)) "Content-Length"B "4096"B
    // Borrow transparency at runtime: delimiter dropped in inner scope, result still valid.
    let split_http = { let sp: [ubyte] = [32]; Bytes.split_once (ref sp) (ref req) }
    let ok_http = pair_eq split_http "GET"B "/catalog?search=x HTTP/1.1"B
    let used = Alloc.since start
    Test.is_true (
        used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && used.bytes == 0
        && ok_byte && ok_slice && ok_http
    )

test "starts_with, ends_with, strip_prefix, strip_suffix, and trim_ascii with 0 allocs" =
    let empty: [ubyte] = []
    let line = "GET /catalog HTTP/1.1"B
    let ws_all: [ubyte] = [9, 10, 11, 12, 13, 32]
    let non_ws: [ubyte] = [8, 14, 31, 33, 160]
    let padded: [ubyte] = [9, 10, 11, 12, 13, 32, 97, 32, 9, 98, 32, 13, 12, 11, 10, 9]
    let lead_only = " \t\nabc"B
    let trail_only = "abc\r\n "B
    let plain = "abc"B
    let start = Alloc.snapshot ()
    let ok_affix =
        Bytes.has_pfx (ref empty) (ref empty)
        && Bytes.has_sfx (ref empty) (ref empty)
        && Bytes.has_pfx (ref empty) (ref line)
        && Bytes.has_sfx (ref empty) (ref line)
        && Bytes.has_pfx "GET "B (ref line)
        && !(Bytes.has_pfx "POST "B (ref line))
        && !(Bytes.has_pfx "GET /catalog HTTP/1.1!"B (ref line))
        && Bytes.has_pfx (ref line) (ref line)
        && Bytes.has_sfx "HTTP/1.1"B (ref line)
        && !(Bytes.has_sfx "HTTP/2"B (ref line))
        && !(Bytes.has_sfx "XGET /catalog HTTP/1.1"B (ref line))
        && Bytes.has_sfx (ref line) (ref line)
        && opt_eq (Bytes.strip_prefix (ref empty) (ref empty)) (ref empty)
        && opt_eq (Bytes.strip_suffix (ref empty) (ref empty)) (ref empty)
        && opt_eq (Bytes.strip_prefix (ref empty) (ref line)) (ref line)
        && opt_eq (Bytes.strip_suffix (ref empty) (ref line)) (ref line)
        && opt_eq (Bytes.strip_prefix (ref line) (ref line)) (ref empty)
        && opt_eq (Bytes.strip_suffix (ref line) (ref line)) (ref empty)
        && opt_eq (Bytes.strip_prefix "GET "B (ref line)) "/catalog HTTP/1.1"B
        && opt_none (Bytes.strip_prefix "GET!"B (ref line))
        && opt_none (Bytes.strip_prefix "GET /catalog HTTP/1.1!"B (ref line))
        && opt_eq (Bytes.strip_suffix " HTTP/1.1"B (ref line)) "GET /catalog"B
        && opt_none (Bytes.strip_suffix " HTTP/1.0"B (ref line))
        && opt_none (Bytes.strip_suffix "XGET /catalog HTTP/1.1"B (ref line))
    let stripped_borrow = { let p: [ubyte] = [71, 69, 84, 32]; Bytes.strip_prefix (ref p) (ref line) }
    let ok_trim =
        opt_eq stripped_borrow "/catalog HTTP/1.1"B
        && Bytes.trim (ref empty) == ref empty
        && Bytes.trim_start (ref empty) == ref empty
        && Bytes.trim_end (ref empty) == ref empty
        && Bytes.trim (ref ws_all) == ref empty
        && Bytes.trim_start (ref ws_all) == ref empty
        && Bytes.trim_end (ref ws_all) == ref empty
        && Bytes.trim (ref non_ws) == ref non_ws
        && Bytes.trim_start (ref non_ws) == ref non_ws
        && Bytes.trim_end (ref non_ws) == ref non_ws
        && Bytes.trim (ref padded) == "a \tb"B
        && Bytes.trim_start (ref lead_only) == "abc"B
        && Bytes.trim_end (ref lead_only) == ref lead_only
        && Bytes.trim_end (ref trail_only) == "abc"B
        && Bytes.trim_start (ref trail_only) == ref trail_only
        && Bytes.trim (ref plain) == "abc"B
    let used = Alloc.since start
    Test.is_true (
        used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && used.bytes == 0
        && ok_affix && ok_trim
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
}

/// D30: exhaustive 256×256 byte-pair truth table (scalar and 16-byte SIMD paths) plus 0..=80 byte
/// length boundaries for `eq_ignore_ascii_case` and `starts_with_ignore_ascii_case`, with zero
/// heap allocations, on native and WebAssembly at `-O0` and `-O3`.
#[test]
fn eq_ignore_ascii_case_exhausts_all_byte_pairs_and_simd_boundaries() {
    let source = r#"
pure def ref_ascii_eq :: own i64 -> own i64 -> bool
fn ref_ascii_eq a b =
    a == b
    || (a >= 65 && a <= 90 && a + 32 == b)
    || (b >= 65 && b <= 90 && b + 32 == a)

test "256x256 byte-pair truth table across scalar and 16-byte SIMD lanes" =
    let mut s1 = new [ubyte](1, \_ -> 0ubyte)
    let mut s2 = new [ubyte](1, \_ -> 0ubyte)
    let mut v1 = new [ubyte](16, \_ -> 65ubyte)
    let mut v2 = new [ubyte](16, \_ -> 97ubyte)
    let start = Alloc.snapshot ()
    let mut mismatches = 0
    for a in 0 ..< 256 do
        for b in 0 ..< 256 do
            let expected = ref_ascii_eq a b
            let ba = a as ubyte
            let bb = b as ubyte
            Array.write 0 ba (ref mut s1)
            Array.write 0 bb (ref mut s2)
            if Bytes.eq_fold (ref s1) (ref s2) != expected then
                mismatches = mismatches + 1
            if Bytes.has_pfx_fold (ref s1) (ref s2) != expected then
                mismatches = mismatches + 1
            // Exercise every SIMD lane 0..15 across the 65,536 pairs.
            let lane = (a + b) &&& 15
            Array.write lane ba (ref mut v1)
            Array.write lane bb (ref mut v2)
            if Bytes.eq_fold (ref v1) (ref v2) != expected then
                mismatches = mismatches + 1
            if Bytes.has_pfx_fold (ref v1) (ref v2) != expected then
                mismatches = mismatches + 1
            Array.write lane 65ubyte (ref mut v1)
            Array.write lane 97ubyte (ref mut v2)
    let used = Alloc.since start
    Test.is_true (
        used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && used.bytes == 0
        && mismatches == 0
    )

test "lengths 0..=80 SIMD/tail boundaries and tricky non-letter pairs" =
    let mut a = new [ubyte](80, \_ -> 0ubyte)
    let mut b = new [ubyte](80, \_ -> 0ubyte)
    for i in 0 ..< 80 do
        let m = i % 30
        if m < 26 then
            Array.write i ((65 + m) as ubyte) (ref mut a)
            Array.write i ((97 + m) as ubyte) (ref mut b)
        elif m == 26 then
            Array.write i 64ubyte (ref mut a)
            Array.write i 64ubyte (ref mut b)
        elif m == 27 then
            Array.write i 91ubyte (ref mut a)
            Array.write i 91ubyte (ref mut b)
        elif m == 28 then
            Array.write i 193ubyte (ref mut a)
            Array.write i 193ubyte (ref mut b)
        else
            Array.write i 45ubyte (ref mut a)
            Array.write i 45ubyte (ref mut b)
    let start = Alloc.snapshot ()
    let mut ok = true
    for len in 0 ..= 80 do
        let sa = ref a[0 ..< len]
        let sb = ref b[0 ..< len]
        if !(Bytes.eq_fold sa sb) then ok = false
        if !(Bytes.has_pfx_fold sa sb) then ok = false
        if len > 0 then
            let shorter = ref a[0 ..< len - 1]
            if Bytes.eq_fold shorter sb then ok = false
            if !(Bytes.has_pfx_fold shorter sb) then ok = false
            if Bytes.has_pfx_fold sb shorter then ok = false
    // Inject single-byte mismatches at every position of lengths 1, 15, 16, 17, 31, 32, 33, 64, 80,
    // including the classic `| 0x20` false-match traps (`@`/`\``, `[`/`{`, `0xC1`/`0xE1`).
    let lengths = [1, 15, 16, 17, 31, 32, 33, 64, 80]
    for li in 0 ..< lengths.length do
        let len = lengths[li]
        for pos in 0 ..< len do
            let saved_a = a[pos]
            let saved_b = b[pos]
            // '@' (0x40) vs '`' (0x60)
            Array.write pos 64ubyte (ref mut a)
            Array.write pos 96ubyte (ref mut b)
            if Bytes.eq_fold (ref a[0 ..< len]) (ref b[0 ..< len]) then ok = false
            if Bytes.has_pfx_fold (ref a[0 ..< len]) (ref b[0 ..< 80]) then ok = false
            // '[' (0x5B) vs '{' (0x7B)
            Array.write pos 91ubyte (ref mut a)
            Array.write pos 123ubyte (ref mut b)
            if Bytes.eq_fold (ref a[0 ..< len]) (ref b[0 ..< len]) then ok = false
            if Bytes.has_pfx_fold (ref a[0 ..< len]) (ref b[0 ..< 80]) then ok = false
            // 0xC1 vs 0xE1 (non-ASCII differing by 0x20)
            Array.write pos 193ubyte (ref mut a)
            Array.write pos 225ubyte (ref mut b)
            if Bytes.eq_fold (ref a[0 ..< len]) (ref b[0 ..< len]) then ok = false
            if Bytes.has_pfx_fold (ref a[0 ..< len]) (ref b[0 ..< 80]) then ok = false
            Array.write pos saved_a (ref mut a)
            Array.write pos saved_b (ref mut b)
    let used = Alloc.since start
    Test.is_true (
        used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && used.bytes == 0
        && ok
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
}

/// D24: type, D-59 subject-last borrow order, effect attributes, and multi-target LLVM IR
/// verification across all 5 target profiles (AArch64 NEON `tbl1`, x86-64 SSSE3 `pshufb`, x86-64
/// SSE2 baseline, WASM `simd128` `swizzle`, and WASM scalar) for `Bytes.copy_within_repeat` and
/// `Bytes.extend_repeat_within`.
#[test]
fn d24_bytes_repeat_types_effects_and_multi_target_ir() {
    use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};
    use tsuzuri::target::{NativeX86SimdScope, Platform, PlatformScope, Triple};

    for ok in [
        r#"@no_alloc @no_copy @terminates
def rep_slice :: own i64 -> own i64 -> own i64 -> ref mut [ubyte..] -> unit
fn rep_slice t d c buf = Bytes.copy_within_repeat t d c buf
let mut xs: [ubyte] = [1, 2, 3, 0, 0, 0, 0, 0]
rep_slice 3 3 5 (ref mut xs)
ref mut xs |> Bytes.copy_within_repeat 2 2 4
Bytes.copy_within_repeat (xs[0] as i64) 1 2 (ref mut xs[0..6])
xs[7] as i64"#,
        r#"@no_copy @terminates
def rep_vec :: own i64 -> own i64 -> ref mut Vec<ubyte> -> unit
fn rep_vec d c out = Bytes.extend_repeat_within d c out
let mut v: Vec<ubyte> = Vec.with_cap 16
Vec.push_mut 65ubyte (ref mut v)
Vec.push_mut 66ubyte (ref mut v)
rep_vec (Vec.len (ref v)) 5 (ref mut v)
ref mut v |> Bytes.extend_repeat_within 2 3
Vec.len (ref v)"#,
        r#"pure def pure_lz :: ref [ubyte] -> [ubyte]
fn pure_lz seed =
    let mut v: Vec<ubyte> = Vec.with_cap 32
    Vec.extend_slice seed (ref mut v)
    Bytes.extend_repeat_within seed.length 12 (ref mut v)
    let mut arr = Vec.to_array v
    Bytes.copy_within_repeat 4 2 8 (ref mut arr)
    arr
let s = "abc"B
(pure_lz (ref s)).length"#,
    ] {
        analyze(ok).unwrap_or_else(|e| panic!("{ok}\n{}: {}", e.code, e.message));
    }

    for (bad, code) in [
        (
            "let mut xs: [ubyte] = [1, 2, 3]\nBytes.copy_within_repeat (ref mut xs) 1 1 1",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2, 3]\nBytes.copy_within_repeat 1 1 1 (ref xs)",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2, 3]\nBytes.copy_within_repeat 1 1 1 xs",
            "E1014",
        ),
        (
            "let mut xs: [ubyte] = [1, 2, 3, 4]\nref mut xs |> Bytes.copy_within_repeat (xs[0] as i64) 1 1",
            "E1014",
        ),
        (
            "let mut xs: [i8] = [1, 2, 3]\nBytes.copy_within_repeat 1 1 1 (ref mut xs)",
            "E1003",
        ),
        (
            "let mut xs: [ubyte] = [1, 2, 3]\nBytes.copy_within_repeat 1i32 1 1 (ref mut xs)",
            "E1003",
        ),
        (
            "@no_trap\ndef f :: ref mut [ubyte..] -> unit = \\b -> Bytes.copy_within_repeat 1 1 1 b\n0",
            "E1031",
        ),
        (
            "@no_alloc\ndef f :: ref mut Vec<ubyte> -> unit = \\v -> Bytes.extend_repeat_within 1 1 v\n0",
            "E1031",
        ),
        (
            "@no_trap\ndef f :: ref mut Vec<ubyte> -> unit = \\v -> Bytes.extend_repeat_within 1 1 v\n0",
            "E1031",
        ),
        (
            "let mut v: Vec<i8> = Vec.empty()\nBytes.extend_repeat_within 1 1 (ref mut v)",
            "E1003",
        ),
        (
            "let mut v: Vec<ubyte> = Vec.empty()\nref mut v |> Bytes.extend_repeat_within (Vec.len (ref v)) 1",
            "E1014",
        ),
    ] {
        let err = analyze(bad).expect_err(bad);
        assert_eq!(err.code, code, "{bad}\n{}", err.message);
    }

    // Unused code must not emit `@tz.bytes.repeat_*`.
    let unused = analyze("let xs: [ubyte] = [1, 2, 3]\nxs.length").unwrap();
    let unused_ir = llvm::emit_target(&unused, Entry::Library, false).unwrap();
    assert!(!unused_ir.contains("@tz.bytes.repeat"), "{unused_ir}");

    // Coexistence with Simd.swizzle, Array.copy_within, Array.fill, and float formatting (`numeric.ll`).
    let mix_src = r#"
def mix :: ref mut [ubyte..] -> ref mut Vec<ubyte> -> i8ux16 -> i8ux16 -> f64 -> string
fn mix buf out tbl idx num =
    Bytes.copy_within_repeat 4 3 19 buf
    Array.copy_within 0 2 4 buf
    Array.fill 0 2 7ubyte buf
    Bytes.extend_repeat_within 2 17 out
    let v = Simd.swizzle tbl idx
    let b = Simd.extract v 0
    $"{b}:{num}"

export def run_mix :: f64 -> i64 = \num ->
    let mut buf = new [ubyte](32, \_ -> 1ubyte)
    let mut out: Vec<ubyte> = Vec.with_cap 32
    Vec.push_mut 1ubyte (ref mut out)
    Vec.push_mut 2ubyte (ref mut out)
    let tbl: i8ux16 = Simd.splat 3ubyte
    let idx: i8ux16 = Simd.splat 0ubyte
    (mix (ref mut buf) (ref mut out) tbl idx num).length
"#;
    let mix_mod = analyze(mix_src).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let opts = |wasm, wasm_simd128| EmitOptions {
        entry: Entry::Library,
        wasm,
        wasm_simd128,
        debug_output: false,
        runtime_objects: false,
        allocator: Allocator::System,
        f16: F16Path::Soft,
    };

    // 1 & 2. All 5 native triples: AArch64 (`tbl1`) vs x86-64 generic SSE2 (`x86_simd == 0`) vs SSSE3 (`x86_simd == 1`).
    for triple in Triple::ALL {
        let platform = Platform::new(Some(triple));
        let _p = PlatformScope::enter(platform);
        if platform.aarch64() {
            let ir = llvm::emit_with_options(&mix_mod, opts(false, false)).unwrap();
            assert_eq!(
                ir,
                llvm::emit_with_options(&mix_mod, opts(false, false)).unwrap()
            );
            assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
            assert!(ir.contains("@llvm.aarch64.neon.tbl1.v16i8("), "{ir}");
            assert!(ir.contains("@tz.bytes.repeat_masks ="), "{ir}");
            assert!(ir.contains("@tz.bytes.repeat_rots ="), "{ir}");
            assert!(
                ir.contains("define internal void @tz.bytes.repeat_copy("),
                "{ir}"
            );
        } else {
            {
                let _s = NativeX86SimdScope::enter(0);
                let ir = llvm::emit_with_options(&mix_mod, opts(false, false)).unwrap();
                assert_eq!(
                    ir,
                    llvm::emit_with_options(&mix_mod, opts(false, false)).unwrap()
                );
                assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
                assert!(!ir.contains("@tz.bytes.repeat_masks"), "{ir}");
                assert!(ir.contains("alloca [48 x i8], align 16"), "{ir}");
                assert!(ir.contains("load <16 x i8>"), "{ir}");
            }
            {
                let _s = NativeX86SimdScope::enter(1);
                let ir = llvm::emit_with_options(&mix_mod, opts(false, false)).unwrap();
                assert_eq!(
                    ir,
                    llvm::emit_with_options(&mix_mod, opts(false, false)).unwrap()
                );
                assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
                assert!(ir.contains("@llvm.x86.ssse3.pshuf.b.128("), "{ir}");
                assert!(ir.contains("@tz.bytes.repeat_masks ="), "{ir}");
                assert!(ir.contains("@tz.bytes.repeat_rots ="), "{ir}");
            }
        }
    }

    // 3. WebAssembly scalar vs `simd128`
    let wasm_scalar = llvm::emit_with_options(&mix_mod, opts(true, false)).unwrap();
    assert_eq!(
        wasm_scalar,
        llvm::emit_with_options(&mix_mod, opts(true, false)).unwrap()
    );
    assert!(
        llvm::duplicate_declarations(&wasm_scalar).is_empty(),
        "{wasm_scalar}"
    );
    assert!(
        wasm_scalar.contains("alloca [48 x i8], align 16"),
        "{wasm_scalar}"
    );
    assert!(
        wasm_scalar.contains("@llvm.memcpy.p0.p0.i32("),
        "{wasm_scalar}"
    );
    assert!(
        wasm_scalar.contains("@llvm.memset.p0.i32("),
        "{wasm_scalar}"
    );

    let wasm_simd = llvm::emit_with_options(&mix_mod, opts(true, true)).unwrap();
    assert_eq!(
        wasm_simd,
        llvm::emit_with_options(&mix_mod, opts(true, true)).unwrap()
    );
    assert!(
        llvm::duplicate_declarations(&wasm_simd).is_empty(),
        "{wasm_simd}"
    );
    assert!(wasm_simd.contains("@llvm.wasm.swizzle("), "{wasm_simd}");
    assert!(
        wasm_simd.contains("@tz.bytes.repeat_masks ="),
        "{wasm_simd}"
    );
    assert!(wasm_simd.contains("@tz.bytes.repeat_rots ="), "{wasm_simd}");
}

/// D24: Exhaustive sweep over all `distance = 1 ..= 40` × all `count = 0 ..= 300` × unaligned
/// `target_index` (including exact-end slices with zero trailing room AND front/back canary bytes
/// verifying zero wild-copy overrun), `Bytes.extend_repeat_within` (both 0-alloc pre-reserved and
/// `@tz.realloc`-relocating growth), and out-of-bounds `BoundsCheck` traps leaving buffers
/// untouched, across Native, WASM scalar, and WASM `simd128` at `-O0` and `-O3`.
#[test]
fn d24_bytes_repeat_exhaustive_distances_counts_canaries_and_traps() {
    use std::fs;
    use std::path::Path;
    use std::process::Command;
    use tsuzuri::driver::{self, BuildOptions, Emit, OptLevel, Project};

    let source = r#"
@no_alloc @no_copy @terminates
def run_sweep_inner :: ref mut [ubyte..] -> ref mut [ubyte..] -> bool
fn run_sweep_inner actual expect =
    let mut ok = true
    for dist in 1 ..= 40 do
        for cnt in 0 ..= 300 do
            // Vary alignment (`0, 1, 3, 5` mod 8) and test both padded buffer with front/back canaries
            // and an exact-length subslice `[0 ..< target + cnt]` with zero trailing room.
            let pad = ((dist * 3 + cnt) &&& 3) + 3
            let target = pad + dist
            let exact_end = target + cnt
            let total = exact_end + 17
            for i in 0 ..< total do
                let b = (((i * 73 + dist * 19 + cnt * 7 + 0x5A) &&& 255) as ubyte)
                Array.write i b actual
                Array.write i b expect
            for k in 0 ..< cnt do
                let v = expect[target - dist + k]
                Array.write (target + k) v expect
            if ((dist + cnt) &&& 1) == 0 then
                // Padded slice: front `[0 ..< target]` and back `[exact_end ..< total]` act as canaries.
                Bytes.copy_within_repeat target dist cnt (ref mut actual[0 ..< total])
            else
                // Exact-end subslice: `[0 ..< exact_end]` has 0 slack bytes after `target + cnt`,
                // while `[exact_end ..< total]` in `actual` still catches any wild-copy overrun!
                Bytes.copy_within_repeat target dist cnt (ref mut actual[0 ..< exact_end])
            if ref actual[0 ..< total] != ref expect[0 ..< total] then
                ok = false
                break
        if !ok then break
    ok

def verify_repeat_sweep :: unit -> bool
fn verify_repeat_sweep _unit =
    // Max needed buffer: canary_front(7) + distance(40) + unaligned_pad(5) + count(300) + canary_back(19) = 371.
    let cap = 384
    let mut actual = new [ubyte](cap, \_ -> 0ubyte)
    let mut expect = new [ubyte](cap, \_ -> 0ubyte)
    let start = Alloc.snapshot ()
    let ok = run_sweep_inner (ref mut actual) (ref mut expect)
    let used = Alloc.since start
    ok && used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && used.bytes == 0

def verify_vec_repeat :: unit -> bool
fn verify_vec_repeat _unit =
    let mut ok = true
    // 1. Pre-reserved Vec<ubyte>: 0 allocations across all distances 1..=40 and counts 0..=300.
    let mut pre: Vec<ubyte> = Vec.with_cap 400
    let mut ref_buf = new [ubyte](400, \_ -> 0ubyte)
    let counts = [0, 1, 2, 3, 7, 8, 15, 16, 17, 31, 32, 33, 63, 64, 129, 300]
    let start = Alloc.snapshot ()
    for dist in 1 ..= 40 do
        for ci in 0 ..< counts.length do
            let cnt = counts[ci]
            Vec.clear_mut (ref mut pre)
            for i in 0 ..< dist do
                let b = (((i * 41 + dist * 13 + cnt) &&& 255) as ubyte)
                Vec.push_mut b (ref mut pre)
                Array.write i b (ref mut ref_buf)
            for k in 0 ..< cnt do
                let v = ref_buf[k]
                Array.write (dist + k) v (ref mut ref_buf)
            Bytes.extend_repeat_within dist cnt (ref mut pre)
            if Vec.as_slice (ref pre) != ref ref_buf[0 ..< dist + cnt] then
                ok = false
    let used = Alloc.since start
    if used.allocs != 0 || used.reallocs != 0 then ok = false

    // 2. Dynamic reallocation path (`capacity == 0` / tight capacity forcing `@tz.realloc` move)
    // across all distances 1..=40 and tricky counts.
    let dyn_counts = [1, 3, 15, 16, 17, 47, 130]
    for dist in 1 ..= 40 do
        for ci in 0 ..< dyn_counts.length do
            let cnt = dyn_counts[ci]
            let mut dyn_v: Vec<ubyte> = Vec.empty()
            for i in 0 ..< dist do
                let b = (((i * 97 + dist * 5 + 11) &&& 255) as ubyte)
                Vec.push_mut b (ref mut dyn_v)
                Array.write i b (ref mut ref_buf)
            for k in 0 ..< cnt do
                let v = ref_buf[k]
                Array.write (dist + k) v (ref mut ref_buf)
            Bytes.extend_repeat_within dist cnt (ref mut dyn_v)
            if Vec.as_slice (ref dyn_v) != ref ref_buf[0 ..< dist + cnt] then
                ok = false
        // `count == 0` after passing bounds check must not grow capacity.
        let mut zero_cap: Vec<ubyte> = Vec.with_cap dist
        for i in 0 ..< dist do
            Vec.push_mut (i as ubyte) (ref mut zero_cap)
        let cap_before = Vec.cap (ref zero_cap)
        Bytes.extend_repeat_within dist 0 (ref mut zero_cap)
        if Vec.cap (ref zero_cap) != cap_before || Vec.len (ref zero_cap) != dist then
            ok = false
    ok

export def run_all_checks :: own i64 -> i64
fn run_all_checks _seed =
    if verify_repeat_sweep () && verify_vec_repeat () then 1 else 0

// Exported probe for WASM linear-memory inspection on out-of-bounds traps: allocates a 16-byte
// sentinel pattern `[0xA1, 0xA2, ..., 0xB0]` and attempts an invalid write; memory must stay intact.
export def wasm_trap_probe :: own i64 -> own i64 -> own i64 -> i64
fn wasm_trap_probe target dist cnt =
    let mut buf = new [ubyte](16, \i -> (0xA1 + i) as ubyte)
    Bytes.copy_within_repeat target dist cnt (ref mut buf)
    buf[0] as i64

export def wasm_vec_trap_probe :: own i64 -> own i64 -> i64
fn wasm_vec_trap_probe dist cnt =
    let mut v: Vec<ubyte> = Vec.with_cap 16
    for i in 0 ..< 16 do
        Vec.push_mut ((0xC1 + i) as ubyte) (ref mut v)
    Bytes.extend_repeat_within dist cnt (ref mut v)
    Vec.len (ref v)

test "exhaustive distance 1..=40 x count 0..=300 repeat copy and canary check" =
    Test.is_true (verify_repeat_sweep ())

test "Vec extend_repeat_within 0-alloc and realloc safety" =
    Test.is_true (verify_vec_repeat ())
"#;

    let module = analyze(source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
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
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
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
    #[cfg(all(feature = "fast-backend", unix))]
    {
        let report = run_tests(
            &module,
            &TestOptions {
                target: Target::Native,
                optimization: 0,
                backend: tsuzuri::driver::Backend::Fast,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("fast-backend Native: {}: {}", e.code, e.message));
        assert_eq!(report.results.len(), 2);
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "fast-backend Native {}: {:?}\n{}",
                result.case.name,
                result.failure,
                result.output
            );
        }
    }

    // Out-of-bounds `BoundsCheck` traps across Native and WASM (`-O0` / `-O3`).
    let traps = r#"
test "empty slice traps even with count 0" =
    let mut b: [ubyte] = []
    Bytes.copy_within_repeat 0 1 0 (ref mut b)

test "distance == 0 traps" =
    let mut b: [ubyte] = [1, 2, 3, 4]
    Bytes.copy_within_repeat 2 0 1 (ref mut b)

test "negative distance traps" =
    let mut b: [ubyte] = [1, 2, 3, 4]
    Bytes.copy_within_repeat 2 (-1) 1 (ref mut b)

test "i64::MIN distance traps" =
    let mut b: [ubyte] = [1, 2, 3, 4]
    Bytes.copy_within_repeat 2 (-9223372036854775808) 1 (ref mut b)

test "negative count traps" =
    let mut b: [ubyte] = [1, 2, 3, 4]
    Bytes.copy_within_repeat 2 1 (-1) (ref mut b)

test "target_index < distance traps" =
    let mut b: [ubyte] = [1, 2, 3, 4]
    Bytes.copy_within_repeat 1 2 1 (ref mut b)

test "target_index + count > len traps" =
    let mut b: [ubyte] = [1, 2, 3, 4]
    Bytes.copy_within_repeat 2 1 3 (ref mut b)

test "i64::MAX target_index wraparound traps" =
    let mut b: [ubyte] = [1, 2, 3, 4]
    Bytes.copy_within_repeat 9223372036854775807 1 1 (ref mut b)

test "i64::MAX count wraparound traps" =
    let mut b: [ubyte] = [1, 2, 3, 4]
    Bytes.copy_within_repeat 2 1 9223372036854775807 (ref mut b)

test "Vec empty extend_repeat_within traps" =
    let mut v: Vec<ubyte> = Vec.empty()
    Bytes.extend_repeat_within 1 0 (ref mut v)

test "Vec distance == 0 extend_repeat_within traps" =
    let mut v = Vec.of_array [1ubyte, 2ubyte]
    Bytes.extend_repeat_within 0 1 (ref mut v)

test "Vec distance > len extend_repeat_within traps" =
    let mut v = Vec.of_array [1ubyte, 2ubyte]
    Bytes.extend_repeat_within 3 0 (ref mut v)

test "Vec negative count extend_repeat_within traps" =
    let mut v = Vec.of_array [1ubyte, 2ubyte]
    Bytes.extend_repeat_within 1 (-1) (ref mut v)
"#;
    let trap_mod = analyze(traps).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for (target, optimization) in [(Target::Native, 0), (Target::Wasm32, 3)] {
        let report = run_tests(
            &trap_mod,
            &TestOptions {
                target,
                optimization,
                trap_sources: vec![("Main".into(), traps.into())],
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        assert_eq!(report.results.len(), 13);
        for result in &report.results {
            assert!(
                result.failure.is_some(),
                "{target:?} -O{optimization} {} did not trap",
                result.case.name
            );
            if target == Target::Native {
                let combined = format!(
                    "{} {}",
                    result.failure.as_deref().unwrap_or_default(),
                    result.output
                );
                assert!(
                    combined.contains("index out of bounds"),
                    "{}: {combined:?}",
                    result.case.name
                );
            }
        }
    }

    // Also run the full sweep AND post-trap linear-memory immutability check on WASM `simd128`
    // (`@llvm.wasm.swizzle`) at both `-O0` and `-O3`!
    let scratch = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/scratch/d24_bytes_repeat");
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).unwrap();
    let main_path = scratch.join("Main.tz");
    fs::write(&main_path, format!("{source}\n0\n")).unwrap();
    let project = Project::load(&main_path).unwrap();
    let project_mod = project.analyze().unwrap();
    let wasm_configs = [
        ("simd_o0", OptLevel::O0, true, driver::Backend::Llvm),
        ("simd_o3", OptLevel::O3, true, driver::Backend::Llvm),
        #[cfg(all(
            feature = "fast-backend",
            not(all(target_os = "windows", target_arch = "aarch64"))
        ))]
        ("fast_wasm", OptLevel::O0, false, driver::Backend::Fast),
    ];
    for (tag, opt, simd, backend) in wasm_configs {
        let wasm_path = scratch.join(format!("repeat_{tag}.wasm"));
        driver::build(
            &project_mod,
            &project,
            &wasm_path,
            BuildOptions {
                emit: Emit::Wasm,
                target: Target::Wasm32,
                wasm_simd: simd,
                optimization: opt,
                backend,
                allocator: llvm::Allocator::Counting,
                cache: false,
                ..BuildOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("wasm {tag}: {}", e.message));

        let js = r#"
const fs = require("node:fs");
const assert = require("node:assert/strict");
const bytes = fs.readFileSync(process.argv[1]);
const mod = new WebAssembly.Module(bytes);
const inst = new WebAssembly.Instance(mod);
assert.equal(inst.exports.tz_run_all_checks(0n), 1n, "simd128 sweep failed");

function hasSentinel(mem, base) {
  const u8 = new Uint8Array(mem.buffer);
  for (let i = 0; i + 16 <= u8.length; i++) {
    let match = true;
    for (let k = 0; k < 16; k++) {
      if (u8[i + k] !== base + k) { match = false; break; }
    }
    if (match) return true;
  }
  return false;
}

for (const [t, d, c] of [
  [0n, 1n, 0n],
  [2n, 0n, 4n],
  [2n, -1n, 4n],
  [1n, 2n, 4n],
  [14n, 2n, 3n],
  [2n, 1n, -1n],
  [9223372036854775807n, 1n, 2n],
]) {
  const sub = new WebAssembly.Instance(mod);
  assert.throws(() => sub.exports.tz_wasm_trap_probe(t, d, c), WebAssembly.RuntimeError);
  assert.ok(hasSentinel(sub.exports.memory, 0xA1), `slice sentinel mutated on trap (${t}, ${d}, ${c})`);
}

for (const [d, c] of [
  [0n, 4n],
  [-1n, 4n],
  [17n, 0n],
  [2n, -1n],
  [9223372036854775807n, 1n],
]) {
  const sub = new WebAssembly.Instance(mod);
  assert.throws(() => sub.exports.tz_wasm_vec_trap_probe(d, c), WebAssembly.RuntimeError);
  assert.ok(hasSentinel(sub.exports.memory, 0xC1), `vec sentinel mutated on trap (${d}, ${c})`);
}
"#;
        let out = Command::new("node")
            .args(["-e", js, wasm_path.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "node wasm {tag} failed:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let _ = fs::remove_dir_all(&scratch);
}

/// PR60: owned `Bytes.append_u16_le`, `Bytes.append_u32_le`, `Bytes.append_u64_le`, and
/// `Bytes.repeat_within` lower directly to D18 unaligned LE word stores and D24 `@tz.bytes.repeat_copy`
/// across unaligned offsets (1, 3, 5, 7) and overlap distances (1..16) on Native and Wasm32 `-O0`/`-O3`.
#[test]
fn pr60_owned_bytes_word_append_and_repeat_within_ir_and_runtime() {
    let ir_source = r#"export def build_words :: i64u -> i64
fn build_words word =
    let out =
        Vec.with_cap 64
        |> Bytes.append_u16_le (word as i16u)
        |> Bytes.append_u32_le (word as i32u)
        |> Bytes.append_u64_le word
        |> Bytes.repeat_within 4 16
    Vec.len (ref out)
"#;
    let ir_module = tsuzuri::analyze_modules(&[("Main.tz", ir_source)])
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&ir_module, llvm::Entry::Library, wasm).unwrap();
        assert!(ir.contains("@tz.bytes.repeat_copy"), "{ir}");
        assert!(ir.contains("store i16 "), "{ir}");
        assert!(ir.contains("store i32 "), "{ir}");
        assert!(ir.contains("store i64 "), "{ir}");
        assert!(ir.contains(", align 1"), "{ir}");
    }

    let source = r#"test "owned append_u16_le u32_le u64_le at unaligned offsets 1 3 5 7 with zero alloc" =
    let mut ok = true
    for pad in [0, 1, 3, 5, 7] do
        let mut out: Vec<ubyte> = Vec.with_cap 64
        for i in 0 ..< pad do
            out = Vec.push_owned ((0xA0 + i) as ubyte) out
        let snap = Alloc.snapshot ()
        let out =
            out
            |> Bytes.append_u16_le 0i16u
            |> Bytes.append_u16_le 0x0102i16u
            |> Bytes.append_u32_le 1i32u
            |> Bytes.append_u32_le 0x01020304i32u
            |> Bytes.append_u64_le 0x0102030405060708i64u
        let used = Alloc.since snap
        let s = Vec.as_slice (ref out)
        ok = ok
            && used.allocs == 0 && used.reallocs == 0
            && s.length == pad + 20
            && Bytes.load_u16_le pad s == 0i16u
            && Bytes.load_u16_le (pad + 2) s == 0x0102i16u
            && s[pad + 2] == 2uy && s[pad + 3] == 1uy
            && Bytes.load_u32_le (pad + 4) s == 1i32u
            && Bytes.load_u32_le (pad + 8) s == 0x01020304i32u
            && s[pad + 8] == 4uy && s[pad + 11] == 1uy
            && Bytes.load_u64_le (pad + 12) s == 0x0102030405060708i64u
            && s[pad + 12] == 8uy && s[pad + 19] == 1uy
    Test.is_true ok

test "owned Bytes.repeat_within matches sequential copy for dist 1..16 and count 0" =
    let mut ok = true
    for dist in [1, 2, 3, 4, 7, 8, 15, 16] do
        for count in [0, 1, 5, 16, 33, 128] do
            let seed = new [ubyte](dist + 3, \i -> ((i * 29 + 5) & 255) as ubyte)
            let mut expected = Vec.of_array (Array.copy (ref seed))
            for _ in 0 ..< count do
                let b = expected[Vec.len (ref expected) - dist]
                expected = Vec.push_owned b expected
            let actual = Vec.of_array seed |> Bytes.repeat_within dist count
            ok = ok && Vec.to_array actual == Vec.to_array expected
    Test.is_true ok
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

    let traps = r#"test "repeat_within distance == 0 traps" =
    let _ = Vec.of_array [1uy, 2uy] |> Bytes.repeat_within 0 2
    ()

test "repeat_within distance > len traps" =
    let _ = Vec.of_array [1uy, 2uy] |> Bytes.repeat_within 3 1
    ()

test "repeat_within negative count traps" =
    let _ = Vec.of_array [1uy, 2uy] |> Bytes.repeat_within 1 (-1)
    ()
"#;
    let trap_mod = analyze(traps).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for (target, optimization) in [(Target::Native, 0), (Target::Wasm32, 3)] {
        let report = run_tests(
            &trap_mod,
            &TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        assert_eq!(report.results.len(), 3);
        for result in &report.results {
            assert!(
                result.failure.is_some(),
                "{target:?} -O{optimization} {} did not trap",
                result.case.name
            );
        }
    }
}
