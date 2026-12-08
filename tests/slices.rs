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
                .find(|text| text.contains("define internal fastcc %tz.array @tz.fn.Main.copy("))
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

#[test]
fn a44_slice_rest_patterns_borrows_and_byte_string_static_codegen() {
    // 1. Owned `[T]`, `ref [T]`, `ref fixed[0..]`, `ref mut [T..]`, OR patterns, and `const def`.
    let ok_src = r#"@no_alloc
def parse_cli :: ref [string] -> i64 = \args ->
    match args with
    | ["--port", p, ..rest] -> p.length * 100 + rest.length
    | [..init, "--help"] -> init.length * 10 + 1
    | [first, ..mid, last] -> first.length + mid.length * 10 + last.length
    | [single] -> single.length
    | [] -> 0

@no_alloc
def probe_byte_lit :: ref [ubyte] -> bool = \line ->
    Bytes.starts_with "PING\r\n"B line

def owned_ping :: unit -> [ubyte] = \() ->
    "PING\r\n"B

const def const_proto :: [ubyte] -> i64 = \frame ->
    match frame with
    | "OK"B -> 100
    | ['+'B, ..payload, '\r'B, '\n'B] -> payload.length as i64
    | _ -> -1

const C_OK: i64 = const_proto "OK"B
const C_SIMPLE: i64 = const_proto "+PONG\r\n"B
const C_RAW: [ubyte] = "OK"B

def anon_fixed :: ([ubyte; 2] | string) -> i64 = \v ->
    match v with
    | :? [ubyte; 2] as b -> b[0] as i64 + b[1] as i64
    | :? string as s -> s.length

def test_views :: unit -> i64 = \() ->
    let fixed: [i64; 4] = [10, 20, 30, 40]
    let a = match ref fixed[0..] with
        | [h, ..mid, t] -> h + mid.length + t
        | _ -> 0
    let mut buf = [1, 2, 3, 4]
    let view: ref mut [i64..] = ref mut buf[0..]
    let b = match view with
        | [0, ..rest] | [1, 2, ..rest] -> rest[0] + rest.length
        | _ -> 0
    Array.write 0 9 (ref mut buf[0..])
    let c = if probe_byte_lit "PING\r\n!\n"B && !probe_byte_lit (ref C_RAW) then 1 else 0
    a + b + buf[0] + c + C_OK + C_SIMPLE + C_RAW.length + anon_fixed "OK"B + (owned_ping ()).length

test_views ()
"#;
    let module = analyze(ok_src).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert!(module.warnings.is_empty(), "{:?}", module.warnings);
    for (wasm, width) in [(false, "i64"), (true, "i32")] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        // Static `[6 x i8]` constant emitted, and `owned_ping` uses one `@llvm.memcpy` instead of 6 `store i8`s!
        assert!(
            ir.contains("private unnamed_addr constant [6 x i8] c\"\\50\\49\\4E\\47\\0D\\0A\""),
            "{ir}"
        );
        let body = ir
            .split("\n}\n")
            .find(|text| text.contains("@tz.fn.Main.owned_ping("))
            .unwrap_or_else(|| panic!("no owned_ping\n{ir}"));
        let memcpy = format!("call void @llvm.memcpy.p0.p0.{width}(");
        assert_eq!(body.matches(&memcpy).count(), 1, "{body}");
        assert!(!body.contains("store i8 "), "{body}");
    }

    // 2. Borrow safety: escaping `rest` from a temporary scrutinee -> E1013; mutating owner while `rest` lives -> E1014.
    for (bad, expected_code) in [
        (
            "def make :: unit -> [i64] = \\() -> [1, 2, 3]\nlet empty: [i64] = []\nlet escaped = match make () with | [_, ..tail] -> tail | [] -> ref empty\nescaped.length\n",
            "E1013",
        ),
        (
            "let mut xs = [1, 2, 3]\nmatch xs with\n| [_, ..tail] ->\n    xs = [9]\n    tail.length\n| [] -> 0\n",
            "E1014",
        ),
        (
            "def f :: [i64; 3] -> i64 = \\v -> match v with | [a, ..rest] -> a + rest.length | [] -> 0\n0\n",
            "E1020",
        ),
    ] {
        let err = analyze(bad).expect_err(bad);
        assert_eq!(err.code, expected_code, "{bad}\n{}", err.message);
    }

    // 3. Edition 2026 shared-borrow temporary coercion on `"..."B`.
    tsuzuri::analyze_with_edition(
        "def f :: ref [ubyte] -> i64\nfn f b = b.length\nf \"PING\\r\\n\"B\n",
        tsuzuri::syntax::Edition::E2026,
    )
    .unwrap();
}
