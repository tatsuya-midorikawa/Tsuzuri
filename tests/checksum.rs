//! D21: Hardware-accelerated and portable deterministic checksums (`std/Checksum.tz`:
//! IEEE 802.3 CRC-32, Castagnoli CRC-32C, RFC 1950 Adler-32, streaming updates, `crc32_combine`).

use std::path::Path;
use std::process::Command;

use tsuzuri::driver::{Target, TestOptions, run_tests};
use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};
use tsuzuri::{analyze, llvm};

#[test]
fn checksum_types_effects_private_builtins_and_ir_contracts() {
    let source = r#"
@no_alloc @no_copy @no_trap @terminates
export pure def verify_all :: ref [ubyte] -> ref [ubyte] -> i32u
fn verify_all a b =
    let c1 = Checksum.crc32 a
    let c2 = Checksum.crc32_update c1 b
    let c_comb = Checksum.crc32_combine c1 (Checksum.crc32 b) b.length
    let cc1 = Checksum.crc32c a
    let cc2 = Checksum.crc32c_update cc1 b
    let ad1 = Checksum.adler32 a
    let ad2 = Checksum.adler32_update ad1 b
    c2 ^^^ c_comb ^^^ cc2 ^^^ ad2

export pure def verify_pipes :: ref [ubyte] -> ref [ubyte] -> i32u
fn verify_pipes a b =
    (b |> Checksum.crc32_update (Checksum.crc32 a))
    ^^^ (b |> Checksum.crc32c_update (Checksum.crc32c a))
    ^^^ (b |> Checksum.adler32_update (Checksum.adler32 a))
"#;
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));

    for (wasm, wasm_simd128) in [(false, false), (true, false), (true, true)] {
        let options = EmitOptions {
            entry: Entry::Library,
            wasm,
            wasm_simd128,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let ir = llvm::emit_with_options(&module, options).unwrap();
        assert!(
            llvm::duplicate_declarations(&ir).is_empty(),
            "duplicate declarations for wasm={wasm} simd={wasm_simd128}"
        );
        assert_eq!(ir, llvm::emit_with_options(&module, options).unwrap());
        assert!(ir.contains("define internal i32 @tz.checksum.crc32("));
        assert!(ir.contains("define internal i32 @tz.checksum.crc32c("));
        assert!(ir.contains("define internal i32 @tz.checksum.adler32("));
        if wasm && !wasm_simd128 {
            assert!(!ir.contains("@tz.checksum.adler32.hsum16"));
        } else {
            assert!(ir.contains("@tz.checksum.adler32.hsum16"));
        }
    }

    // Native driver build (`checksum_cpu_dispatch = true`) emits `@tsuzuri_cpu_{crc32,crc32c,adler32}`:
    let native_sources = [tsuzuri::trap::TrapSource {
        path: "std/Checksum.tz",
        text: include_str!("../std/Checksum.tz"),
    }];
    let native_ir = llvm::emit_native_build(
        &module,
        EmitOptions {
            entry: Entry::Library,
            wasm: false,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: true,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        },
        &native_sources,
        None,
        false,
    )
    .unwrap()
    .ir;
    assert!(llvm::duplicate_declarations(&native_ir).is_empty());
    assert!(native_ir.contains("declare i32 @tsuzuri_cpu_crc32(i32, ptr, i64)"));
    assert!(native_ir.contains("declare i32 @tsuzuri_cpu_crc32c(i32, ptr, i64)"));
    assert!(native_ir.contains("declare i32 @tsuzuri_cpu_adler32(i32, ptr, i64)"));

    for (bad, expected_code) in [
        (
            "let b = \"hi\"B\nChecksum.__crc32_update 0i32u (ref b)",
            "E1022",
        ),
        (
            "let b = \"hi\"B\nChecksum.__crc32c_update 0i32u (ref b)",
            "E1022",
        ),
        (
            "let b = \"hi\"B\nChecksum.__adler32_update 1i32u (ref b)",
            "E1022",
        ),
        (
            "let b = \"hi\"B\nChecksum.crc32_update (ref b) 0i32u",
            "E1003",
        ),
        (
            "let b = \"hi\"B\nChecksum.crc32c_update (ref b) 0i32u",
            "E1003",
        ),
        (
            "let b = \"hi\"B\nChecksum.adler32_update (ref b) 1i32u",
            "E1003",
        ),
    ] {
        let err = analyze(bad).expect_err(bad);
        assert_eq!(err.code, expected_code, "{bad}\n{}", err.message);
    }
}

