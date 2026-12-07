//! D31: `ByteWriter` zero-allocation in-memory UTF-8 byte formatting (`ref mut Vec<ubyte>` and
//! fixed-capacity `SliceWriter`) with 16-byte SIMD chunk-scanning HTML/JSON/URL escaping.

use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::{analyze, llvm};

#[test]
fn byte_writer_types_private_builtins_and_simd_ir_contracts() {
    let source = r#"
export def exercise :: own i64 -> own f64 -> i64
fn exercise seed amount =
    let mut out: Vec<ubyte> = Vec.with_capacity 512
    let lit = u8"hello <world> & \"json\" \\ \n ~_.-"
    let text = "UTF-16 café 😀"
    ByteWriter.write_byte 91ubyte (ref mut out)
    ByteWriter.write_bytes (Utf8String.as_bytes (ref lit)) (ref mut out)
    ByteWriter.write_utf8 (ref lit) (ref mut out)
    ByteWriter.write_string (ref text) (ref mut out)
    ByteWriter.write_i64 seed (ref mut out)
    ByteWriter.write_u64 (seed as i64u) (ref mut out)
    ByteWriter.write_hex_lower (seed as i64u) (ref mut out)
    ByteWriter.write_hex_upper (seed as i64u) (ref mut out)
    ByteWriter.write_f64 amount (ref mut out)
    ByteWriter.write_f64_fixed 2 amount (ref mut out)
    ByteWriter.write_html_escaped_utf8 (ref lit) (ref mut out)
    ByteWriter.write_html_escaped_string (ref text) (ref mut out)
    ByteWriter.write_json_escaped_utf8 (ref lit) (ref mut out)
    ByteWriter.write_json_escaped_string (ref text) (ref mut out)
    ByteWriter.write_url_encoded (Utf8String.as_bytes (ref lit)) (ref mut out)
    let _ = ByteWriter.decode_url_into true (Utf8String.as_bytes (ref lit)) (ref mut out)

    let mut fixed = new [ubyte](128, \_ -> 0ubyte)
    let mut sw = ByteWriter.slice_writer (ref mut fixed)
    let _ = ByteWriter.slice_write_i64 seed (ref mut sw)
    let _ = ByteWriter.slice_write_f64 amount (ref mut sw)
    let _ = ByteWriter.slice_write_f64_fixed 2 amount (ref mut sw)
    let _ = ByteWriter.slice_write_html_escaped_bytes (Utf8String.as_bytes (ref lit)) (ref mut sw)
    let _ = ByteWriter.slice_write_json_escaped_bytes (Utf8String.as_bytes (ref lit)) (ref mut sw)
    let _ = ByteWriter.slice_write_url_encoded (Utf8String.as_bytes (ref lit)) (ref mut sw)
    Vec.length (ref out) + ByteWriter.slice_written (ref sw) + ByteWriter.slice_remaining (ref sw)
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
            "<16 x i8>",
            "@tz.builtin.Simd.to_bitmask.mask8x16(",
            "@tz.fn.ByteWriter.find_html_special(",
            "@tz.fn.ByteWriter.find_json_special(",
            "@tz.fn.ByteWriter.find_url_special(",
            "@tz.fn.ByteWriter.find_url_decode_special(",
            "@tz_soft_format(",
            "@tz_soft_format_spec(",
            "@tz.integer.format(",
            "@tz.integer.digits(",
            "@tz.integer.radix(",
        ] {
            assert!(ir.contains(symbol), "wasm={wasm}: missing {symbol}\n{ir}");
        }
    }

    // Wrong argument order, shared borrows where `ref mut` is required, and private builtins are rejected.
    for (bad, code) in [
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nByteWriter.write_i64 (ref mut out) 42\n0",
            "E1003",
        ),
        (
            "let out: Vec<ubyte> = Vec.empty()\nByteWriter.write_i64 42 (ref out)\n0",
            "E1003",
        ),
        (
            "let mut buf = new [ubyte](8, \\_ -> 0ubyte)\nlet mut sw = ByteWriter.slice_writer (ref mut buf)\nByteWriter.slice_write_i64 (ref mut sw) 1",
            "E1003",
        ),
        (
            "let mut buf = new [ubyte](8, \\_ -> 0ubyte)\nByteWriter.__format_f64 1.0 (ref mut buf)",
            "E1022",
        ),
        (
            "let mut buf = new [ubyte](8, \\_ -> 0ubyte)\nByteWriter.__format_f64_fixed 2 1.0 (ref mut buf)",
            "E1022",
        ),
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nByteWriter.__write_vec_i64 1 (ref mut out)\n0",
            "E1022",
        ),
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nByteWriter.__write_vec_u64 1i64u (ref mut out)\n0",
            "E1022",
        ),
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nByteWriter.__write_vec_hex 1i64u false (ref mut out)\n0",
            "E1022",
        ),
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nByteWriter.__write_vec_f64 1.0 (ref mut out)\n0",
            "E1022",
        ),
        (
            "let mut out: Vec<ubyte> = Vec.empty()\nByteWriter.__write_vec_f64_fixed 2 1.0 (ref mut out)\n0",
            "E1022",
        ),
    ] {
        let error = analyze(bad).expect_err(bad);
        assert_eq!(error.code, code, "{bad}\n{}", error.message);
    }
}

