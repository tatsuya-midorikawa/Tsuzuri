//! D18: `Bytes.load_u{16,32,64}_{le,be}` and `Bytes.store_*` read and write one unaligned word of a byte array.
//! The bytes are the last argument (a shared borrow for a load, an exclusive slice for a store), and each call is
//! one bounds check and one access. tests/features.mjs (`bytes`) runs them natively and on WebAssembly.
//! C16: `Bytes.push_*` append one word to a `Vec<ubyte>`, the last argument; tests/features.mjs (`vec_extend_words`)
//! runs them too.
//! D25: `Bytes.find_byte`, `find_byte_from`, `find_byte2`, `find_byte3`, `rfind_byte`, `find_slice` and `rfind_slice`
//! search the bytes, the last argument, without a bounds check, a trap or an allocation; tests/fixtures/bytes_search
//! compares them with references here and in tests/features.mjs (`bytes_search`).

use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::{analyze, llvm};

const SEARCHES: [&str; 7] = [
    "find_byte",
    "find_byte_from",
    "find_byte2",
    "find_byte3",
    "rfind_byte",
    "find_slice",
    "rfind_slice",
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
             Bytes.push_{name} (Vec.length (ref out) as {word}) (ref mut out)\n\
             ref mut out |> Bytes.push_{name} 2{word}\n\
             Bytes.push_{name} 3{word} out\n\
             (Bytes.load_{name} 2 (Vec.as_slice (ref out)) as i64) + Vec.length (ref out)"
        );
        analyze(&source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    }
    let source = "@no_trap @no_copy @terminates\ndef put :: own i64u -> ref mut Vec<ubyte> -> unit\nfn put word out =\n    Bytes.push_u64_be word out\n    Bytes.push_u32_le (word as i32u) out\n    Bytes.push_u16_be (word as i16u) out\nlet mut out: Vec<ubyte> = Vec.with_capacity 14\nput 1i64u (ref mut out)\nVec.length (ref out)";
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
            "let mut out: Vec<ubyte> = Vec.empty()\nref mut out |> Bytes.push_u16_be (Vec.length (ref out) as i16u)\n0",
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
    source.push_str("    Vec.length out\n");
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
    let source = "test \"pushes into reserved room allocate nothing\" =\n    let mut out: Vec<ubyte> = Vec.with_capacity 29\n    let start = Alloc.snapshot ()\n    Vec.push_mut 0xAA (ref mut out)\n    Bytes.push_u16_le 0x0102i16u (ref mut out)\n    Bytes.push_u16_be 0x0304i16u (ref mut out)\n    Bytes.push_u32_le 0x05060708i32u (ref mut out)\n    Bytes.push_u32_be 0x090A0B0Ci32u (ref mut out)\n    Bytes.push_u64_le 0x1112131415161718i64u (ref mut out)\n    Bytes.push_u64_be 0x2122232425262728i64u (ref mut out)\n    let used = Alloc.since start\n    let bytes = Vec.as_slice (ref out)\n    Test.is_true (used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && Vec.length (ref out) == 29 && Vec.capacity (ref out) == 29 && Bytes.load_u16_le 1 bytes == 0x0102i16u && Bytes.load_u16_be 3 bytes == 0x0304i16u && Bytes.load_u32_le 5 bytes == 0x05060708i32u && Bytes.load_u32_be 9 bytes == 0x090A0B0Ci32u && Bytes.load_u64_le 13 bytes == 0x1112131415161718i64u && Bytes.load_u64_be 21 bytes == 0x2122232425262728i64u && out[1] == 2 && out[2] == 1 && out[3] == 3 && out[28] == 0x28)\n\ntest \"one byte short grows once, on the last word\" =\n    let mut out: Vec<ubyte> = Vec.with_capacity 15\n    let start = Alloc.snapshot ()\n    Bytes.push_u64_le 1i64u (ref mut out)\n    let first = Alloc.since start\n    Bytes.push_u64_be 2i64u (ref mut out)\n    let used = Alloc.since start\n    Test.is_true (first.reallocs == 0 && used.allocs == 0 && used.reallocs == 1 && used.frees == 0 && Vec.capacity (ref out) == 30 && Vec.length (ref out) == 16 && out[0] == 1 && out[7] == 0 && out[8] == 0 && out[15] == 2)\n";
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
                  let a = Bytes.find_byte 108 (ref xs) |> Maybe.default_value (-1)\n\
                  let b = Bytes.find_byte_from 3 xs[2] (ref xs[1..]) |> Maybe.default_value (-1)\n\
                  let c = ref xs |> Bytes.find_byte2 13 10 |> Maybe.default_value (-1)\n\
                  let d = Bytes.find_byte3 1 2 105 fixed |> Maybe.default_value (-1)\n\
                  let e = Bytes.rfind_byte 108 xs |> Maybe.default_value (-1)\n\
                  let f = Bytes.find_slice (ref crlf) (ref xs) |> Maybe.default_value (-1)\n\
                  let g = ref xs |> Bytes.rfind_slice (ref xs[2 ..< 4]) |> Maybe.default_value (-1)\n\
                  a + b + c + d + e + f + g";
    analyze(source).unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    for source in [
        "pure def line_end :: ref [ubyte] -> i64\nfn line_end bytes = Maybe.default_value (-1) (Bytes.find_byte2 13 10 bytes)\nlet xs: [ubyte] = [1, 13]\nline_end (ref xs)",
        "@no_alloc @no_copy @no_trap @terminates\ndef positions :: ref [ubyte] -> ref [ubyte] -> i64\nfn positions needle bytes =\n    let found = \\result -> Maybe.default_value (-1) result\n    found (Bytes.find_byte 1 bytes) + found (Bytes.find_byte_from 2 1 bytes) + found (Bytes.find_byte2 1 2 bytes) + found (Bytes.find_byte3 1 2 3 bytes) + found (Bytes.rfind_byte 1 bytes) + found (Bytes.find_slice needle bytes) + found (Bytes.rfind_slice needle bytes)\nlet xs: [ubyte] = [1, 2, 3]\npositions (ref xs[1..]) (ref xs)",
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
            "let xs: [ubyte] = [1, 2]\nBytes.find_byte (ref xs) 1ubyte",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nBytes.find_byte 1i64 (ref xs)",
            "E1003",
        ),
        (
            "let xs: [i8] = [1, 2]\nBytes.rfind_byte 1 (ref xs)",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nBytes.find_byte_from 1i32 1 (ref xs)",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [1, 2]\nlet ns: [i64] = [1]\nBytes.find_slice (ref ns) (ref xs)",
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
                  let found = \\result -> Maybe.default_value (-1) result\n    \
                  found (Bytes.find_byte 1 bytes) + found (Bytes.find_byte_from 2 1 bytes) + found (Bytes.find_byte2 1 2 bytes) + found (Bytes.find_byte3 1 2 3 bytes) + found (Bytes.rfind_byte 1 bytes) + found (Bytes.find_slice needle bytes) + found (Bytes.rfind_slice needle bytes)\n";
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
    for name in ["find_slice", "rfind_slice"] {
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
    let a = Maybe.default_value 0 (Bytes.parse_i64_ascii bytes)
    let b = Maybe.default_value 0i64u (Bytes.parse_u64_ascii bytes)
    let c = Maybe.default_value 0i64u (Bytes.parse_u64_hex_ascii bytes)
    let d = match Bytes.read_i64_ascii 0 bytes with | Maybe.Some (v, n) -> v + n | Maybe.None -> 0
    let e = match Bytes.read_u64_ascii 0 bytes with | Maybe.Some (v, n) -> (v as i64) + n | Maybe.None -> 0
    let f = match Bytes.read_u64_hex_ascii 0 bytes with | Maybe.Some (v, n) -> (v as i64) + n | Maybe.None -> 0
    let g = Bytes.ascii_digits_i64 a + Bytes.ascii_digits_u64 b + Bytes.ascii_hex_digits_u64 c
    a + (b as i64) + (c as i64) + d + e + f + g

@no_alloc @no_copy @terminates
def check_write :: own i64 -> own i64u -> ref mut [ubyte..] -> i64
fn check_write signed_val unsigned_val target =
    let p1 = Bytes.write_i64_ascii 0 signed_val target
    let p2 = Bytes.write_u64_ascii p1 unsigned_val target
    let p3 = Bytes.write_u64_hex_lower_ascii p2 unsigned_val target
    Bytes.write_u64_hex_upper_ascii p3 unsigned_val target

export def entry :: own i64 -> i64
fn entry seed =
    let mut buf = new [ubyte](80, \_ -> 48ubyte)
    let p = check_write seed (seed as i64u) (ref mut buf)
    let p_pipe = ref mut buf |> Bytes.write_u64_hex_upper_ascii 0 (seed as i64u)
    let fixed: [ubyte; 4] = FixedArray.init (\_ -> 49ubyte)
    let from_fixed = Bytes.parse_i64_ascii fixed |> Maybe.default_value 0
    let from_slice = ref buf[0 ..< 1] |> Bytes.parse_i64_ascii |> Maybe.default_value 0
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
            "let mut buf: [ubyte] = [0, 0]\nBytes.write_i64_ascii (ref mut buf) 0 1\n0",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [49]\nBytes.read_i64_ascii (ref xs) 0",
            "E1003",
        ),
        (
            "let xs: [ubyte] = [49]\nBytes.write_u64_ascii 0 1i64u (ref xs)\n0",
            "E1003",
        ),
        (
            "let mut buf: [ubyte] = [0, 0]\nBytes.write_u64_ascii 0 1 (ref mut buf)\n0",
            "E1003",
        ),
        (
            "@no_trap\ndef w :: ref mut [ubyte..] -> i64\nfn w b = Bytes.write_i64_ascii 0 1 b\n0",
            "E1031",
        ),
        (
            "@no_trap\ndef w :: ref mut [ubyte..] -> i64\nfn w b = Bytes.write_u64_ascii 0 1i64u b\n0",
            "E1031",
        ),
        (
            "@no_trap\ndef w :: ref mut [ubyte..] -> i64\nfn w b = Bytes.write_u64_hex_lower_ascii 0 1i64u b\n0",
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
/// natively and on WebAssembly at `-O0` and `-O3`, and match `to_string`/format across all widths.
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
    let p_min = Bytes.parse_i64_ascii (ref s_min)
    let p_max = Bytes.parse_i64_ascii (ref s_max)
    let p_umax = Bytes.parse_u64_ascii (ref s_umax)
    let p_hex = Bytes.parse_u64_hex_ascii (ref s_hex)
    let r_i = Bytes.read_i64_ascii 2 (ref s_stream)
    let r_u = Bytes.read_u64_ascii 8 (ref s_stream)
    let r_h = Bytes.read_u64_hex_ascii 15 (ref s_stream)
    let d_i = Bytes.ascii_digits_i64 (-9223372036854775808)
    let d_u = Bytes.ascii_digits_u64 18446744073709551615i64u
    let d_h = Bytes.ascii_hex_digits_u64 18446744073709551615i64u
    let n1 = Bytes.write_i64_ascii 0 (-9223372036854775808) (ref mut buf)
    let n2 = Bytes.write_u64_ascii n1 18446744073709551615i64u (ref mut buf)
    let n3 = Bytes.write_u64_hex_lower_ascii n2 3735928559i64u (ref mut buf)
    let n4 = Bytes.write_u64_hex_upper_ascii n3 3735928559i64u (ref mut buf)
    let round_min = Bytes.parse_i64_ascii (ref buf[0 ..< n1])
    let round_umax = Bytes.parse_u64_ascii (ref buf[n1 ..< n2])
    let round_lo = Bytes.parse_u64_hex_ascii (ref buf[n2 ..< n3])
    let round_hi = Bytes.parse_u64_hex_ascii (ref buf[n3 ..< n4])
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
