use tsuzuri::analyze;

#[test]
fn host_buffers_and_records_roundtrip_on_native_and_wasm() {
    use std::{
        fs,
        path::Path,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-host-abi-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let project = tsuzuri::driver::Project::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/host_abi/Main.tz"),
    )
    .unwrap();
    let module = project.analyze().unwrap();
    fs::write(root.join("api.h"), tsuzuri::llvm::header(&module)).unwrap();
    let native_ir = root.join("native.ll");
    let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, false).unwrap();
    fs::write(
        &native_ir,
        ir.replace("@malloc", "@tracked_alloc")
            .replace("@calloc", "@tracked_calloc")
            .replace("@free", "@tracked_free"),
    )
    .unwrap();
    let host = root.join("host.c");
    fs::write(&host, r#"
#include <assert.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "api.h"
static uint64_t live, allocations;
void *tracked_alloc(uint64_t size) {
    uint64_t *memory = malloc(size + 16);
    assert(memory);
    memory[0] = size;
    memory[1] = 0x71A11;
    live += size;
    ++allocations;
    return memory + 2;
}
void *tracked_calloc(uint64_t count, uint64_t size) { uint64_t total = count * size; void *p = tracked_alloc(total); if (p) memset(p, 0, (size_t)total); return p; }
void tracked_free(void *pointer) {
    if (!pointer) return;
    uint64_t *memory = (uint64_t *)pointer - 2;
    assert(memory[1] == 0x71A11 && live >= memory[0]);
    live -= memory[0];
    free(memory);
}
int main(int argc, char **argv) {
    int64_t values[] = { 1, 2, 3 };
    uint16_t text[] = { 65, 0, 0xD800, 0xD83D, 0xDE00 };
    uint8_t utf8[] = { 65, 0, 0xF0, 0x9F, 0x98, 0x80 };
    tz_record_4Main_5Outer outer = { { 255, 65537, 9 }, 1.5 }, result;
    if (argc > 1) {
        switch (argv[1][0]) {
            case '0': (void)tz_sum(values, -1); break;
            case '1': (void)tz_sum(NULL, 1); break;
            case '2': tz_make_bytes(NULL, 3); break;
            case '3': tz_update(&result, NULL); break;
            case '4': (void)tz_sum((const int64_t *)((const char *)values + 1), 1); break;
            case '5': (void)tz_byte_length((const uint8_t *)"\xED\xA0\x80", 3); break;
            case '6': (void)tsuzuri_alloc(-1); break;
            case '7': (void)tz_sum(values, INT64_MAX); break;
        }
        return 0;
    }
    assert(tz_sum(values, 3) == 6 && tz_sum(NULL, 0) == 0);
    double decimals[] = { 1.5, 2.5 };
    assert(tz_sum_float(decimals, 2) == 4.0);
    assert(tz_checksum(utf8, 6) == 744);
    assert(tz_text_length(text, 5) == 5 && tz_byte_length(utf8, 6) == 6);
    assert(allocations == 0 && live == 0);
    tsuzuri_i64_buffer copied;
    tz_copy_values(&copied, values, 3);
    assert(copied.len == 3 && copied.ptr != values && copied.ptr[2] == 3);
    values[2] = 99;
    assert(copied.ptr[2] == 3);
    tsuzuri_free(copied.ptr);
    tsuzuri_string_buffer copied_text;
    tz_copy_text(&copied_text, text, 5);
    assert(copied_text.len == 5 && memcmp(copied_text.ptr, text, sizeof(text)) == 0);
    tsuzuri_free(copied_text.ptr);
    tsuzuri_utf8string_buffer copied_utf8;
    tz_copy_utf8(&copied_utf8, utf8, 6);
    assert(copied_utf8.len == 6 && memcmp(copied_utf8.ptr, utf8, 6) == 0);
    tsuzuri_free(copied_utf8.ptr);
    tsuzuri_ubyte_buffer bytes;
    for (int index = 0; index < 1024; ++index) {
        tz_make_bytes(&bytes, 257);
        assert(bytes.len == 257 && bytes.ptr[255] == 255 && bytes.ptr[256] == 0);
        tsuzuri_free(bytes.ptr);
        assert(live == 0);
    }
    tz_update(&result, &outer);
    assert(result.inner.tiny == -1 && result.inner.wide == 1 && result.inner.flag == 1 && result.amount == 2.5);
    assert(tz_owned_record(&outer) == 0.5);
    tz_record_4Main_5Empty empty = { 7 }, empty_out;
    tz_empty_record(&empty_out, &empty);
    assert(empty_out.tz_empty == 0);
    void *allocated = tsuzuri_alloc(0);
    assert(allocated);
    tsuzuri_free(allocated);
    tsuzuri_free(NULL);
    assert(live == 0);
    return 0;
}
"#).unwrap();
    let script = root.join("host.mjs");
    fs::write(&script, r#"
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
const module = new WebAssembly.Module(readFileSync(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const api = new WebAssembly.Instance(module).exports;
const out = api.tsuzuri_alloc(32n);
const input = api.tsuzuri_alloc(32n);
new BigInt64Array(api.memory.buffer, input, 3).set([1n, 2n, 3n]);
assert.equal(api.tz_sum(input, 3n), 6n);
assert.equal(api.tz_sum(0, 0n), 0n);
api.tz_copy_values(out, input, 3n);
let view = new DataView(api.memory.buffer);
let pointer = view.getUint32(out, true), length = view.getBigInt64(out + 8, true);
assert.equal(length, 3n);
assert.deepEqual([...new BigInt64Array(api.memory.buffer, pointer, 3)], [1n, 2n, 3n]);
api.tsuzuri_free(pointer);
new Uint16Array(api.memory.buffer, input, 5).set([65, 0, 0xd800, 0xd83d, 0xde00]);
api.tz_copy_text(out, input, 5n);
view = new DataView(api.memory.buffer);
pointer = view.getUint32(out, true);
assert.equal(view.getBigInt64(out + 8, true), 5n);
assert.deepEqual([...new Uint16Array(api.memory.buffer, pointer, 5)], [65, 0, 0xd800, 0xd83d, 0xde00]);
api.tsuzuri_free(pointer);
const bytes = [65, 0, 0xf0, 0x9f, 0x98, 0x80];
new Uint8Array(api.memory.buffer, input, bytes.length).set(bytes);
api.tz_copy_utf8(out, input, BigInt(bytes.length));
view = new DataView(api.memory.buffer);
pointer = view.getUint32(out, true);
assert.deepEqual([...new Uint8Array(api.memory.buffer, pointer, bytes.length)], bytes);
api.tsuzuri_free(pointer);
view = new DataView(api.memory.buffer);
view.setInt32(input, 255, true); view.setUint32(input + 4, 65537, true); view.setInt32(input + 8, 9, true); view.setFloat64(input + 16, 1.5, true);
api.tz_update(out, input);
view = new DataView(api.memory.buffer);
assert.equal(view.getInt32(out, true), -1); assert.equal(view.getUint32(out + 4, true), 1); assert.equal(view.getInt32(out + 8, true), 1); assert.equal(view.getFloat64(out + 16, true), 2.5);
for (const count of [0n, 257n, 1000000n, 1000000n]) {
  api.tz_make_bytes(out, count);
  view = new DataView(api.memory.buffer);
  pointer = view.getUint32(out, true);
  assert.equal(view.getBigInt64(out + 8, true), count);
  if (count > 0) assert.equal(new Uint8Array(api.memory.buffer)[pointer + Number(count) - 1], Number((count - 1n) & 255n));
  api.tsuzuri_free(pointer);
}
for (const invoke of [()=>api.tz_sum(input,-1n),()=>api.tz_sum(0,1n),()=>api.tz_make_bytes(0,3n),()=>api.tz_update(out,0),()=>api.tz_sum(input+1,1n),()=>api.tsuzuri_alloc(-1n),()=>api.tz_sum(input,9223372036854775807n),()=>api.tz_sum(0xfffffff8,1n)]) assert.throws(invoke,WebAssembly.RuntimeError);
for (const invalid of [[0x80],[0xc0,0x80],[0xed,0xa0,0x80],[0xf4,0x90,0x80,0x80],[0xe0,0xa0]]) {
  new Uint8Array(api.memory.buffer, input, invalid.length).set(invalid);
  assert.throws(()=>api.tz_byte_length(input,BigInt(invalid.length)),WebAssembly.RuntimeError);
}
api.tsuzuri_free(input); api.tsuzuri_free(out); api.tsuzuri_free(0);
assert.ok(api.memory.buffer.byteLength <= 16 * 1024 * 1024);
"#).unwrap();
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    let cpp = root.join("header.cpp");
    fs::write(&cpp, "#include \"api.h\"\nstatic_assert(sizeof(tz_record_4Main_5Outer) == 24);\nstatic_assert(sizeof(tsuzuri_i64_buffer) == 16);\nint main() { return 0; }\n").unwrap();
    let checked_header = Command::new(&clang)
        .args([
            "--driver-mode=g++",
            "-std=c++20",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fsyntax-only",
        ])
        .arg(&cpp)
        .output()
        .unwrap();
    assert!(
        checked_header.status.success(),
        "{}",
        String::from_utf8_lossy(&checked_header.stderr)
    );
    for optimization in [0, 3] {
        let executable = root.join(format!(
            "native-{optimization}{}",
            std::env::consts::EXE_SUFFIX
        ));
        let output = Command::new(&clang)
            .args([
                "-std=c11",
                "-Wno-override-module",
                "-Wall",
                "-Wextra",
                "-Werror",
                &format!("-O{optimization}"),
            ])
            .arg(&host)
            .arg(&native_ir)
            .args(if cfg!(windows) {
                &["-o"][..]
            } else {
                &["-lm", "-o"][..]
            })
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new(&executable).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        for index in 0..8 {
            assert!(
                !Command::new(&executable)
                    .arg(index.to_string())
                    .output()
                    .unwrap()
                    .status
                    .success(),
                "trap {index}"
            );
        }
        let wasm = root.join(format!("module-{optimization}.wasm"));
        tsuzuri::driver::build(
            &module,
            &project,
            &wasm,
            tsuzuri::driver::BuildOptions {
                target: tsuzuri::driver::Target::Wasm32,
                emit: tsuzuri::driver::Emit::Wasm,
                optimization: tsuzuri::driver::OptLevel::from_speed_level(optimization).unwrap(),
                trap_info: optimization == 3,
                ..Default::default()
            },
        )
        .unwrap();
        let output = Command::new("node")
            .arg(&script)
            .arg(&wasm)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn host_header_and_wrappers_are_deterministic_and_normalized() {
    let source = "record Inner { small: i8, flag: bool }\nrecord Outer { inner: Inner, restrict: i64 }\n\
        export def sum :: ref [i64] -> i64\nfn sum values = Array.sum values\n\
        export def buffer :: i64 -> [ubyte]\nfn buffer count = new [ubyte](count, index -> index as ubyte)\n\
        export def text :: ref string -> string\nfn text value = strdup value\n\
        export def record :: ref Outer -> Outer\nfn record value = deref value";
    let source = source
        .replace("def record ::", "def roundtrip ::")
        .replace("fn record value", "fn roundtrip value");
    let module = analyze(&source).unwrap();
    let header = tsuzuri::llvm::header(&module);
    assert!(header.contains("int64_t tz_sum(const int64_t *arg0_ptr, int64_t arg0_len)"));
    assert!(header.contains("void tz_buffer(tsuzuri_ubyte_buffer *out, int64_t arg0)"));
    assert!(header.contains(
        "void tz_text(tsuzuri_string_buffer *out, const uint16_t *arg0_ptr, int64_t arg0_len)"
    ));
    assert!(header.contains("tz_record_4Main_5Inner"));
    assert!(header.contains("int32_t small;") && header.contains("int32_t flag;"));
    assert!(header.contains("int64_t tz_restrict;"));
    assert!(header.contains("const tz_record_4Main_5Outer *arg0"));
    assert!(header.contains("void *tsuzuri_alloc(int64_t size)"));
    for wasm in [false, true] {
        let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, wasm).unwrap()
        );
        assert!(ir.contains("define i64 @tz_sum(ptr %arg0_ptr, i64 %arg0_len)"));
        assert!(ir.contains("define void @tz_buffer(ptr %out, i64 %arg0)"));
        assert!(ir.contains("define weak ptr @tsuzuri_alloc"));
    }
}

/// The part of a header between its first line of `marker` and the end of the guard it opens.
fn guarded_block<'a>(header: &'a str, marker: &str, end: &str) -> &'a str {
    let start = header
        .find(marker)
        .unwrap_or_else(|| panic!("{marker}\n{header}"));
    let length = header[start..].find(end).unwrap() + end.len();
    &header[start..start + length]
}

#[test]
fn headers_of_several_libraries_share_guarded_tagged_declarations() {
    use std::{fs, process::Command};
    // Two libraries that export the record and the handle of the same module, and a third whose
    // record of that name has another field.
    let shared = "extern type Counter\nrecord Point { x: f64, y: f64 }";
    let first = tsuzuri::analyze_modules(&[
        ("Geo.tz", shared),
        (
            "Main.tz",
            "export def norm :: ref Geo.Point -> f64\nfn norm p = p.x + p.y\n\
             export def keep :: Geo.Counter -> Geo.Counter\nfn keep counter = counter\n\
             export def greet :: ref string -> string\nfn greet name = strdup name",
        ),
    ])
    .unwrap();
    let second = tsuzuri::analyze_modules(&[
        ("Geo.tz", shared),
        (
            "Main.tz",
            "export def origin :: i64 -> Geo.Point\nfn origin n = Geo.Point { x: n as f64, y: 0.0 }\n\
             export def pass :: Geo.Counter -> Geo.Counter\nfn pass counter = counter\n\
             export def total :: ref [i64] -> i64\nfn total values = Array.sum values",
        ),
    ])
    .unwrap();
    let other = tsuzuri::analyze_modules(&[
        ("Geo.tz", "record Point { x: f64, y: f64, z: f64 }"),
        (
            "Main.tz",
            "export def lift :: i64 -> Geo.Point\nfn lift n = Geo.Point { x: 0.0, y: 0.0, z: n as f64 }",
        ),
    ])
    .unwrap();
    let scalars =
        tsuzuri::analyze("export def add :: i64 -> i64 -> i64\nfn add a b = a + b").unwrap();
    let a = tsuzuri::llvm::header(&first);
    let b = tsuzuri::llvm::header(&second);
    let a_trap = tsuzuri::llvm::header_with(&first, true);
    let scalars_trap = tsuzuri::llvm::header_with(&scalars, true);
    let c = tsuzuri::llvm::header(&other);
    assert_eq!(
        a,
        tsuzuri::llvm::header(&first),
        "the header is deterministic"
    );
    // Every header that names a shared type carries the same block, whatever its module uses.
    let common = guarded_block(
        &a,
        "/* Shared by every Tsuzuri header",
        "#endif\n#endif\n#endif\n",
    );
    for header in [&b, &a_trap, &scalars_trap, &c] {
        assert_eq!(
            guarded_block(
                header,
                "/* Shared by every Tsuzuri header",
                "#endif\n#endif\n#endif\n"
            ),
            common
        );
    }
    for line in [
        "#ifndef TSUZURI_COMMON_DECLARATIONS_1\n#ifdef TSUZURI_COMMON_DECLARATIONS_VERSION\n#error ",
        "#else\n#define TSUZURI_COMMON_DECLARATIONS_1\n#define TSUZURI_COMMON_DECLARATIONS_VERSION 1\n",
        "typedef struct tsuzuri_i64_slice { const int64_t *ptr; int64_t len; } tsuzuri_i64_slice;\n",
        "typedef struct tsuzuri_string_buffer { uint16_t *ptr; int64_t len; } tsuzuri_string_buffer;\n",
        "typedef struct tsuzuri_utf8string_buffer { uint8_t *ptr; int64_t len; } tsuzuri_utf8string_buffer;\n",
        "#ifndef TSUZURI_TRAP_INFO_DEFINED\n#define TSUZURI_TRAP_INFO_DEFINED\ntypedef struct tsuzuri_trap_info {\n",
    ] {
        assert!(common.contains(line), "{line}\n{common}");
    }
    // A header of scalars alone has nothing to share.
    assert!(!tsuzuri::llvm::header(&scalars).contains("TSUZURI_"));
    // Every struct has a tag: two untagged structs of one shape are two types in C and C++.
    for header in [&a, &b, &a_trap, &scalars_trap, &c] {
        assert!(!header.contains("typedef struct {"), "{header}");
    }
    // The record and the handle each stand behind a guard of their own, and the guard's value names
    // the record's fields.
    let record = |header: &str| {
        guarded_block(
            header,
            "#ifndef TSUZURI_LAYOUT_tz_record_3Geo_5Point\n",
            "#endif\n",
        )
        .to_owned()
    };
    assert_eq!(record(&a), record(&b));
    assert!(record(&a).contains("typedef struct tz_record_3Geo_5Point {\n    double x;\n    double y;\n} tz_record_3Geo_5Point;\n#elif TSUZURI_LAYOUT_tz_record_3Geo_5Point != 0x"));
    assert_ne!(record(&a).lines().nth(1), record(&c).lines().nth(1));
    let handle = "#ifndef TSUZURI_HANDLE_tz_handle_3Geo_7Counter\n#define TSUZURI_HANDLE_tz_handle_3Geo_7Counter\ntypedef struct tz_handle_3Geo_7Counter_s *tz_handle_3Geo_7Counter;\n#endif\n";
    assert!(a.contains(handle) && b.contains(handle));

    // C11, C99 and C++17 read the headers together; a record of other fields and a block of another
    // version stop with their #error.
    let root = std::env::temp_dir().join(format!("tsuzuri-headers-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let version_2 = a
        .replace(
            "TSUZURI_COMMON_DECLARATIONS_1",
            "TSUZURI_COMMON_DECLARATIONS_2",
        )
        .replace(
            "TSUZURI_COMMON_DECLARATIONS_VERSION 1",
            "TSUZURI_COMMON_DECLARATIONS_VERSION 2",
        );
    for (name, text) in [
        ("a.h", &a),
        ("b.h", &b),
        ("a_trap.h", &a_trap),
        ("scalars_trap.h", &scalars_trap),
        ("c.h", &c),
        ("version_2.h", &version_2),
    ] {
        fs::write(root.join(name), text).unwrap();
    }
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    let compile = |includes: &[&str], language: &[&str]| {
        let source = root.join("unit.c");
        let mut text: String = includes
            .iter()
            .map(|name| format!("#include \"{name}\"\n"))
            .collect();
        text.push_str("int main(void) { return 0; }\n");
        fs::write(&source, text).unwrap();
        Command::new(&clang)
            .args(language)
            .args(["-Wall", "-Wextra", "-pedantic", "-Werror", "-fsyntax-only"])
            .arg(&source)
            .output()
            .unwrap()
    };
    let languages: [&[&str]; 3] = [&["-std=c11"], &["-std=c99"], &["-x", "c++", "-std=c++17"]];
    for language in languages {
        let output = compile(&["a.h", "b.h", "a_trap.h", "scalars_trap.h"], language);
        assert!(
            output.status.success(),
            "{language:?}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        for (includes, message) in [
            (
                ["a.h", "c.h"],
                "tz_record_3Geo_5Point has other fields in another Tsuzuri header",
            ),
            (
                ["version_2.h", "b.h"],
                "Tsuzuri headers with different versions of the common declarations cannot be included together",
            ),
        ] {
            let output = compile(&includes, language);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                !output.status.success() && stderr.contains(message),
                "{language:?} {includes:?}\n{stderr}"
            );
            // The #error is the only error: the guard keeps the second definition out.
            assert_eq!(stderr.matches("error:").count(), 1, "{stderr}");
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn record_header_names_keep_module_boundaries_and_type_arguments() {
    let module = tsuzuri::analyze_modules(&[
        ("A_B.tz", "record C { value: i64 }\nexport def first :: C -> C\nfn first value = value"),
        ("A.tz", "record B_C { value: i64 }\nrecord Pair<'a> { value: 'a }\nexport def second :: B_C -> B_C\nfn second value = value\nexport def pair :: Pair<i64> -> Pair<i64>\nfn pair value = value"),
    ]).unwrap();
    let header = tsuzuri::llvm::header(&module);
    assert!(header.contains("tz_record_3A_B_1C"));
    assert!(header.contains("tz_record_1A_3B_C"));
    assert!(header.contains("tz_record_1A_4Pair_T3_693634"));
    for wasm in [false, true] {
        tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, wasm).unwrap();
    }
}

#[test]
fn classifies_borrowed_buffers_owned_results_and_scalar_records() {
    for source in [
        "export def sum :: ref [i64] -> i64\nfn sum values = Array.sum values",
        "export def mean :: ref [f64] -> f64\nfn mean values = Array.sum values / values.length as f64",
        "export def bytes :: i64 -> [ubyte]\nfn bytes count = new [ubyte](count, index -> index as ubyte)",
        "export def text :: ref string -> string\nfn text value = strdup value",
        "export def text :: ref utf8string -> utf8string\nfn text value = Utf8String.clone value",
        "record Inner { small: i8, flag: bool }\nrecord Outer { inner: Inner, count: i64 }\nexport def update :: ref Outer -> Outer\nfn update value = { deref value with count = value.count + 1 }",
        "record Pair<'a> { first: 'a, second: 'a }\nexport def pair :: Pair<i64> -> Pair<i64>\nfn pair value = value",
        // NC12: a native export takes a shared array of 8-bit to 64-bit integers or `f32` (WebAssembly refuses it
        // when it emits the module: `tests/ffi_numeric_buffers.rs`).
        "export def count :: ref [i32] -> i64\nfn count values = values.length",
        "export def count :: ref [f32] -> i64\nfn count values = values.length",
    ] {
        analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    }
    for source in [
        "export def bad :: [i64] -> i64\nfn bad values = values.length",
        "export def bad :: ref mut [i64] -> unit\nfn bad values = ()",
        "export def bad :: ref [bool] -> i64\nfn bad values = values.length",
        "export def bad :: ref [f16] -> i64\nfn bad values = values.length",
        "export def bad :: [i32]\nfn bad = [1i32]",
        "export def bad :: ref [string] -> i64\nfn bad values = values.length",
        "export def bad :: ref i64 -> i64\nfn bad value = deref value",
        "record Owned { text: string }\nexport def bad :: Owned -> i64\nfn bad value = value.text.length",
        "record Collision { restrict: i64, tz_restrict: i64 }\nexport def bad :: Collision -> i64\nfn bad value = value.restrict",
    ] {
        assert_eq!(analyze(source).unwrap_err().code, "E1008", "{source}");
    }
}

#[test]
fn exports_and_callbacks_preserve_c_abi_while_internal_calls_use_fastcc() {
    let sources = &[
        (
            "Helper.tz",
            "def step :: ref [i64] -> (i64 * i64 * i64)\n\
             fn step xs = (xs.length, xs[0], xs[xs.length - 1])\n",
        ),
        (
            "Main.tz",
            "@trusted\n\
             extern \"host_apply\" def host_apply :: FnPtr<i64 -> i64> -> i64 -> i64\n\
             def cb :: i64 -> i64 = \\x -> x + 1\n\
             export def compute :: ref [i64] -> i64\n\
             fn compute xs = {\n\
                 let (n, first, last) = Helper.step xs;\n\
                 host_apply (FnPtr.of cb) (n + first + last)\n\
             }\n",
        ),
    ];
    let module = tsuzuri::analyze_modules(sources).unwrap();
    let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, false).unwrap();
    // Public export wrapper and C callback wrapper keep the platform C calling convention.
    let export_def = ir
        .lines()
        .find(|line| line.starts_with("define ") && line.contains("@tz_compute("))
        .unwrap();
    assert!(!export_def.contains("fastcc"), "{export_def}");
    let cb_def = ir
        .lines()
        .find(|line| line.starts_with("define ") && line.contains("@tz.callback.Main.cb("))
        .unwrap();
    assert!(!cb_def.contains("fastcc"), "{cb_def}");
    // Extern import declaration keeps `ccc`.
    let ext_decl = ir
        .lines()
        .find(|line| line.starts_with("declare ") && line.contains("@host_apply("))
        .unwrap();
    assert!(!ext_decl.contains("fastcc"), "{ext_decl}");
    // Internal functions and calls use `fastcc`.
    assert!(
        ir.contains("define internal fastcc { i64, i64, i64 } @tz.fn.Helper.step("),
        "{ir}"
    );
    assert!(
        ir.contains("call fastcc { i64, i64, i64 } @tz.fn.Helper.step("),
        "{ir}"
    );
    // WASM export wrapper also preserves `ccc` while calling internal `fastcc` helpers.
    let wasm_module = tsuzuri::analyze_modules(&[
        sources[0],
        (
            "Main.tz",
            "export def compute :: ref [i64] -> i64\n\
             fn compute xs = { let (n, first, last) = Helper.step xs; n + first + last }\n",
        ),
    ])
    .unwrap();
    let wasm_ir =
        tsuzuri::llvm::emit_target(&wasm_module, tsuzuri::llvm::Entry::Library, true).unwrap();
    assert!(
        wasm_ir
            .lines()
            .find(|line| line.starts_with("define ") && line.contains("@tz_compute("))
            .is_some_and(|line| !line.contains("fastcc")),
        "{wasm_ir}"
    );
    assert!(
        wasm_ir.contains("call fastcc { i64, i64, i64 } @tz.fn.Helper.step("),
        "{wasm_ir}"
    );
    let ir = tsuzuri::llvm::emit(&module, tsuzuri::llvm::Entry::Library).unwrap();
    let units = tsuzuri::llvm::split::split(&tsuzuri::llvm::split::SplitInput {
        ir: &ir,
        modules: &["Helper", "Main"],
    })
    .unwrap();
    let helper_unit = units.iter().find(|u| u.name == "m.Helper").unwrap();
    let main_unit = units.iter().find(|u| u.name == "m.Main").unwrap();
    assert!(
        helper_unit
            .text
            .contains("define hidden fastcc { i64, i64, i64 } @tz.fn.Helper.step(%tz.array %arg0)"),
        "{}",
        helper_unit.text
    );
    assert!(
        main_unit
            .text
            .contains("declare hidden fastcc { i64, i64, i64 } @tz.fn.Helper.step(%tz.array)"),
        "{}",
        main_unit.text
    );
}

#[test]
fn pr36_scoped_export_boundaries_skip_pure_exports_and_wait_for_direct_closure_dyn_and_drop() {
    use std::{
        fs,
        path::Path,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn def_body<'a>(ir: &'a str, name: &str) -> &'a str {
        let needle = format!("@{name}(");
        let start = ir
            .lines()
            .position(|line| line.starts_with("define ") && line.contains(&needle))
            .unwrap_or_else(|| panic!("missing @{name} in\n{ir}"));
        let offset: usize = ir.lines().take(start).map(|line| line.len() + 1).sum();
        let rest = &ir[offset..];
        &rest[..rest.find("\n}\n").map_or(rest.len(), |end| end + 2)]
    }

    // 1. Pure-Tsuzuri module (no extern): verify IR omits scope enter/leave and preemption poll on
    //    pure exports/recursion while preserving scope boundaries on direct, closure, dyn,
    //    Routine.scope, and Drop spawns.
    let pure_ir_source = r#"
class Spawner<'a> {
    def trigger :: ref 'a -> i64 -> i64
}

def rec pure_fib :: i64 -> i64
fn rec pure_fib n = if n < 2 then n else pure_fib (n - 1) + pure_fib (n - 2)

export def pure_add :: i64 -> i64
fn pure_add n = n + 1

export def pure_rec :: i64 -> i64
fn pure_rec n = pure_fib n

export def direct_spawn :: i64 -> i64
fn direct_spawn n =
    tzroutine { () }
    n

def run_action :: (unit -> unit) -> unit
fn run_action f = f ()

export def closure_spawn :: i64 -> i64
fn closure_spawn n =
    run_action (\() -> tzroutine { () })
    n

record DynSpawner { tag: i64 }
instance Spawner<DynSpawner> {
    fn trigger s n =
        let value = s.tag + n
        tzroutine { let _ = value }
        n
}

def call_dyn :: ref (dyn Spawner) -> i64 -> i64
fn call_dyn s n = Spawner.trigger s n

export def dyn_spawn :: i64 -> i64
fn dyn_spawn n =
    let s: dyn Spawner = Dyn.of (DynSpawner { tag: n })
    call_dyn (ref s) n

export def scope_spawn :: i64 -> i64
fn scope_spawn n =
    let res = Routine.scope (ref n) 2 (\shared idx -> deref shared + idx)
    res[0] + res[1]

record DropSpawner { tag: i64 }
instance Drop<DropSpawner> {
    fn drop s =
        let value = s.tag
        tzroutine { let _ = value }
}

export def drop_spawn :: i64 -> i64
fn drop_spawn n =
    let _g = DropSpawner { tag: n }
    n

def seq_start :: i64 -> i64
fn seq_start n =
    tzroutine { let _ = n }
    n

export def seq_map_spawn :: i64 -> i64
fn seq_map_spawn n =
    let xs = [n]
    let ys = Array.to_seq (ref xs) |> Seq.map seq_start |> Seq.to_array
    ys.length

record SeqJob { tag: i64 }
instance Drop<SeqJob> {
    fn drop job =
        let value = job.tag
        tzroutine { let _ = value }
}

export def seq_hold :: i64 -> i64
fn seq_hold n =
    let jobs = Seq.unfold (\job -> Maybe.Some (0i32, job)) (Arc.new (SeqJob { tag: n }))
    Anchor.detach_shared (Anchor.create_shared (Mutex.create (Vec.of_array [jobs])))

export def seq_release :: i64 -> i64
fn seq_release held = if Anchor.release_shared held then 1 else 0
"#;
    let pure_module = analyze(pure_ir_source).unwrap();
    let ir = tsuzuri::llvm::emit(&pure_module, tsuzuri::llvm::Entry::Library).unwrap();
    assert_eq!(
        ir,
        tsuzuri::llvm::emit(&pure_module, tsuzuri::llvm::Entry::Library).unwrap(),
        "IR must be deterministic"
    );
    for pure_export in ["tz_pure_add", "tz_pure_rec"] {
        let body = def_body(&ir, pure_export);
        assert!(
            !body.contains("@tsuzuri_tz_scope_enter")
                && !body.contains("@tsuzuri_tz_boundary_leave"),
            "{pure_export} must not enter/leave a tzroutine scope:\n{body}"
        );
        assert!(
            !body.contains("probe-stack"),
            "{pure_export} must not carry probe-stack:\n{body}"
        );
    }
    assert!(
        !def_body(&ir, "tz.fn.Main.pure_fib").contains("@tz.preempt.poll"),
        "{}",
        def_body(&ir, "tz.fn.Main.pure_fib")
    );
    for spawning_export in [
        "tz_direct_spawn",
        "tz_closure_spawn",
        "tz_dyn_spawn",
        "tz_scope_spawn",
        "tz_drop_spawn",
        "tz_seq_map_spawn",
        "tz_seq_release",
    ] {
        let body = def_body(&ir, spawning_export);
        assert_eq!(
            body.matches("call ptr @tsuzuri_tz_scope_enter()").count(),
            1,
            "{spawning_export} must enter a tzroutine scope:\n{body}"
        );
        assert!(
            body.contains("call void @tsuzuri_tz_boundary_leave(ptr %tz.scope)"),
            "{spawning_export} must leave a tzroutine scope before returning:\n{body}"
        );
    }

    // 2. Live C ABI execution test: verify direct, closure, dyn, Routine.scope, and Drop spawns
    //    actually block until their spawned tzroutines finish before returning to C (D-61 / S1).
    let runtime_source = r#"
extern def record_done :: i64 -> unit

class Spawner<'a> {
    def trigger :: ref 'a -> i64 -> i64
}

export def pure_add :: i64 -> i64
fn pure_add n = n + 1

export def direct_spawn :: i64 -> i64
fn direct_spawn tag =
    tzroutine {
        Time.sleep (15 * Time.millisecond())
        record_done tag
    }
    tag

def run_action :: (unit -> unit) -> unit
fn run_action f = f ()

export def closure_spawn :: i64 -> i64
fn closure_spawn tag =
    run_action (\() -> tzroutine {
        Time.sleep (15 * Time.millisecond())
        record_done tag
    })
    tag

record DynSpawner { tag: i64 }
instance Spawner<DynSpawner> {
    fn trigger s n =
        let value = s.tag + n
        tzroutine {
            Time.sleep (15 * Time.millisecond())
            record_done value
        }
        value
}

def call_dyn :: ref (dyn Spawner) -> i64 -> i64
fn call_dyn s n = Spawner.trigger s n

export def dyn_spawn :: i64 -> i64
fn dyn_spawn tag =
    let s: dyn Spawner = Dyn.of (DynSpawner { tag: tag })
    call_dyn (ref s) 0

export def scope_spawn :: i64 -> i64
fn scope_spawn tag =
    let res = Routine.scope (ref tag) 2 (\shared idx -> {
        let v = deref shared;
        tzroutine {
            Time.sleep (15 * Time.millisecond())
            record_done v
        };
        v + idx
    })
    res[0] + res[1]

record DropSpawner { tag: i64 }
instance Drop<DropSpawner> {
    fn drop s =
        let v = s.tag
        tzroutine {
            Time.sleep (15 * Time.millisecond())
            record_done v
        }
}

export def drop_spawn :: i64 -> i64
fn drop_spawn tag =
    let _g = DropSpawner { tag: tag }
    tag

def seq_start :: i64 -> i64
fn seq_start tag =
    tzroutine {
        Time.sleep (15 * Time.millisecond())
        record_done tag
    }
    tag

export def seq_map_spawn :: i64 -> i64
fn seq_map_spawn tag =
    let xs = [tag]
    let ys = Array.to_seq (ref xs) |> Seq.map seq_start |> Seq.to_array
    ys[0]

record SeqJob { tag: i64 }
instance Drop<SeqJob> {
    fn drop job =
        let v = job.tag
        tzroutine {
            Time.sleep (15 * Time.millisecond())
            record_done v
        }
}

export def seq_hold :: i64 -> i64
fn seq_hold tag =
    let jobs = Seq.unfold (\job -> Maybe.Some (0i32, job)) (Arc.new (SeqJob { tag: tag }))
    Anchor.detach_shared (Anchor.create_shared (Mutex.create (Vec.of_array [jobs])))

export def seq_release :: i64 -> i64
fn seq_release held = if Anchor.release_shared held then 1 else 0
"#;
    let runtime_module = analyze(runtime_source).unwrap();
    let runtime_ir = tsuzuri::llvm::emit(&runtime_module, tsuzuri::llvm::Entry::Library).unwrap();
    assert!(
        !def_body(&runtime_ir, "tz_pure_add").contains("@tsuzuri_tz_scope_enter"),
        "tz_pure_add must skip scope enter/leave even when other exports spawn"
    );

    let root = std::env::temp_dir().join(format!(
        "tsuzuri-pr36-abi-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("api.h"), tsuzuri::llvm::header(&runtime_module)).unwrap();
    let ir_path = root.join("lib.ll");
    fs::write(&ir_path, &runtime_ir).unwrap();
    let host_c = root.join("host.c");
    fs::write(
        &host_c,
        r#"
#undef NDEBUG
#include <assert.h>
#include <stdatomic.h>
#include <stdint.h>
#include "api.h"

static _Atomic int64_t completed = 0;

void tsuzuri_host_Main_record_done(int64_t tag) {
    atomic_fetch_add_explicit(&completed, tag, memory_order_acq_rel);
}

int main(void) {
    assert(tz_pure_add(41) == 42);
    assert(atomic_load_explicit(&completed, memory_order_acquire) == 0);

    assert(tz_direct_spawn(1) == 1);
    assert(atomic_load_explicit(&completed, memory_order_acquire) == 1);

    assert(tz_closure_spawn(10) == 10);
    assert(atomic_load_explicit(&completed, memory_order_acquire) == 11);

    assert(tz_dyn_spawn(100) == 100);
    assert(atomic_load_explicit(&completed, memory_order_acquire) == 111);

    assert(tz_scope_spawn(1000) == 2001);
    assert(atomic_load_explicit(&completed, memory_order_acquire) == 2111);

    assert(tz_drop_spawn(10000) == 10000);
    assert(atomic_load_explicit(&completed, memory_order_acquire) == 12111);

    assert(tz_seq_map_spawn(100000) == 100000);
    assert(atomic_load_explicit(&completed, memory_order_acquire) == 112111);

    int64_t held_seq = tz_seq_hold(1000000);
    assert(atomic_load_explicit(&completed, memory_order_acquire) == 112111);
    assert(tz_seq_release(held_seq) == 1);
    assert(atomic_load_explicit(&completed, memory_order_acquire) == 1112111);

    assert(tz_pure_add(99) == 100);
    assert(atomic_load_explicit(&completed, memory_order_acquire) == 1112111);
    return 0;
}
"#,
    )
    .unwrap();

    let runtime_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/runtime");
    let tzroutine_c = runtime_dir.join("tzroutine.c");
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    for opt in [0, 3] {
        let exe = root.join(format!("abi-O{opt}{}", std::env::consts::EXE_SUFFIX));
        let mut cmd = Command::new(&clang);
        cmd.args([
            "-std=c11",
            "-Wno-override-module",
            &format!("-O{opt}"),
            "-I",
        ])
        .arg(&runtime_dir)
        .arg(&host_c)
        .arg(&ir_path)
        .arg(&tzroutine_c);
        if cfg!(windows) {
            cmd.arg("-D_CRT_SECURE_NO_WARNINGS");
        } else if cfg!(target_os = "macos") {
            cmd.args(["-D_DARWIN_C_SOURCE", "-pthread", "-lm"]);
        } else {
            cmd.args(["-D_GNU_SOURCE", "-pthread", "-lm"]);
        }
        cmd.arg("-o").arg(&exe);
        let built = cmd.output().unwrap();
        assert!(
            built.status.success(),
            "clang -O{opt} failed:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let run = Command::new(&exe).output().unwrap();
        assert!(
            run.status.success(),
            "host -O{opt} failed:\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn gd57_exports_matching_runtime_names_do_not_collide() {
    use std::{
        fs,
        path::Path,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    use tsuzuri::driver::{self, Backend, BuildOptions, Emit, OptLevel, Target};
    use tsuzuri::llvm::Allocator;

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/export_runtime_names/Main.tz");
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-gd57-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();

    let fixture_project = driver::Project::load(&fixture).unwrap();
    let fixture_module = fixture_project.analyze().unwrap();
    let expected = "10\n1.1752011936438014\n2.718281828459045\nheap-12-7-3-4-2\n500\n";
    let native_configs = [
        ("fast-o0", OptLevel::O0, Backend::Fast, Allocator::System),
        ("llvm-o0", OptLevel::O0, Backend::Llvm, Allocator::System),
        ("llvm-o3", OptLevel::O3, Backend::Llvm, Allocator::System),
        ("small-o0", OptLevel::O0, Backend::Fast, Allocator::Small),
        ("small-o3", OptLevel::O3, Backend::Llvm, Allocator::Small),
    ];
    for (label, optimization, backend, allocator) in native_configs {
        let exe = root.join(if cfg!(windows) {
            format!("{label}.exe")
        } else {
            label.to_owned()
        });
        let options = BuildOptions {
            optimization,
            backend,
            allocator,
            emit: Emit::Executable,
            cache: false,
            ..BuildOptions::default()
        };
        driver::build(&fixture_module, &fixture_project, &exe, options)
            .unwrap_or_else(|err| panic!("{label} build failed: {err:?}"));
        let run = Command::new(&exe).output().unwrap();
        assert!(
            run.status.success(),
            "{label} run failed: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n"),
            expected,
            "{label}"
        );
    }

    // Representative one-line exports across all 7 renamed runtime families build as `-O3` objects.
    for name in [
        "math_tan",
        "bid64_mul",
        "rat64_op",
        "fix64_mul_mode",
        "soft_op",
        "small_alloc",
        "format_limbs_decimal",
    ] {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("Main.tz");
        let obj = dir.join("out.o");
        fs::write(
            &src,
            format!("export def {name} :: i64 -> i64 = \\n -> n + 1\n"),
        )
        .unwrap();
        let project = driver::Project::load(&src).unwrap();
        let module = project.analyze().unwrap();
        driver::build(
            &module,
            &project,
            &obj,
            BuildOptions {
                optimization: OptLevel::O3,
                emit: Emit::Object,
                cache: false,
                ..BuildOptions::default()
            },
        )
        .unwrap_or_else(|err| panic!("{name} object build failed: {err:?}"));
    }

    // Confirm wasm32 builds `cents` cleanly at `-O0` and `-O3` without runtime collisions.
    let lib_dir = root.join("lib");
    fs::create_dir_all(&lib_dir).unwrap();
    let lib_src = lib_dir.join("Main.tz");
    fs::write(
        &lib_src,
        "export def bid64_add :: i64 -> i64 -> i64 = \\a b -> a + b\n\
         export def cents :: i64 -> i64 = \\n ->\n    let price = 1.25d64\n    let mut total = 0.0d64\n    for _i in 1 ..= n do\n        total = total + price\n    (total * 100.0d64) as i64\n",
    )
    .unwrap();
    let lib_project = driver::Project::load(&lib_src).unwrap();
    let lib_module = lib_project.analyze().unwrap();
    for (label, opt) in [("wasm-o0", OptLevel::O0), ("wasm-o3", OptLevel::O3)] {
        let wasm = root.join(format!("{label}.wasm"));
        driver::build(
            &lib_module,
            &lib_project,
            &wasm,
            BuildOptions {
                target: Target::Wasm32,
                optimization: opt,
                emit: Emit::Wasm,
                cache: false,
                ..BuildOptions::default()
            },
        )
        .unwrap_or_else(|err| panic!("{label} build failed: {err:?}"));
        let run = Command::new("node")
            .args([
                "-e",
                "const fs=require('node:fs'); const inst=new WebAssembly.Instance(new WebAssembly.Module(fs.readFileSync(process.argv[1]))); if (inst.exports.tz_cents(4n) !== 500n) process.exit(1);",
            ])
            .arg(&wasm)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{label} cents(4) mismatch: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }

    let _ = fs::remove_dir_all(&root);
}