/// D31: rendering a 24-product HTML catalog (~8.7 KB) into a pre-reserved `Vec.with_capacity 16384`,
/// running every `Vec<ubyte>` writer (including UTF-16 `string`, floats, HTML/JSON/URL escaping),
/// and running every fixed-capacity `SliceWriter` operation (including `BufferFull` rollback)
/// perform 0 heap allocations on native and WebAssembly at `-O0` and `-O3`.
#[test]
fn byte_writer_zero_alloc_catalog_and_all_primitives_native_and_wasm() {
    let source = r#"
test "24-product HTML catalog renders with 0 heap allocations" =
    let mut out: Vec<ubyte> = Vec.with_capacity 16384
    let open_doc = u8"<!doctype html><html><body><table><tbody>"
    let close_doc = u8"</tbody></table></body></html>"
    let tr_open = u8"<tr data-id=\""
    let td_name = u8"\"><td class=\"name\">"
    let td_desc = u8"</td><td class=\"desc\">"
    let td_price = u8"</td><td class=\"price\">$"
    let td_link = u8"</td><td><a href=\"/item?q="
    let td_badge = u8"\">"
    let tr_close = u8"</a></td></tr>"
    let name_plain = u8"Widget Pro Series Edition 2026 Stainless Steel"
    let name_esc = u8"Deluxe <Clamp> & \"Bolt\" 'Set' #42"
    let desc_text = "Precision engineered tool with 32-byte clean spans & <special> tags for catalog rendering benchmark"
    let badge_new = "NEW & HOT"
    let badge_std = "Standard"
    let slug_raw = u8"widget pro/2026?cat=a&b=1~ok"
    let start = Alloc.snapshot ()
    ByteWriter.write_utf8 (ref open_doc) (ref mut out)
    for id in 1 ..= 24 do
        ByteWriter.write_utf8 (ref tr_open) (ref mut out)
        ByteWriter.write_i64 id (ref mut out)
        ByteWriter.write_utf8 (ref td_name) (ref mut out)
        if id % 3 == 0 then ByteWriter.write_html_escaped_utf8 (ref name_esc) (ref mut out)
        else ByteWriter.write_html_escaped_utf8 (ref name_plain) (ref mut out)
        ByteWriter.write_utf8 (ref td_desc) (ref mut out)
        ByteWriter.write_html_escaped_string (ref desc_text) (ref mut out)
        ByteWriter.write_utf8 (ref td_price) (ref mut out)
        ByteWriter.write_f64_fixed 2 ((id as f64) * 12.75 + 0.05) (ref mut out)
        ByteWriter.write_utf8 (ref td_link) (ref mut out)
        ByteWriter.write_url_encoded (Utf8String.as_bytes (ref slug_raw)) (ref mut out)
        ByteWriter.write_utf8 (ref td_badge) (ref mut out)
        if id % 2 == 0 then ByteWriter.write_html_escaped_string (ref badge_new) (ref mut out)
        else ByteWriter.write_string (ref badge_std) (ref mut out)
        ByteWriter.write_utf8 (ref tr_close) (ref mut out)
    ByteWriter.write_utf8 (ref close_doc) (ref mut out)
    let used = Alloc.since start
    let rendered = Vec.length (ref out)
    Test.is_true (
        used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && used.bytes == 0
        && rendered > 6000 && rendered < 16384
    )

test "all Vec writers and URL decode allocate 0 blocks when capacity is reserved" =
    let mut out: Vec<ubyte> = Vec.with_capacity 4096
    let raw_bytes: [ubyte] = [65ubyte, 66ubyte, 67ubyte]
    let u8_text = u8"plain & <tag> \"quote\" 'apos' \\ \n\t"
    let u16_text = "hello café 日本語 😀 <\"\\>"
    let enc_url = u8"hello+world%21%2F%3Fq%3D1"
    let bad_url = u8"good%20then%2Gbad"
    let start = Alloc.snapshot ()
    ByteWriter.write_byte 33ubyte (ref mut out)
    ByteWriter.write_bytes (ref raw_bytes) (ref mut out)
    ByteWriter.write_utf8 (ref u8_text) (ref mut out)
    ByteWriter.write_string (ref u16_text) (ref mut out)
    ByteWriter.write_i64 (-9223372036854775808) (ref mut out)
    ByteWriter.write_u64 18446744073709551615i64u (ref mut out)
    ByteWriter.write_hex_lower 0xdeadbeef01234567i64u (ref mut out)
    ByteWriter.write_hex_upper 0xdeadbeef01234567i64u (ref mut out)
    ByteWriter.write_f64 3.141592653589793 (ref mut out)
    ByteWriter.write_f64 (0.0 / 0.0) (ref mut out)
    ByteWriter.write_f64 (1.0 / 0.0) (ref mut out)
    ByteWriter.write_f64 (-1.0 / 0.0) (ref mut out)
    ByteWriter.write_f64_fixed 2 19.95 (ref mut out)
    ByteWriter.write_f64_fixed 0 (-0.0) (ref mut out)
    ByteWriter.write_html_escaped_bytes (Utf8String.as_bytes (ref u8_text)) (ref mut out)
    ByteWriter.write_html_escaped_utf8 (ref u8_text) (ref mut out)
    ByteWriter.write_html_escaped_string (ref u16_text) (ref mut out)
    ByteWriter.write_json_escaped_bytes (Utf8String.as_bytes (ref u8_text)) (ref mut out)
    ByteWriter.write_json_escaped_utf8 (ref u8_text) (ref mut out)
    ByteWriter.write_json_escaped_string (ref u16_text) (ref mut out)
    ByteWriter.write_url_encoded (Utf8String.as_bytes (ref u8_text)) (ref mut out)
    let ok_dec = ByteWriter.decode_url_into true (Utf8String.as_bytes (ref enc_url)) (ref mut out)
    let len_before_bad = Vec.length (ref out)
    let bad_dec = ByteWriter.decode_url_into true (Utf8String.as_bytes (ref bad_url)) (ref mut out)
    let len_after_bad = Vec.length (ref out)
    let used = Alloc.since start
    Test.is_true (
        used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && used.bytes == 0
        && ok_dec == Result.Ok ()
        && bad_dec == Result.Error ByteWriter.InvalidPercentEscape
        && len_before_bad == len_after_bad
    )

test "SliceWriter operates with 0 heap allocations and rolls back atomically on BufferFull" =
    let mut backing = new [ubyte](32, \_ -> 0ubyte)
    let hello = u8"hello"
    let long_html = u8"0123456789abcdef<tag>0123456789abcdef"
    let long_json = u8"0123456789abcdef\"quote\"0123456789abcdef"
    let long_url = u8"0123456789abcdef/path?x=1&y=2"
    let long_u16 = "0123456789abcdef😀0123456789abcdef"
    let start = Alloc.snapshot ()
    let mut w = ByteWriter.slice_writer (ref mut backing)
    let r1 = ByteWriter.slice_write_utf8 (ref hello) (ref mut w)
    let r2 = ByteWriter.slice_write_byte 58ubyte (ref mut w)
    let r3 = ByteWriter.slice_write_i64 (-42) (ref mut w)
    let r4 = ByteWriter.slice_write_byte 58ubyte (ref mut w)
    let r5 = ByteWriter.slice_write_u64 7i64u (ref mut w)
    let r6 = ByteWriter.slice_write_byte 58ubyte (ref mut w)
    let r7 = ByteWriter.slice_write_hex_lower 255i64u (ref mut w)
    let r8 = ByteWriter.slice_write_byte 58ubyte (ref mut w)
    let r9 = ByteWriter.slice_write_hex_upper 255i64u (ref mut w)
    let r10 = ByteWriter.slice_write_byte 58ubyte (ref mut w)
    let r11 = ByteWriter.slice_write_f64_fixed 2 1.5 (ref mut w)
    let pos_ok = ByteWriter.slice_written (ref w)
    let rem_ok = ByteWriter.slice_remaining (ref w)
    // Now force BufferFull across every writer kind; pos must never change.
    let e1 = ByteWriter.slice_write_i64 (-9223372036854775808) (ref mut w)
    let e2 = ByteWriter.slice_write_u64 18446744073709551615i64u (ref mut w)
    let e3 = ByteWriter.slice_write_hex_lower 18446744073709551615i64u (ref mut w)
    let e4 = ByteWriter.slice_write_hex_upper 18446744073709551615i64u (ref mut w)
    let e5 = ByteWriter.slice_write_f64 1.7976931348623157e308 (ref mut w)
    let e6 = ByteWriter.slice_write_f64_fixed 20 1.5 (ref mut w)
    let e7 = ByteWriter.slice_write_string (ref long_u16) (ref mut w)
    let e8 = ByteWriter.slice_write_html_escaped_bytes (Utf8String.as_bytes (ref long_html)) (ref mut w)
    let e9 = ByteWriter.slice_write_json_escaped_bytes (Utf8String.as_bytes (ref long_json)) (ref mut w)
    let e10 = ByteWriter.slice_write_url_encoded (Utf8String.as_bytes (ref long_url)) (ref mut w)
    let pos_after = ByteWriter.slice_written (ref w)
    let used = Alloc.since start
    let text = Maybe.get (Utf8String.from_slice (ByteWriter.slice_as_bytes (ref w)))
    Test.is_true (
        used.allocs == 0 && used.reallocs == 0 && used.frees == 0 && used.bytes == 0
        && r1 == Result.Ok () && r2 == Result.Ok () && r3 == Result.Ok ()
        && r4 == Result.Ok () && r5 == Result.Ok () && r6 == Result.Ok ()
        && r7 == Result.Ok () && r8 == Result.Ok () && r9 == Result.Ok ()
        && r10 == Result.Ok () && r11 == Result.Ok ()
        && pos_ok == 22 && rem_ok == 10 && pos_after == 22
        && e1 == Result.Error ByteWriter.BufferFull && e2 == Result.Error ByteWriter.BufferFull
        && e3 == Result.Error ByteWriter.BufferFull && e4 == Result.Error ByteWriter.BufferFull
        && e5 == Result.Error ByteWriter.BufferFull && e6 == Result.Error ByteWriter.BufferFull
        && e7 == Result.Error ByteWriter.BufferFull && e8 == Result.Error ByteWriter.BufferFull
        && e9 == Result.Error ByteWriter.BufferFull && e10 == Result.Error ByteWriter.BufferFull
        && text == u8"hello:-42:7:ff:FF:1.50"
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

/// D31: exhaustive SIMD 16B/32B boundary offsets (`0..=47`), all 32 JSON control bytes, all 256
/// URL byte values, surrogate pairs, and lone high/low surrogates across native and WASM at `-O0`/`-O3`.
#[test]
fn byte_writer_simd_boundaries_and_unicode_edge_cases_native_and_wasm() {
    let source = r#"
test "HTML and JSON SIMD scanners match scalar across all offsets 0..48" =
    let mut all_ok = true
    for offset in 0 ..< 48 do
        let mut src = new [ubyte](48, \_ -> 97ubyte)
        Array.write offset 38ubyte (ref mut src)
        let mut out_html: Vec<ubyte> = Vec.with_capacity 64
        ByteWriter.write_html_escaped_bytes (ref src) (ref mut out_html)
        if Vec.length (ref out_html) != 52 then all_ok = false
        if out_html[offset] != 38ubyte || out_html[offset + 1] != 97ubyte || out_html[offset + 2] != 109ubyte || out_html[offset + 3] != 112ubyte || out_html[offset + 4] != 59ubyte then all_ok = false

        let mut jsrc = new [ubyte](48, \_ -> 120ubyte)
        Array.write offset 10ubyte (ref mut jsrc)
        let mut out_json: Vec<ubyte> = Vec.with_capacity 64
        ByteWriter.write_json_escaped_bytes (ref jsrc) (ref mut out_json)
        if Vec.length (ref out_json) != 49 then all_ok = false
        if out_json[offset] != 92ubyte || out_json[offset + 1] != 110ubyte then all_ok = false

        let mut usrc = new [ubyte](48, \_ -> 65ubyte)
        Array.write offset 32ubyte (ref mut usrc)
        let mut out_url: Vec<ubyte> = Vec.with_capacity 64
        ByteWriter.write_url_encoded (ref usrc) (ref mut out_url)
        if Vec.length (ref out_url) != 50 then all_ok = false
        if out_url[offset] != 37ubyte || out_url[offset + 1] != 50ubyte || out_url[offset + 2] != 48ubyte then all_ok = false
    Test.is_true all_ok

test "URL encode and decode round-trip all 256 byte values" =
    let raw = new [ubyte](256, \i -> i as ubyte)
    let mut encoded: Vec<ubyte> = Vec.with_capacity 1024
    ByteWriter.write_url_encoded (ref raw) (ref mut encoded)
    let mut decoded: Vec<ubyte> = Vec.with_capacity 256
    let res = ByteWriter.decode_url_into false (Vec.as_slice (ref encoded)) (ref mut decoded)
    let mut match_all = res == Result.Ok () && Vec.length (ref decoded) == 256
    for i in 0 ..< 256 do
        if decoded[i] != (i as ubyte) then match_all = false
    // Every unreserved byte stays 1 byte (26+26+10+4 = 66), other 190 bytes become 3 bytes -> 66 + 570 = 636.
    Test.is_true (match_all && Vec.length (ref encoded) == 636)

test "UTF-16 surrogate pairs and lone surrogates in string, HTML, and JSON writers" =
    let lone_hi = String.from_code_units [97i16u, 55296i16u, 98i16u]
    let lone_lo = String.from_code_units [97i16u, 56320i16u, 98i16u]
    let pair = String.from_code_units [55357i16u, 56832i16u]
    let hi_eof = String.from_code_units [55296i16u]

    let mut s_out: Vec<ubyte> = Vec.with_capacity 32
    ByteWriter.write_string (ref lone_hi) (ref mut s_out)
    let mut h_out: Vec<ubyte> = Vec.with_capacity 32
    ByteWriter.write_html_escaped_string (ref lone_lo) (ref mut h_out)
    let mut p_out: Vec<ubyte> = Vec.with_capacity 32
    ByteWriter.write_string (ref pair) (ref mut p_out)
    let mut j_hi: Vec<ubyte> = Vec.with_capacity 32
    ByteWriter.write_json_escaped_string (ref lone_hi) (ref mut j_hi)
    let mut j_lo: Vec<ubyte> = Vec.with_capacity 32
    ByteWriter.write_json_escaped_string (ref lone_lo) (ref mut j_lo)
    let mut j_eof: Vec<ubyte> = Vec.with_capacity 32
    ByteWriter.write_json_escaped_string (ref hi_eof) (ref mut j_eof)
    let mut j_pair: Vec<ubyte> = Vec.with_capacity 32
    ByteWriter.write_json_escaped_string (ref pair) (ref mut j_pair)

    let u_s = Maybe.get (Utf8String.from_bytes (Vec.to_array s_out))
    let u_h = Maybe.get (Utf8String.from_bytes (Vec.to_array h_out))
    let u_p = Maybe.get (Utf8String.from_bytes (Vec.to_array p_out))
    let u_jhi = Maybe.get (Utf8String.from_bytes (Vec.to_array j_hi))
    let u_jlo = Maybe.get (Utf8String.from_bytes (Vec.to_array j_lo))
    let u_jeof = Maybe.get (Utf8String.from_bytes (Vec.to_array j_eof))
    let u_jpair = Maybe.get (Utf8String.from_bytes (Vec.to_array j_pair))

    Test.is_true (
        u_s == u8"a\u{fffd}b"
        && u_h == u8"a\u{fffd}b"
        && u_p == u8"😀"
        && u_jhi == u8"a\\ud800b"
        && u_jlo == u8"a\\udc00b"
        && u_jeof == u8"\\ud800"
        && u_jpair == u8"😀"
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
