//! E24: `BufIo` (`BufReader` / `BufWriter` / `Cursor` / `TcpTimeout` / `Error`) and
//! `ByteStream` (`ByteRead` / `ByteWrite`) tests across static contracts, IR reachability,
//! `@no_alloc`, borrow safety, arbitrary chunk splits, CRLF/LF, large lines, partial writes,
//! and buffer state consistency on errors at `-O0` and `-O3` on Native and WebAssembly.

use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::{analyze, analyze_modules, llvm};

#[test]
fn buf_io_static_contracts_borrow_safety_and_ir_reachability() {
    // 1. Reserved module names.
    for (path, body) in [
        ("BufIo.tz", "def f :: i64\nfn f = 1\n"),
        ("ByteStream.tt", "class Custom<'a> { def f :: 'a -> i64 }\n"),
    ] {
        let err = analyze_modules(&[("Main.tz", "0"), (path, body)]).expect_err(path);
        assert_eq!(err.code, "E1011", "{path}: {}", err.message);
    }

    // 2. Opaque records reject construction and field access outside `std/BufIo.tz` (`E1022`).
    for bad in [
        "BufIo.Cursor { data: [], pos: 0, max_chunk: 1 }",
        "let c = BufIo.cursor [1ubyte]\nc.pos",
        "BufIo.BufReader { inner: 0, buf: [0ubyte], pos: 0, filled: 0 }",
        "let r = BufIo.reader (BufIo.cursor [1ubyte])\nr.pos",
        "BufIo.BufWriter { inner: 0, buf: [0ubyte], filled: 0 }",
        "let out: Vec<ubyte> = Vec.empty()\nlet w = BufIo.writer out\nw.filled",
    ] {
        let err = analyze(bad).expect_err(bad);
        assert_eq!(err.code, "E1022", "{bad}\n{}", err.message);
    }

    // 3. Steady-state operations pass static `@no_alloc` verification on `Cursor`, `File.Handle`,
    // `Net.TcpStream`, and `BufIo.TcpTimeout`.
    let no_alloc_src = r#"
@no_alloc
def pump_cursor :: ref mut BufIo.BufReader<BufIo.Cursor> -> ref mut [ubyte..] -> i64
fn pump_cursor r dst =
    let _ = BufIo.fill_buf r
    let n0 = (BufIo.buffered r).length
    if n0 > 0 then BufIo.consume 1 r
    let _ = BufIo.fill_more r
    let _ = BufIo.read_byte r
    let _ = BufIo.read_into dst r
    let _ = BufIo.read_exact dst r
    n0

@no_alloc
def pump_file :: ref mut BufIo.BufReader<File.Handle> -> ref mut BufIo.BufWriter<File.Handle> -> ref [ubyte] -> ref mut [ubyte..] -> i64
fn pump_file r w src dst =
    let _ = BufIo.write_byte 65ubyte w
    let _ = BufIo.write_some src w
    let _ = BufIo.write_bytes src w
    let pending = (BufIo.writer_buffered w).length
    let _ = BufIo.flush w
    let _ = BufIo.read_exact dst r
    pending

@no_alloc
def pump_tcp :: ref mut BufIo.BufReader<BufIo.TcpTimeout> -> ref mut BufIo.BufWriter<Net.TcpStream> -> ref [ubyte] -> ref mut [ubyte..] -> i64
fn pump_tcp r w src dst =
    let _ = BufIo.write_bytes src w
    let _ = BufIo.flush w
    match BufIo.read_into dst r with
    | Result.Ok n -> n
    | Result.Error _ -> -1

export def check_entry :: i64
fn check_entry = 0
"#;
    let checked = analyze(no_alloc_src)
        .unwrap_or_else(|e| panic!("{no_alloc_src}\n{}: {}", e.code, e.message));
    assert!(llvm::reaches_net(&checked));

    // 4. In-memory `Cursor` + `Vec<ubyte>` emits zero OS/Net runtime calls or WASM imports, and
    // `File.Handle` + `BufIo` does not pull in `Net` runtime primitives.
    let mem_only = analyze(
        r#"
export def parse_pair :: i64
fn parse_pair =
    let mut r = BufIo.reader_with_capacity 8 (BufIo.chunked_cursor 2 (Utf8String.to_bytes u8"ok\r\n"))
    let mut line: Vec<ubyte> = Vec.empty()
    let _ = BufIo.read_line 32 (ref mut line) (ref mut r)
    let out: Vec<ubyte> = Vec.empty()
    let mut w = BufIo.writer_with_capacity 8 out
    let _ = BufIo.write_bytes (Vec.as_slice (ref line)) (ref mut w)
    let final_vec = Result.get (BufIo.writer_into_inner w)
    Vec.length (ref final_vec)
"#,
    )
    .unwrap();
    assert!(!llvm::reaches_net(&mem_only));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&mem_only, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&mem_only, llvm::Entry::Library, wasm).unwrap()
        );
        assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
        assert!(!ir.contains("@tsuzuri_net_"), "wasm={wasm}\n{ir}");
        assert!(!ir.contains("@tsuzuri_os_"), "wasm={wasm}\n{ir}");
        assert!(!ir.contains("wasm-import-module"), "wasm={wasm}\n{ir}");
    }

    let file_only = analyze(
        r#"
def copy_line :: File.Handle -> File.Handle -> i64
fn copy_line inp outp =
    let mut r = BufIo.reader_with_capacity 64 inp
    let mut w = BufIo.writer_with_capacity 64 outp
    let mut line: Vec<ubyte> = Vec.empty()
    let _ = BufIo.read_line 256 (ref mut line) (ref mut r)
    let _ = BufIo.write_bytes (Vec.as_slice (ref line)) (ref mut w)
    let _ = BufIo.flush (ref mut w)
    Vec.length (ref line)
export def entry_val :: i64
fn entry_val =
    copy_line (File.stdin ()) (File.stdout ())
"#,
    )
    .unwrap();
    assert!(!llvm::reaches_net(&file_only));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&file_only, llvm::Entry::Library, wasm).unwrap();
        assert!(!ir.contains("@tsuzuri_net_"), "wasm={wasm}\n{ir}");
    }

    // 5. Borrow safety: mutating `BufReader` or `BufWriter` while a zero-copy `buffered` /
    // `writer_buffered` slice is still live is rejected (`E1014`), and reversed argument order is
    // rejected (`E1003`).
    for (expected, bad) in [
        (
            "E1014",
            "let mut r = BufIo.reader_with_capacity 8 (BufIo.cursor [1ubyte, 2ubyte])\n\
             let _ = BufIo.fill_buf (ref mut r)\n\
             let slice = BufIo.buffered (ref r)\n\
             BufIo.consume 1 (ref mut r)\n\
             slice[0] as i64\n",
        ),
        (
            "E1014",
            "let mut r = BufIo.reader_with_capacity 8 (BufIo.cursor [1ubyte, 2ubyte])\n\
             let _ = BufIo.fill_buf (ref mut r)\n\
             let slice = BufIo.buffered (ref r)\n\
             let _ = BufIo.fill_more (ref mut r)\n\
             slice.length\n",
        ),
        (
            "E1014",
            "let out: Vec<ubyte> = Vec.empty()\n\
             let mut w = BufIo.writer_with_capacity 8 out\n\
             let _ = BufIo.write_byte 1ubyte (ref mut w)\n\
             let slice = BufIo.writer_buffered (ref w)\n\
             let _ = BufIo.flush (ref mut w)\n\
             slice.length\n",
        ),
        (
            "E1003",
            "let mut r = BufIo.reader (BufIo.cursor [1ubyte])\n\
             BufIo.consume (ref mut r) 1\n0\n",
        ),
        (
            "E1003",
            "let out: Vec<ubyte> = Vec.empty()\n\
             let mut w = BufIo.writer out\n\
             let _ = BufIo.write_byte (ref mut w) 1ubyte\n0\n",
        ),
    ] {
        let err = analyze(bad).expect_err(bad);
        assert_eq!(err.code, expected, "{bad}\n{}", err.message);
    }

    // 6. `BufReader` and `BufWriter` carry no `Drop`, so they can live across `let!` continuations in `IO`.
    analyze(
        r#"
def session :: File.Handle -> IO<i64> = \h -> IO {
    let mut r = BufIo.reader_with_capacity 16 h
    let mut w = BufIo.writer_with_capacity 16 h
    let! tick = IO.pure 1
    let _ = BufIo.write_byte (tick as ubyte) (ref mut w)
    let _ = BufIo.flush (ref mut w)
    return BufIo.reader_capacity (ref r) + BufIo.writer_capacity (ref w)
}
0
"#,
    )
    .unwrap();
}

