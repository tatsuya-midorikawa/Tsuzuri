//! D18: `Bytes.load_u{16,32,64}_{le,be}` and `Bytes.store_*` read and write one unaligned word of a byte array.
//! The bytes are the last argument (a shared borrow for a load, an exclusive slice for a store), and each call is
//! one bounds check and one access. tests/features.mjs (`bytes`) runs them natively and on WebAssembly.

use tsuzuri::{analyze, llvm};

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