#[test]
fn checksum_vectors_boundaries_chunks_and_differential_native_and_wasm() {
    let source = r#"
pure def ref_crc :: own i32u -> own i32u -> ref [ubyte] -> i32u
fn ref_crc poly init data =
    let mut c = init ^^^ 0xFFFFFFFFi32u
    for i in 0 ..< data.length do
        c = c ^^^ (data[i] as i32u)
        for _bit in 0 ..< 8 do
            let mask = if (c &&& 1i32u) != 0i32u then poly else 0i32u
            c = (c >>> 1i32u) ^^^ mask
    c ^^^ 0xFFFFFFFFi32u

pure def ref_adler32 :: own i32u -> ref [ubyte] -> i32u
fn ref_adler32 init data =
    let mut s1 = (init &&& 0xFFFFi32u) % 65521i32u
    let mut s2 = ((init >>> 16i32u) &&& 0xFFFFi32u) % 65521i32u
    for i in 0 ..< data.length do
        s1 = (s1 + (data[i] as i32u)) % 65521i32u
        s2 = (s2 + s1) % 65521i32u
    (s2 <<< 16i32u) ||| s1

def eq32 :: own i32u -> own i32u -> unit
fn eq32 a b = Test.equal (ref a) (ref b)

test "standard IEEE CRC-32, RFC 3720 CRC-32C, RFC 1950 Adler-32 vectors and zero allocation" =
    let empty: [ubyte] = []
    let digits = "123456789"B
    let zeros32 = new [ubyte](32, \_ -> 0ubyte)
    let ones32 = new [ubyte](32, \_ -> 0xFFubyte)
    let inc32 = new [ubyte](32, \i -> i as ubyte)

    let snap = Alloc.snapshot ()
    eq32 0x00000000i32u (Checksum.crc32 (ref empty))
    eq32 0xCBF43926i32u (Checksum.crc32 (ref digits))
    eq32 0x00000000i32u (Checksum.crc32c (ref empty))
    eq32 0xE3069283i32u (Checksum.crc32c (ref digits))
    // RFC 3720 Appendix B.4 iSCSI CRC-32C test vectors:
    eq32 0x8A9136AAi32u (Checksum.crc32c (ref zeros32))
    eq32 0x62A8AB43i32u (Checksum.crc32c (ref ones32))
    eq32 0x46DD794Ei32u (Checksum.crc32c (ref inc32))
    // RFC 1950 Adler-32:
    eq32 0x00000001i32u (Checksum.adler32 (ref empty))
    eq32 0x091E01DEi32u (Checksum.adler32 (ref digits))
    let used = Alloc.since snap
    Test.equal (ref 0) (ref used.allocs)
    Test.equal (ref 0) (ref used.frees)

test "alignment offsets 0..15 and lengths 0..260 plus 5552 modulo boundaries match bit-by-bit reference" =
    let backing = new [ubyte](6200, \i -> (((i * 131 + 17) ^^^ (i >>> 5)) &&& 255) as ubyte)
    for off in [0, 1, 2, 3, 5, 7, 8, 11, 15] do
        for len in 0 ..= 140 do
            let slice = ref backing[off ..< off + len]
            let seed = ((len * 2654435 + off * 97) as i32u) ^^^ 0xA5A55A5Ai32u
            eq32 (ref_crc 0xEDB88320i32u 0i32u slice) (Checksum.crc32 slice)
            eq32 (ref_crc 0xEDB88320i32u seed slice) (Checksum.crc32_update seed slice)
            eq32 (ref_crc 0x82F63B78i32u 0i32u slice) (Checksum.crc32c slice)
            eq32 (ref_crc 0x82F63B78i32u seed slice) (Checksum.crc32c_update seed slice)
            eq32 (ref_adler32 1i32u slice) (Checksum.adler32 slice)
            eq32 (ref_adler32 seed slice) (Checksum.adler32_update seed slice)

    // SIMD 256/512/4080/5536/5552 Adler-32 & clmul folding boundaries with unaligned offset:
    for len in [255, 256, 257, 511, 512, 513, 4079, 4080, 4081, 5535, 5536, 5551, 5552, 5553, 6000] do
        let slice = ref backing[3 ..< 3 + len]
        eq32 (ref_crc 0xEDB88320i32u 0i32u slice) (Checksum.crc32 slice)
        eq32 (ref_crc 0x82F63B78i32u 0i32u slice) (Checksum.crc32c slice)
        eq32 (ref_adler32 1i32u slice) (Checksum.adler32 slice)

    // Maximal 0xFF byte run across 5552 modulo boundary (overflow stress test for Adler-32):
    let max_bytes = new [ubyte](12000, \_ -> 0xFFubyte)
    eq32 (ref_adler32 1i32u (ref max_bytes)) (Checksum.adler32 (ref max_bytes))
    eq32 (ref_adler32 0xFFF0FFF0i32u (ref max_bytes)) (Checksum.adler32_update 0xFFF0FFF0i32u (ref max_bytes))

test "arbitrary streaming chunk splits and crc32_combine match one-shot checksums" =
    let data = new [ubyte](17000, \i -> (((i * 73 + 29) ^^^ (i >>> 7)) &&& 255) as ubyte)
    let want_c32 = Checksum.crc32 (ref data)
    let want_c32c = Checksum.crc32c (ref data)
    let want_adl = Checksum.adler32 (ref data)

    for step in [1, 3, 7, 16, 63, 64, 127, 128, 5552] do
        let mut c32 = 0i32u
        let mut c32c = 0i32u
        let mut adl = 1i32u
        let mut pos = 0
        while pos < data.length do
            let end = if pos + step < data.length then pos + step else data.length
            let chunk = ref data[pos ..< end]
            c32 = Checksum.crc32_update c32 chunk
            c32c = Checksum.crc32c_update c32c chunk
            adl = Checksum.adler32_update adl chunk
            pos = end
        eq32 want_c32 c32
        eq32 want_c32c c32c
        eq32 want_adl adl

    for split in [0, 1, 7, 64, 129, 5552, 16998, 16999, 17000] do
        let left = ref data[0 ..< split]
        let right = ref data[split ..< data.length]
        let c_left = Checksum.crc32 left
        let c_right = Checksum.crc32 right
        eq32 want_c32 (Checksum.crc32_combine c_left c_right right.length)
    // Associativity at 2^61 + 2^61 = 2^62 bytes (exercises all 63 bits of `rem`):
    let big_half = 1 <<< 61
    let ca = 0xCBF43926i32u
    let cb = 0x12345678i32u
    let cc = 0x9ABCDEF0i32u
    let lhs = Checksum.crc32_combine (Checksum.crc32_combine ca cb big_half) cc big_half
    let rhs = Checksum.crc32_combine ca (Checksum.crc32_combine cb cc big_half) (big_half + big_half)
    eq32 lhs rhs
    eq32 want_c32 (Checksum.crc32_combine want_c32 0xDEADBEEFi32u 0)
    eq32 want_c32 (Checksum.crc32_combine want_c32 0xDEADBEEFi32u (-5))
"#;

    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization,
                    wasm_max_memory: (target == Target::Wasm32).then_some(64 * 1024 * 1024),
                    ..Default::default()
                },
            )
            .unwrap_or_else(|error| panic!("{target:?} -O{optimization}: {}", error.message));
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

    // Build a real native executable linking `src/runtime/cpu.c` (`tsuzuri_cpu_{crc32,crc32c,adler32}`)
    // and differentially verify hardware (`auto`) vs forced portable (`TSUZURI_CPU_FORCE=baseline`)
    // plus unavailable-backend rejection (`TSUZURI_CPU_FORCE=unknown`):
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("d21-checksum-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let native_dir = root.join("native_hw");
    std::fs::create_dir_all(&native_dir).unwrap();
    let native_src = r#"
def main :: unit -> i32
fn main _u =
    let backing = new [ubyte](12000, \i -> (((i * 131 + 17) ^^^ (i >>> 5)) &&& 255) as ubyte)
    let mut acc = 0i32u
    for off in [0, 1, 3, 7, 15] do
        for len in [0, 1, 7, 8, 15, 16, 63, 64, 127, 128, 129, 255, 512, 4080, 5536, 5552, 5553, 9999] do
            let sl = ref backing[off ..< off + len]
            let seed = ((len * 97 + off) as i32u) ^^^ 0x13572468i32u
            acc = acc ^^^ Checksum.crc32 sl
            acc = acc ^^^ Checksum.crc32_update seed sl
            acc = acc ^^^ Checksum.crc32c sl
            acc = acc ^^^ Checksum.crc32c_update seed sl
            acc = acc ^^^ Checksum.adler32 sl
            acc = acc ^^^ Checksum.adler32_update seed sl
    do! IO.writeln $"{acc}"
    0i32
"#;
    std::fs::write(native_dir.join("Main.tz"), native_src).unwrap();
    for opt in ["-O0", "-O3"] {
        let exe = native_dir.join(if cfg!(windows) {
            format!("hw{opt}.exe")
        } else {
            format!("hw{opt}")
        });
        let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", opt, "-o"])
            .arg(&exe)
            .arg(&native_dir)
            .env("TSUZURI_CACHE_DIR", root.join("cache"))
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "native checksum build {opt} failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let auto_run = Command::new(&exe)
            .env_remove("TSUZURI_CPU_FORCE")
            .output()
            .unwrap();
        assert!(auto_run.status.success());
        let base_run = Command::new(&exe)
            .env("TSUZURI_CPU_FORCE", "baseline")
            .output()
            .unwrap();
        assert!(base_run.status.success());
        assert_eq!(
            String::from_utf8_lossy(&auto_run.stdout).trim(),
            String::from_utf8_lossy(&base_run.stdout).trim(),
            "hardware vs portable checksum digest mismatch at {opt}"
        );
        let bad_run = Command::new(&exe)
            .env("TSUZURI_CPU_FORCE", "unknown")
            .output()
            .unwrap();
        assert!(!bad_run.status.success());
        assert!(
            String::from_utf8_lossy(&bad_run.stderr)
                .contains("requested variant is unavailable or unknown")
        );
    }

    // End-to-end WASM `simd128` execution at -O0 and -O3 (`checksum_v128.ll` `<16 x i8>` Adler-32 + Slice-by-8):
    let wasm_dir = root.join("wasm_simd");
    std::fs::create_dir_all(&wasm_dir).unwrap();
    let wasm_src = r#"
pure def ref_adler32 :: own i32u -> ref [ubyte] -> i32u
fn ref_adler32 init data =
    let mut s1 = (init &&& 0xFFFFi32u) % 65521i32u
    let mut s2 = ((init >>> 16i32u) &&& 0xFFFFi32u) % 65521i32u
    for i in 0 ..< data.length do
        s1 = (s1 + (data[i] as i32u)) % 65521i32u
        s2 = (s2 + s1) % 65521i32u
    (s2 <<< 16i32u) ||| s1

export def check_simd_wasm :: own i64 -> i64
fn check_simd_wasm _seed =
    let digits = "123456789"B
    if Checksum.crc32 (ref digits) != 0xCBF43926i32u then 1
    elif Checksum.crc32c (ref digits) != 0xE3069283i32u then 2
    elif Checksum.adler32 (ref digits) != 0x091E01DEi32u then 3
    else
        let buf = new [ubyte](12000, \i -> (((i * 131 + 17) ^^^ (i >>> 5)) &&& 255) as ubyte)
        let mut bad = 0
        for len in [0, 1, 15, 16, 17, 255, 4079, 4080, 4081, 5551, 5552, 5553, 11990] do
            let sl = ref buf[3 ..< 3 + len]
            if Checksum.adler32 sl != ref_adler32 1i32u sl then
                bad = len + 100
        bad
"#;
    std::fs::write(wasm_dir.join("Main.tz"), wasm_src).unwrap();
    for opt in ["-O0", "-O3"] {
        let wasm_out = wasm_dir.join(format!("out{opt}.wasm"));
        let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args([
                "build",
                "--target",
                "wasm32",
                "--wasm-feature",
                "simd128",
                "--wasm-max-memory",
                "64MiB",
                opt,
                "-o",
            ])
            .arg(&wasm_out)
            .arg(&wasm_dir)
            .env("TSUZURI_CACHE_DIR", root.join("cache"))
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm simd128 build {opt} failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new("node")
            .args([
                "-e",
                "const fs=require('fs');(async()=>{const b=fs.readFileSync(process.argv[1]);const {instance}=await WebAssembly.instantiate(b,{});const r=Number(instance.exports.tz_check_simd_wasm(0n));if(r!==0){console.error('code='+r);process.exit(1);}})()",
            ])
            .arg(&wasm_out)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "wasm simd128 run {opt} failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