#[test]
fn buf_io_chunk_boundaries_crlf_large_lines_partial_writes_and_error_consistency() {
    let test_src = r#"
record FaultyReader {
    data: [ubyte],
    pos: i64,
    step: i64,
    calls: i64,
    fail_on_call: i64
}

instance ByteStream.ByteRead<FaultyReader> {
    fn read_into buffer src =
        src.calls = src.calls + 1
        if src.calls == src.fail_on_call then
            Result.Error (Os.Error { kind: Os.Interrupted, code: 4i32 })
        else
            let avail = src.data.length - src.pos
            if buffer.length == 0 || avail <= 0 then Result.Ok 0
            else
                let lim = if buffer.length < src.step then buffer.length else src.step
                let n = if avail < lim then avail else lim
                Array.blit src.pos 0 n (ref src.data) buffer
                src.pos = src.pos + n
                Result.Ok n
}

record PartialFaultySink {
    written: Vec<ubyte>,
    max_step: i64,
    calls: i64,
    flushes: i64,
    fail_on_call: i64,
    zero_on_call: i64
}

instance ByteStream.ByteWrite<PartialFaultySink> {
    fn write_some data sink =
        sink.calls = sink.calls + 1
        if sink.calls == sink.fail_on_call then
            Result.Error (Os.Error { kind: Os.Other, code: 110i32 })
        elif sink.calls == sink.zero_on_call then
            Result.Ok 0
        elif data.length == 0 then
            Result.Ok 0
        else
            let n = if data.length < sink.max_step then data.length else sink.max_step
            Vec.extend_slice (ref data[0 ..< n]) (ref mut sink.written)
            Result.Ok n

    fn flush_stream sink =
        sink.flushes = sink.flushes + 1
        Result.Ok ()
}

def is_unexpected_eof :: ref BufIo.Error -> bool
fn is_unexpected_eof err =
    match err with
    | BufIo.UnexpectedEof -> true
    | _ -> false

def is_limit_exceeded :: ref BufIo.Error -> bool
fn is_limit_exceeded err =
    match err with
    | BufIo.LimitExceeded -> true
    | _ -> false

def is_write_zero :: ref BufIo.Error -> bool
fn is_write_zero err =
    match err with
    | BufIo.WriteZero -> true
    | _ -> false

def slices_eq :: ref [ubyte] -> ref [ubyte] -> bool
fn slices_eq left right =
    if left.length != right.length then false
    else
        let mut same = true
        let mut idx = 0
        while idx < left.length && same do
            if left[idx] != right[idx] then same = false
            idx = idx + 1
        same

def is_ok_res :: ref Result<'a, 'e> -> bool
fn is_ok_res r = Result.is_ok r

test "read_exact across all chunk and buffer boundaries and UnexpectedEof" =
    let payload = Array.init 73 (\i -> ((i * 37 + 11) % 256) as ubyte)
    let mut ok = true
    for cap in [1, 2, 3, 7, 8, 16, 64] do
        for step in [1, 2, 3, 5, 11, 32] do
            let mut r = BufIo.reader_with_capacity cap (BufIo.chunked_cursor step (Array.copy (ref payload)))
            let mut empty_dst: [ubyte] = []
            let e0 = BufIo.read_exact (ref mut empty_dst[0 ..< 0]) (ref mut r)
            if !(is_ok_res (ref e0)) then ok = false
            let mut a = Array.create 5 0ubyte
            let mut b = Array.create 29 0ubyte
            let mut c = Array.create 39 0ubyte
            let ea = BufIo.read_exact (ref mut a[0 ..< 5]) (ref mut r)
            let eb = BufIo.read_exact (ref mut b[0 ..< 29]) (ref mut r)
            let ec = BufIo.read_exact (ref mut c[0 ..< 39]) (ref mut r)
            if !(is_ok_res (ref ea) && is_ok_res (ref eb) && is_ok_res (ref ec)) then ok = false
            if a != Array.sub 0 5 (ref payload) then ok = false
            if b != Array.sub 5 29 (ref payload) then ok = false
            if c != Array.sub 34 39 (ref payload) then ok = false
            let mut extra = [0ubyte]
            match BufIo.read_exact (ref mut extra[0 ..< 1]) (ref mut r) with
            | Result.Error err -> if !(is_unexpected_eof (ref err)) then ok = false
            | Result.Ok _ -> ok = false

    let mut short_r = BufIo.reader_with_capacity 4 (BufIo.chunked_cursor 2 [10ubyte, 20ubyte, 30ubyte])
    let mut need5 = Array.create 5 0ubyte
    match BufIo.read_exact (ref mut need5[0 ..< 5]) (ref mut short_r) with
    | Result.Error err -> if !(is_unexpected_eof (ref err)) then ok = false
    | Result.Ok _ -> ok = false
    Test.is_true ok

test "read_until and read_line: CRLF, LF, split CRLF, pre-filled Vec, large lines, and LimitExceeded" =
    let mut ok = true
    let corpus = Utf8String.to_bytes u8"first\nsecond\r\n\n\r\na\rb\r\ntail-no-nl"
    for cap in [1, 2, 3, 4, 7, 16] do
        for step in [1, 2, 3, 5, 16] do
            let mut r = BufIo.reader_with_capacity cap (BufIo.chunked_cursor step (Array.copy (ref corpus)))
            let mut line: Vec<ubyte> = Vec.empty()
            let mut got: Vec<string> = Vec.empty()
            while Result.get (BufIo.read_line 64 (ref mut line) (ref mut r)) do
                let u = Maybe.get (Utf8String.from_slice (Vec.as_slice (ref line)))
                Vec.push_mut (String.from_utf8 (ref u)) (ref mut got)
                Vec.clear_mut (ref mut line)
            if Result.get (BufIo.read_line 64 (ref mut line) (ref mut r)) then ok = false
            if Vec.to_array got != ["first", "second", "", "", "a\rb", "tail-no-nl"] then ok = false

    // Pre-existing `\r` at end of `output` before `read_line` on `"\n"` must NOT be stripped.
    let mut pre: Vec<ubyte> = Vec.of_array [65ubyte, 13ubyte]
    let mut r_lf = BufIo.reader_with_capacity 4 (BufIo.cursor [10ubyte])
    if !(Result.get (BufIo.read_line 16 (ref mut pre) (ref mut r_lf))) then ok = false
    if Vec.to_array pre != [65ubyte, 13ubyte] then ok = false

    // Unterminated final line ending with lone `\r` at EOF keeps the `\r`.
    let mut lone_cr: Vec<ubyte> = Vec.empty()
    let exp_cr = [88ubyte, 13ubyte]
    let mut r_cr = BufIo.reader_with_capacity 4 (BufIo.chunked_cursor 1 [88ubyte, 13ubyte])
    if !(Result.get (BufIo.read_line 16 (ref mut lone_cr) (ref mut r_cr))) then ok = false
    if !(slices_eq (Vec.as_slice (ref lone_cr)) (ref exp_cr)) then ok = false
    if Result.get (BufIo.read_line 16 (ref mut lone_cr) (ref mut r_cr)) then ok = false

    // Large line (10,000 bytes + CRLF) across a 64-byte BufReader with 17-byte chunks.
    let big_body = Array.init 10000 (\i -> (65 + (i % 26)) as ubyte)
    let big_tail = [13ubyte, 10ubyte, 90ubyte, 10ubyte]
    let big_wire = Array.append (ref big_body) (ref big_tail)
    let mut r_big = BufIo.reader_with_capacity 64 (BufIo.chunked_cursor 17 big_wire)
    let mut out_big: Vec<ubyte> = Vec.empty()
    if !(Result.get (BufIo.read_line 10002 (ref mut out_big) (ref mut r_big))) then ok = false
    if !(slices_eq (Vec.as_slice (ref out_big)) (ref big_body)) then ok = false
    Vec.clear_mut (ref mut out_big)
    let exp_z = [90ubyte]
    if !(Result.get (BufIo.read_line 16 (ref mut out_big) (ref mut r_big))) then ok = false
    if !(slices_eq (Vec.as_slice (ref out_big)) (ref exp_z)) then ok = false
    if Result.get (BufIo.read_line 16 (ref mut out_big) (ref mut r_big)) then ok = false

    // LimitExceeded boundary: delimiter at index 5 requires 6 bytes; max_bytes = 5 appends 5 bytes,
    // returns LimitExceeded, and leaves the delimiter (`\n`) and rest intact in the reader.
    let mut r_lim = BufIo.reader_with_capacity 4 (BufIo.chunked_cursor 2 (Utf8String.to_bytes u8"12345\nok\n"))
    let mut out_lim: Vec<ubyte> = Vec.empty()
    let exp_12345 = [49ubyte, 50ubyte, 51ubyte, 52ubyte, 53ubyte]
    let exp_nl = [10ubyte]
    let exp_ok = [111ubyte, 107ubyte]
    match BufIo.read_until 10ubyte 5 (ref mut out_lim) (ref mut r_lim) with
    | Result.Error err -> if !(is_limit_exceeded (ref err)) then ok = false
    | Result.Ok _ -> ok = false
    if !(slices_eq (Vec.as_slice (ref out_lim)) (ref exp_12345)) then ok = false
    Vec.clear_mut (ref mut out_lim)
    if Result.get (BufIo.read_until 10ubyte 5 (ref mut out_lim) (ref mut r_lim)) != 1 then ok = false
    if !(slices_eq (Vec.as_slice (ref out_lim)) (ref exp_nl)) then ok = false
    Vec.clear_mut (ref mut out_lim)
    if !(Result.get (BufIo.read_line 8 (ref mut out_lim) (ref mut r_lim))) then ok = false
    if !(slices_eq (Vec.as_slice (ref out_lim)) (ref exp_ok)) then ok = false

    // max_bytes = 0 returns LimitExceeded on non-empty stream (consuming 0 bytes) and Ok 0 at EOF;
    // max_bytes < 0 returns InvalidInput.
    let mut r_zero = BufIo.reader_with_capacity 4 (BufIo.cursor [65ubyte])
    let mut z_out: Vec<ubyte> = Vec.empty()
    match BufIo.read_until 10ubyte 0 (ref mut z_out) (ref mut r_zero) with
    | Result.Error err -> if !(is_limit_exceeded (ref err)) then ok = false
    | Result.Ok _ -> ok = false
    if Vec.length (ref z_out) != 0 then ok = false
    if Result.get (BufIo.read_byte (ref mut r_zero)) != Maybe.Some 65ubyte then ok = false
    if Result.get (BufIo.read_until 10ubyte 0 (ref mut z_out) (ref mut r_zero)) != 0 then ok = false
    match BufIo.read_until 10ubyte (-1) (ref mut z_out) (ref mut r_zero) with
    | Result.Error err ->
        let os_e = BufIo.os_error (ref err)
        if !(Maybe.is_some (ref os_e)) then ok = false
    | Result.Ok _ -> ok = false
    Test.is_true ok

test "fill_more compaction and reader buffer state consistency across transient errors" =
    let mut ok = true
    let faulty = FaultyReader {
        data: Utf8String.to_bytes u8"HELLO\r\n",
        pos: 0,
        step: 3,
        calls: 0,
        fail_on_call: 2
    }
    let exp_hel = [72ubyte, 69ubyte, 76ubyte]
    let exp_el = [69ubyte, 76ubyte]
    let exp_ellor = [69ubyte, 76ubyte, 76ubyte, 79ubyte, 13ubyte]
    let mut r = BufIo.reader_with_capacity 5 faulty
    if Result.get (BufIo.fill_buf (ref mut r)) != 3 then ok = false
    if !(slices_eq (BufIo.buffered (ref r)) (ref exp_hel)) then ok = false
    BufIo.consume 1 (ref mut r)
    match BufIo.fill_more (ref mut r) with
    | Result.Error err ->
        match BufIo.os_error (ref err) with
        | Maybe.Some os_err -> if os_err.code != 4i32 then ok = false
        | Maybe.None -> ok = false
    | Result.Ok _ -> ok = false
    if !(slices_eq (BufIo.buffered (ref r)) (ref exp_el)) then ok = false

    if Result.get (BufIo.fill_more (ref mut r)) != 3 then ok = false
    if !(slices_eq (BufIo.buffered (ref r)) (ref exp_ellor)) then ok = false

    match BufIo.fill_more (ref mut r) with
    | Result.Error err -> if !(is_limit_exceeded (ref err)) then ok = false
    | Result.Ok _ -> ok = false
    if !(slices_eq (BufIo.buffered (ref r)) (ref exp_ellor)) then ok = false

    let mut line: Vec<ubyte> = Vec.empty()
    if !(Result.get (BufIo.read_line 16 (ref mut line) (ref mut r))) then ok = false
    if Vec.to_array line != [69ubyte, 76ubyte, 76ubyte, 79ubyte] then ok = false
    Test.is_true ok

test "BufWriter coalescing, large bypass, partial writes, WriteZero, error recovery, and 0 steady-state allocs" =
    let mut ok = true
    let sink1 = PartialFaultySink {
        written: Vec.with_capacity 512,
        max_step: 1024,
        calls: 0,
        flushes: 0,
        fail_on_call: -1,
        zero_on_call: -1
    }
    let mut w1 = BufIo.writer_with_capacity 512 sink1
    let chunk3 = [65ubyte, 66ubyte, 67ubyte]
    let snap = Alloc.snapshot ()
    for _i in 0 ..< 100 do
        let wr = BufIo.write_bytes (ref chunk3) (ref mut w1)
        if !(is_ok_res (ref wr)) then ok = false
    if (BufIo.writer_inner (ref w1)).calls != 0 then ok = false
    if (BufIo.writer_buffered (ref w1)).length != 300 then ok = false
    let fl1 = BufIo.flush (ref mut w1)
    if !(is_ok_res (ref fl1)) then ok = false
    let used = Alloc.since snap
    if used.allocs != 0 || used.bytes != 0 then ok = false
    let done1 = Result.get (BufIo.writer_into_inner w1)
    if done1.calls != 1 || done1.flushes != 2 then ok = false
    if Vec.length (ref done1.written) != 300 then ok = false

    // Partial writes (max_step = 4) + error after partial flush preserves exact suffix [4..9].
    let sink2 = PartialFaultySink {
        written: Vec.empty(),
        max_step: 4,
        calls: 0,
        flushes: 0,
        fail_on_call: 2,
        zero_on_call: -1
    }
    let mut w2 = BufIo.writer_with_capacity 16 sink2
    let ten = [0ubyte, 1ubyte, 2ubyte, 3ubyte, 4ubyte, 5ubyte, 6ubyte, 7ubyte, 8ubyte, 9ubyte]
    let exp_4_9 = [4ubyte, 5ubyte, 6ubyte, 7ubyte, 8ubyte, 9ubyte]
    let wr2 = BufIo.write_bytes (ref ten) (ref mut w2)
    if !(is_ok_res (ref wr2)) then ok = false
    match BufIo.writer_into_inner w2 with
    | Result.Ok _ -> ok = false
    | Result.Error (err, recovered) ->
        let os_e2 = BufIo.os_error (ref err)
        if !(Maybe.is_some (ref os_e2)) then ok = false
        let mut w_retry = recovered
        if !(slices_eq (BufIo.writer_buffered (ref w_retry)) (ref exp_4_9)) then ok = false
        let twenty = Array.init 20 (\i -> (10 + i) as ubyte)
        let wr2_more = BufIo.write_bytes (ref twenty) (ref mut w_retry)
        if !(is_ok_res (ref wr2_more)) then ok = false
        let final_sink = Result.get (BufIo.writer_into_inner w_retry)
        if Vec.to_array final_sink.written != Array.init 30 (\i -> i as ubyte) then ok = false

    // WriteZero after a partial write compacts remaining bytes and surfaces WriteZero.
    let sink3 = PartialFaultySink {
        written: Vec.empty(),
        max_step: 3,
        calls: 0,
        flushes: 0,
        fail_on_call: -1,
        zero_on_call: 2
    }
    let mut w3 = BufIo.writer_with_capacity 8 sink3
    let five = [10ubyte, 20ubyte, 30ubyte, 40ubyte, 50ubyte]
    let exp_three = [10ubyte, 20ubyte, 30ubyte]
    let wr3 = BufIo.write_bytes (ref five) (ref mut w3)
    if !(is_ok_res (ref wr3)) then ok = false
    match BufIo.flush (ref mut w3) with
    | Result.Error err -> if !(is_write_zero (ref err)) then ok = false
    | Result.Ok _ -> ok = false
    let (inner3, unsent3) = BufIo.writer_into_parts w3
    if !(slices_eq (Vec.as_slice (ref inner3.written)) (ref exp_three)) then ok = false
    if unsent3 != [40ubyte, 50ubyte] then ok = false
    Test.is_true ok
"#;

    let module = tsuzuri::analyze_with_edition(test_src, tsuzuri::syntax::Edition::LATEST)
        .unwrap_or_else(|e| panic!("{test_src}\n{}: {}", e.code, e.message));

    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0u8, 3u8] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| {
                panic!(
                    "target={target:?} -O{optimization}: {}: {}",
                    e.code, e.message
                )
            });
            assert_eq!(
                report.results.len(),
                4,
                "target={target:?} -O{optimization}"
            );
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
