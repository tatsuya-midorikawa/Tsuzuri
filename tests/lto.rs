//! `--emit bitcode` (PR08): the target attributes of the IR, the bitcode of a build, and the hosts that link it.

use crate::common;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::collections::BTreeSet;
#[cfg(unix)]
use std::ffi::OsStr;
#[cfg(unix)]
use std::sync::OnceLock;

use tsuzuri::diagnostic::Diagnostic;
use tsuzuri::driver::lto::{TargetAttributes, stamp_target_attributes};
#[cfg(unix)]
use tsuzuri::driver::lto::{is_bitcode, llvm_link_tool, probe_target_attributes};
use tsuzuri::driver::{self, BuildOptions, Emit, Project};
#[cfg(unix)]
use tsuzuri::driver::{Cpu, OptLevel};
use tsuzuri::llvm::{Allocator, EmitOptions, Entry, F16Path};

fn clang() -> OsString {
    std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into())
}

/// A new directory for one test, which the test removes when it succeeds.
fn scratch(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // `cargo test` runs the tests of this file as threads of one process, so two of them can ask for
    // the same name at the same clock value (every test that calls `wasm_tools` probes in
    // "wasm-probe"): every call takes its own number.
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-lto-{name}-{}-{}-{}",
        std::process::id(),
        CALLS.fetch_add(1, Ordering::Relaxed),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

const INPUT: &str = r#"%tz.string = type { ptr, i64 }
declare void @llvm.trap()
declare void @h() #1

define internal i64 @f(i64 %x) nounwind {
entry:
  ret i64 %x
}
define i64 @tz_f(i64 %x) nounwind !dbg !7 {
entry:
  ret i64 %x
}
define internal void @g(ptr %p) local_unnamed_addr #0 {
entry:
  ret void
}
define internal i32 @"f.cpu.avx2"(i32 %x) nounwind "target-features"="+avx2" {
entry:
  ret i32 %x
}
define internal i32 @bare() {
entry:
  ret i32 0
}
attributes #0 = { nounwind "no-trapping-math"="true" "tune-cpu"="generic" }
attributes #1 = { nounwind }
"#;

#[test]
fn stamps_the_cpu_and_keeps_the_features_of_a_cpu_version() {
    let cpu = TargetAttributes::new("cpu-x", Some("tune-y"), Some("+a,+b"));
    // The default build copies the CPU and its tuning only.
    let stamped = stamp_target_attributes(INPUT, &cpu.without_features()).unwrap();
    assert_eq!(
        stamped,
        r#"%tz.string = type { ptr, i64 }
declare void @llvm.trap()
declare void @h() #1

define internal i64 @f(i64 %x) nounwind #2 {
entry:
  ret i64 %x
}
define i64 @tz_f(i64 %x) nounwind #2 !dbg !7 {
entry:
  ret i64 %x
}
define internal void @g(ptr %p) local_unnamed_addr #0 {
entry:
  ret void
}
define internal i32 @"f.cpu.avx2"(i32 %x) nounwind "target-features"="+avx2" #3 {
entry:
  ret i32 %x
}
define internal i32 @bare() #2 {
entry:
  ret i32 0
}
attributes #0 = { nounwind "no-trapping-math"="true" "target-cpu"="cpu-x" "tune-cpu"="tune-y" }
attributes #1 = { nounwind }
attributes #2 = { "target-cpu"="cpu-x" "tune-cpu"="tune-y" }
attributes #3 = { "target-cpu"="cpu-x" "tune-cpu"="tune-y" }
"#
    );
    // `--cpu native` copies the features too, except where a function names its own.
    let native = stamp_target_attributes(INPUT, &cpu).unwrap();
    assert!(native.contains(
        r#"attributes #0 = { nounwind "no-trapping-math"="true" "target-cpu"="cpu-x" "target-features"="+a,+b" "tune-cpu"="tune-y" }"#
    ));
    assert!(native.contains(
        r#"attributes #2 = { "target-cpu"="cpu-x" "target-features"="+a,+b" "tune-cpu"="tune-y" }"#
    ));
    assert!(
        native.contains(r#"attributes #3 = { "target-cpu"="cpu-x" "tune-cpu"="tune-y" }"#),
        "{native}"
    );
    assert!(native.contains(r#""f.cpu.avx2"(i32 %x) nounwind "target-features"="+avx2" #3 {"#));
    // The same input gives the same output, and a stamped module stays as it is.
    for attributes in [cpu.without_features(), cpu.clone()] {
        let once = stamp_target_attributes(INPUT, &attributes).unwrap();
        assert_eq!(once, stamp_target_attributes(INPUT, &attributes).unwrap());
        assert_eq!(once, stamp_target_attributes(&once, &attributes).unwrap());
    }
}

#[test]
fn stamps_a_module_without_definitions_and_without_a_tuning_cpu() {
    let declarations =
        "declare void @llvm.trap()\ndeclare i32 @f(i32) #0\nattributes #0 = { nounwind }\n";
    let attributes = TargetAttributes::new("x86-64", None, Some("+sse2"));
    assert_eq!(
        stamp_target_attributes(declarations, &attributes).unwrap(),
        declarations
    );
    assert_eq!(
        stamp_target_attributes("define void @f() {\nentry:\n  ret void\n}", &attributes).unwrap(),
        "define void @f() #0 {\nentry:\n  ret void\n}\nattributes #0 = { \"target-cpu\"=\"x86-64\" \"target-features\"=\"+sse2\" }\n"
    );
    // A group that names features of its own keeps them, and a group used with a function that has its own
    // gets none.
    let ir = "define void @a() #0 {\n}\ndefine void @b() #1 \"target-features\"=\"+avx2\" {\n}\nattributes #0 = { \"target-features\"=\"+own\" \"tune-cpu\"=\"old\" }\nattributes #1 = { nounwind }\n";
    assert_eq!(
        stamp_target_attributes(ir, &attributes).unwrap(),
        "define void @a() #0 {\n}\ndefine void @b() #1 \"target-features\"=\"+avx2\" {\n}\nattributes #0 = { \"target-cpu\"=\"x86-64\" \"target-features\"=\"+own\" }\nattributes #1 = { nounwind \"target-cpu\"=\"x86-64\" }\n"
    );
}

#[test]
fn stamps_a_definition_that_follows_a_closing_brace() {
    // IR joined from pieces that end without a newline puts the next `define` on the line of the brace. The runtime
    // pieces end with a newline since TZ15, and the stamp still reads such a line.
    let attributes = TargetAttributes::new("x86-64", None, None);
    assert_eq!(
        stamp_target_attributes(
            "define void @a() nounwind {\n  ret void\n}define internal void @b() nounwind {\n  ret void\n}\n",
            &attributes
        )
        .unwrap(),
        "define void @a() nounwind #0 {\n  ret void\n}define internal void @b() nounwind #0 {\n  ret void\n}\nattributes #0 = { \"target-cpu\"=\"x86-64\" }\n"
    );
}

#[test]
fn refuses_a_definition_it_cannot_stamp() {
    let attributes = TargetAttributes::new("x86-64", None, None);
    for (ir, why) in [
        ("define void @f()\n{\n}\n", "does not end with '{'"),
        ("define void f {\n}\n", "has no parameter list"),
    ] {
        let error = stamp_target_attributes(ir, &attributes).unwrap_err();
        assert_eq!(error.code, "E2002");
        assert!(
            error.message.starts_with(&format!(
                "cannot add target attributes to the LLVM IR: a definition {why}: "
            )),
            "{}",
            error.message
        );
    }
}

/// The groups of the `define` lines of `ir`, each with the text of its attribute list.
fn definition_attributes(ir: &str) -> Vec<(String, String)> {
    let groups: std::collections::BTreeMap<&str, &str> = ir
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("attributes #")?;
            let (number, list) = rest.split_once(" = {")?;
            Some((number, list))
        })
        .collect();
    ir.lines()
        // A definition may share the line of the `}` of the function before it.
        .map(|line| {
            line.strip_prefix('}')
                .filter(|rest| rest.starts_with("define "))
                .unwrap_or(line)
        })
        .filter(|line| line.starts_with("define "))
        .map(|line| {
            let name = line
                .split('@')
                .nth(1)
                .unwrap_or_default()
                .split('(')
                .next()
                .unwrap_or_default();
            let mut list = line.to_owned();
            for part in line.split(" #").skip(1) {
                let number: String = part.chars().take_while(char::is_ascii_digit).collect();
                if let Some(group) = groups.get(number.as_str()) {
                    list.push(' ');
                    list.push_str(group);
                }
            }
            (name.to_owned(), list)
        })
        .collect()
}

/// Checks the IR of a project: Clang reads it once it is stamped, every function has the CPU, and the
/// functions that name features keep them.
fn check_stamped(ir: &str, attributes: &TargetAttributes, directory: &Path, label: &str) {
    let stamped = stamp_target_attributes(ir, attributes)
        .unwrap_or_else(|error| panic!("{label}: {}", error.message));
    let input = directory.join("stamped.ll");
    let output = directory.join("parsed.ll");
    fs::write(&input, &stamped).unwrap();
    let result = Command::new(clang())
        .args([
            "-x",
            "ir",
            "-Wno-override-module",
            "-O0",
            "-Xclang",
            "-disable-llvm-passes",
            "-S",
            "-emit-llvm",
            "-o",
        ])
        .arg(&output)
        .arg(&input)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{label}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let parsed = fs::read_to_string(&output).unwrap();
    let before = definition_attributes(ir);
    let after = definition_attributes(&parsed);
    assert_eq!(before.len(), after.len(), "{label}");
    let cpu = format!("\"target-cpu\"=\"{}\"", attributes.cpu());
    for ((name, was), (_, now)) in before.iter().zip(&after) {
        assert!(now.contains(&cpu), "{label}: {name}: {now}");
        if let Some(at) = was.find("\"target-features\"=\"") {
            let own = &was[at..];
            let own = &own[..own[19..].find('"').unwrap() + 20];
            assert!(now.contains(own), "{label}: {name} lost {own}: {now}");
        }
    }
    assert_eq!(
        stamped,
        stamp_target_attributes(&stamped, attributes).unwrap(),
        "{label}"
    );
}

/// The IR that a native object build of the project at `path` writes, for a CPU that detects `levels`.
fn library_ir(path: &Path, levels: u8) -> Option<String> {
    let project = Project::load(path).ok()?;
    let module = project.analyze().ok()?;
    tsuzuri::llvm::emit_native_build_for(
        &module,
        EmitOptions {
            entry: Entry::Library,
            wasm: false,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        },
        &[],
        None,
        false,
        levels,
    )
    .ok()
    .map(|output| output.ir)
}

/// The examples and fixtures, sorted.
fn corpus_projects() -> Vec<PathBuf> {
    let mut projects: Vec<PathBuf> = ["examples", "tests/fixtures"]
        .iter()
        .flat_map(|base| fs::read_dir(root().join(base)).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    projects.sort();
    projects
}

/// The functions of `ir` that name target features of their own: the `@cpu` versions (F08).
fn feature_versions(ir: &str) -> usize {
    ir.lines()
        .filter(|line| line.starts_with("define ") && line.contains("\"target-features\"=\""))
        .count()
}

common::slices!(stamps_the_ir_of_every_fixture_and_example, 2:
    1 => stamps_the_ir_of_every_fixture_and_example_1_of_2,
    2 => stamps_the_ir_of_every_fixture_and_example_2_of_2,
);

/// Slice `slice` of `slices` of the examples and fixtures. That the corpus has versions that name features is
/// `stamps_the_ir_of_every_fixture_and_example_with_versions_that_name_features`.
fn stamps_the_ir_of_every_fixture_and_example(slice: usize, slices: usize) {
    let directory = scratch("corpus");
    let generic = TargetAttributes::new("x86-64", Some("generic"), None);
    let native = TargetAttributes::new(
        "skylake-avx512",
        Some("generic"),
        Some("+cmov,+cx8,+fxsr,+mmx,+sse,+sse2,+x87,+avx512f"),
    );
    let projects = corpus_projects();
    let (mut checked, mut versions) = (0, 0);
    for path in common::slice(&projects, slice, slices) {
        let label = path.file_name().unwrap().to_string_lossy().into_owned();
        // A CPU that detects the x86-64 levels, with the `@cpu` versions that name features of their own (F08).
        let Some(ir) = library_ir(path, 0b1110) else {
            continue;
        };
        versions += feature_versions(&ir);
        check_stamped(
            &ir,
            &native,
            &directory,
            &format!("{label} (x86-64, native)"),
        );
        check_stamped(&ir, &generic, &directory, &format!("{label} (x86-64)"));
        checked += 2;
        // AArch64 Linux has its own two levels.
        if feature_versions(&ir) > 0 {
            let ir = library_ir(path, 0b11_0000).unwrap();
            versions += feature_versions(&ir);
            check_stamped(&ir, &generic, &directory, &format!("{label} (AArch64)"));
            checked += 1;
        }
    }
    println!(
        "slice {} of {slices}: {checked} modules, {versions} versions that name features",
        slice + 1
    );
    // The whole corpus must reach at least 200 modules, and every project adds two or three. Each slice checks its
    // share (1/N) of this floor: together the slices imply it, and a slice below its share either lost projects or
    // was dealt fewer of the projects that emit.
    assert!(
        checked * slices >= 200,
        "slice {} of {slices}: only {checked} modules were checked, below the slice's share of the corpus floor of 200 modules (200 / {slices} = {:.1})",
        slice + 1,
        200.0 / slices as f64
    );
    fs::remove_dir_all(directory).unwrap();
}

/// The corpus has at least 50 versions that name features, counted as the slices of
/// `stamps_the_ir_of_every_fixture_and_example` count them. A few fixtures hold them all: the projects whose sources
/// name `@cpu` are read first, the others in their order (a stable sort), and the search ends when 50 are found.
#[test]
fn stamps_the_ir_of_every_fixture_and_example_with_versions_that_name_features() {
    fn names_cpu(directory: &Path) -> bool {
        fs::read_dir(directory).unwrap().any(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                names_cpu(&path)
            } else {
                path.extension().is_some_and(|extension| extension == "tz")
                    && fs::read_to_string(&path).unwrap().contains("@cpu")
            }
        })
    }
    let mut projects = corpus_projects();
    projects.sort_by_cached_key(|path| !names_cpu(path));
    let (mut read, mut versions) = (0, 0);
    for path in &projects {
        if versions >= 50 {
            break;
        }
        read += 1;
        let Some(ir) = library_ir(path, 0b1110) else {
            continue;
        };
        versions += feature_versions(&ir);
        if feature_versions(&ir) > 0 {
            versions += feature_versions(&library_ir(path, 0b11_0000).unwrap());
        }
    }
    println!("{read} projects: {versions} versions that name features");
    assert!(
        versions >= 50,
        "only {versions} versions that name features"
    );
}

#[test]
#[cfg(unix)]
fn probes_the_target_attributes_of_clang() {
    let directory = scratch("probe");
    let flags = [OsString::from("-fPIC")];
    let attributes = probe_target_attributes(&clang(), &flags, &directory).unwrap();
    assert!(!attributes.cpu().is_empty());
    assert!(
        attributes
            .features()
            .is_some_and(|features| features.starts_with('+') || features.starts_with('-'))
    );
    assert_eq!(
        attributes,
        probe_target_attributes(&clang(), &flags, &directory).unwrap()
    );
    // A Clang that is not there is a tool failure.
    let error =
        probe_target_attributes("tsuzuri-no-such-clang".as_ref(), &flags, &directory).unwrap_err();
    assert_eq!(error.code, "E2002");
    assert!(
        error
            .message
            .ends_with("bitcode output requires Clang that emits LLVM IR; set TSUZURI_CLANG")
    );
    fs::remove_dir_all(directory).unwrap();
}

const ADD: &str = "export def add :: i64 -> i64 -> i64\nfn add x y = x + y\n";

/// Exports that take a slice and return an array, so the program allocates.
#[cfg(unix)]
const BUFFERS: &str = r#"export def add :: i64 -> i64 -> i64
fn add x y = x + y

export def sum :: ref [i64] -> i64
fn sum values = Array.sum values

export def bytes :: i64 -> [ubyte]
fn bytes count = new [ubyte](count, \index -> index as ubyte)
"#;

/// Division traps on zero, which `--trap-mode return` hands to the host (E14).
#[cfg(unix)]
const TRAPS: &str = r#"export def div :: i64 -> i64 -> i64
fn div a b = a / b

export def sum_to :: i64 -> i64
fn sum_to count =
    let values = new [i64](count, \i -> i)
    Array.sum (ref values)
"#;

fn write(directory: &Path, name: &str, text: &str) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, text).unwrap();
    path
}

/// Builds the project at `source` into `output` through the library, as `tsuzuri build` does.
fn build(source: &Path, output: &Path, options: BuildOptions) -> Result<(), Diagnostic> {
    let project = Project::load(source).unwrap();
    let module = project.analyze().unwrap();
    driver::build(&module, &project, output, options).map(drop)
}

fn bitcode_options() -> BuildOptions {
    BuildOptions {
        emit: Emit::Bitcode,
        cache: false,
        ..BuildOptions::default()
    }
}

#[test]
#[cfg(windows)]
fn windows_builds_no_bitcode_yet() {
    let directory = scratch("windows");
    let source = write(&directory, "Main.tz", ADD);
    let error = build(&source, &directory.join("add.bc"), bitcode_options()).unwrap_err();
    assert_eq!(error.code, "E2000");
    assert!(
        error.message.contains("not supported on Windows"),
        "{}",
        error.message
    );
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(unix)]
const ADD_TOTAL: &str = "4999950000\n";

#[cfg(unix)]
const ADD_HOST: &str = r#"#include <stdint.h>
#include <stdio.h>

int64_t tz_add(int64_t x, int64_t y);

int main(void) {
    int64_t total = 0;
    for (int64_t i = 0; i < 100000; i++) total = tz_add(total, i);
    printf("%lld\n", (long long)total);
    return 0;
}
"#;

#[cfg(unix)]
const ADD_HOST_CPP: &str = r#"#include <cstdint>
#include <cstdio>

extern "C" std::int64_t tz_add(std::int64_t x, std::int64_t y);

int main() {
    std::int64_t total = 0;
    for (std::int64_t i = 0; i < 100000; i++) total = tz_add(total, i);
    std::printf("%lld\n", static_cast<long long>(total));
    return 0;
}
"#;

#[cfg(unix)]
const TZROUTINE_HOST: &str = r#"#include <stdint.h>
#include <stdio.h>

int64_t tz_sum_atomic(int64_t n);
int64_t tz_nested(int64_t depth);
int64_t tz_go_owned(void);

int main(void) {
    printf("%lld %lld %lld\n", (long long)tz_sum_atomic(10), (long long)tz_nested(3), (long long)tz_go_owned());
    return 0;
}
"#;

/// Allocates and frees arrays through the program's own heap functions; `-DCOUNTING` also reads the counts of
/// `--allocator counting`.
#[cfg(unix)]
const BUFFERS_HOST: &str = r#"#include <stdint.h>
#include <stdio.h>

typedef struct { uint8_t *ptr; int64_t len; } bytes_t;
int64_t tz_add(int64_t x, int64_t y);
int64_t tz_sum(const int64_t *values, int64_t length);
void tz_bytes(bytes_t *out, int64_t count);
void tsuzuri_free(void *ptr);
#ifdef COUNTING
typedef struct { uint64_t allocations, frees, live_bytes, peak_bytes; } stats_t;
void tsuzuri_alloc_stats(stats_t *stats);
#endif

int main(void) {
    int checked = 0;
    for (int round = 0; round < 100; round++) {
        bytes_t bytes;
        tz_bytes(&bytes, 257);
        checked += bytes.len == 257 && bytes.ptr[255] == 255 && bytes.ptr[256] == 0;
        tsuzuri_free(bytes.ptr);
    }
    int64_t values[] = {1, 2, 3};
    printf("%d %lld %lld\n", checked, (long long)tz_add(40, 2), (long long)tz_sum(values, 3));
#ifdef COUNTING
    stats_t stats;
    tsuzuri_alloc_stats(&stats);
    printf("%d %llu\n", stats.allocations >= 100 && stats.allocations == stats.frees, (unsigned long long)stats.live_bytes);
#endif
    return 0;
}
"#;

/// The host of `--allocator host` owns every block of the program and sees each one freed.
#[cfg(unix)]
const HOST_ALLOCATOR_HOST: &str = r#"#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct { uint8_t *ptr; int64_t len; } bytes_t;
void tz_bytes(bytes_t *out, int64_t count);
void tsuzuri_free(void *ptr);

static uint64_t live, allocations;
void *tsuzuri_host_alloc(uint64_t size, uint64_t align) { (void)align; live += size; allocations++; return malloc(size); }
void tsuzuri_host_free(void *ptr, uint64_t size, uint64_t align) { (void)align; live -= size; free(ptr); }
void *tsuzuri_host_realloc(void *ptr, uint64_t old_size, uint64_t new_size, uint64_t align) { (void)align; live += new_size; live -= old_size; return realloc(ptr, new_size); }

int main(void) {
    int checked = 0;
    for (int round = 0; round < 100; round++) {
        bytes_t bytes;
        tz_bytes(&bytes, 257);
        checked += bytes.len == 257 && bytes.ptr[255] == 255 && bytes.ptr[256] == 0;
        tsuzuri_free(bytes.ptr);
    }
    printf("%d %d %llu\n", checked, allocations >= 100, (unsigned long long)live);
    return 0;
}
"#;

#[cfg(unix)]
const TRAPS_HOST: &str = r#"#include <stdint.h>
#include <stdio.h>

typedef struct { uint32_t site; uint32_t kind; } trap_info;
int64_t tz_div(int64_t a, int64_t b);
int32_t tsuzuri_try_div(trap_info *trap, int64_t *result, int64_t a, int64_t b);
int64_t tz_sum_to(int64_t count);

int main(void) {
    trap_info trap;
    int64_t result = 0;
    int ok = tsuzuri_try_div(&trap, &result, 84, 2);
    int64_t quotient = result;
    int trapped = tsuzuri_try_div(&trap, &result, 1, 0);
    printf("%d %lld %d %lld %lld\n", ok, (long long)quotient, trapped != 0, (long long)tz_div(9, 3), (long long)tz_sum_to(100));
    return 0;
}
"#;

/// Whether `tool` starts and answers `--version`.
#[cfg(unix)]
fn runs(tool: &OsStr) -> bool {
    Command::new(tool)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

/// A test that needs `reason` skips on a developer's machine and fails on CI, which installs every tool.
#[cfg(unix)]
fn unavailable(reason: &str) {
    assert!(std::env::var_os("CI").is_none(), "{reason}");
    eprintln!("skipped: {reason}");
}

/// A tool of the LLVM that `llvm-link` comes from: the one beside it, else the one on `PATH`.
#[cfg(unix)]
fn llvm_tool(name: &str) -> Option<OsString> {
    let link = llvm_link_tool();
    let beside = Path::new(&link)
        .parent()
        .filter(|directory| !directory.as_os_str().is_empty())
        .map(|directory| directory.join(name).into_os_string());
    let found = beside
        .into_iter()
        .chain([OsString::from(name)])
        .find(|tool| runs(tool));
    if found.is_none() {
        unavailable(&format!(
            "{name} was not found: put the tools of the LLVM that Clang comes from next to Clang or on PATH"
        ));
    }
    found
}

/// The flags that make a link read bitcode: ThinLTO, and LLD on Linux, because GNU ld cannot read it.
#[cfg(unix)]
fn lto_flags() -> Vec<&'static str> {
    let mut flags = vec!["-O3", "-flto=thin"];
    if cfg!(target_os = "linux") {
        flags.push("-fuse-ld=lld");
    }
    flags
}

/// Whether the Clang of the build links with ThinLTO here; it is asked once.
#[cfg(unix)]
fn thinlto_link_works() -> bool {
    static WORKS: OnceLock<Result<(), String>> = OnceLock::new();
    let outcome = WORKS.get_or_init(|| {
        let directory = scratch("thinlto-probe");
        let source = write(&directory, "probe.c", "int main(void) { return 0; }\n");
        let result = Command::new(clang())
            .args(lto_flags())
            .arg(&source)
            .arg("-o")
            .arg(directory.join("probe"))
            .output();
        let outcome = match result {
            Ok(output) if output.status.success() => Ok(()),
            Ok(output) => Err(String::from_utf8_lossy(&output.stderr).into_owned()),
            Err(error) => Err(error.to_string()),
        };
        let _ = fs::remove_dir_all(directory);
        outcome
    });
    if let Err(reason) = outcome {
        unavailable(&format!("this Clang cannot link with -flto=thin: {reason}"));
    }
    outcome.is_ok()
}

/// Links `inputs` into `directory/name` with `compiler`, which must be the Clang that built them.
#[cfg(unix)]
fn link(
    compiler: &OsStr,
    directory: &Path,
    name: &str,
    inputs: &[&Path],
    lto: bool,
    extra: &[&str],
) -> PathBuf {
    let program = directory.join(name);
    let mut command = Command::new(compiler);
    if lto {
        command.args(lto_flags());
    } else {
        command.arg("-O3");
    }
    let result = command
        .args(inputs)
        .arg("-o")
        .arg(&program)
        .args(extra)
        .arg("-lm")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    program
}

#[cfg(unix)]
fn run(program: &Path) -> String {
    let output = Command::new(program).output().unwrap();
    assert!(
        output.status.success(),
        "{}: {} {}",
        program.display(),
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The symbols of a bitcode file, object, or executable as `(type, name)`, without the underscore of Mach-O.
#[cfg(unix)]
fn symbols(nm: &OsStr, file: &Path) -> Vec<(char, String)> {
    let output = Command::new(nm).arg(file).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace().rev();
            let name = fields.next()?;
            let kind = fields.next()?.chars().next()?;
            let name = if cfg!(target_vendor = "apple") {
                name.strip_prefix('_').unwrap_or(name)
            } else {
                name
            };
            Some((kind, name.to_owned()))
        })
        .collect()
}

/// The names that `file` defines with the given symbol types.
#[cfg(unix)]
fn defined(nm: &OsStr, file: &Path, kinds: &str) -> BTreeSet<String> {
    symbols(nm, file)
        .into_iter()
        .filter(|(kind, _)| kinds.contains(*kind))
        .map(|(_, name)| name)
        .collect()
}

/// The names that `file` defines with external linkage, of any kind (strong, weak, in the code or in the data).
#[cfg(unix)]
fn externals(nm: &OsStr, file: &Path) -> BTreeSet<String> {
    symbols(nm, file)
        .into_iter()
        .filter(|(kind, _)| kind.is_ascii_uppercase() && *kind != 'U')
        .map(|(_, name)| name)
        .collect()
}

#[test]
#[cfg(unix)]
fn a_c_host_inlines_the_bitcode_but_not_an_object() {
    let (Some(objdump), Some(nm)) = (llvm_tool("llvm-objdump"), llvm_tool("llvm-nm")) else {
        return;
    };
    if !thinlto_link_works() {
        return;
    }
    let directory = scratch("inline");
    let source = write(&directory, "Main.tz", ADD);
    let (bitcode, object) = (directory.join("add.bc"), directory.join("add.o"));
    build(&source, &bitcode, bitcode_options()).unwrap();
    build(
        &source,
        &object,
        BuildOptions {
            emit: Emit::Object,
            ..bitcode_options()
        },
    )
    .unwrap();
    assert!(is_bitcode(&fs::read(&bitcode).unwrap()));
    assert!(!is_bitcode(&fs::read(&object).unwrap()));
    let host = write(&directory, "host.c", ADD_HOST);
    let called = link(
        &clang(),
        &directory,
        "called",
        &[&host, &object],
        false,
        &[],
    );
    let inlined = link(
        &clang(),
        &directory,
        "inlined",
        &[&host, &bitcode],
        true,
        &[],
    );
    assert_eq!(run(&called), ADD_TOTAL);
    assert_eq!(run(&inlined), ADD_TOTAL);
    // The host's loop calls `tz_add` through the object, and has no call left after ThinLTO imported it. The symbol
    // table is no evidence either way: the linker of macOS drops the definition that nothing calls, and lld keeps it
    // in an ELF executable.
    assert!(!instructions_naming(&objdump, &called, "tz_add").is_empty());
    let calls = instructions_naming(&objdump, &inlined, "tz_add");
    assert!(calls.is_empty(), "the host still names tz_add: {calls:?}");
    // The definition that is left is what the linker's own option for unused code removes.
    let collect = if cfg!(target_vendor = "apple") {
        "-Wl,-dead_strip"
    } else {
        "-Wl,--gc-sections"
    };
    let collected = link(
        &clang(),
        &directory,
        "collected",
        &[&host, &bitcode],
        true,
        &[collect],
    );
    assert_eq!(run(&collected), ADD_TOTAL);
    assert!(
        !symbols(&nm, &collected)
            .iter()
            .any(|(_, name)| name == "tz_add"),
        "{:?}",
        symbols(&nm, &collected)
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn a_cpp_host_inlines_the_bitcode_too() {
    let Some(objdump) = llvm_tool("llvm-objdump") else {
        return;
    };
    if !thinlto_link_works() {
        return;
    }
    let clang = clang();
    let compiler = Path::new(&clang).with_file_name("clang++").into_os_string();
    if !runs(&compiler) {
        unavailable(&format!("{} is not installed", compiler.to_string_lossy()));
        return;
    }
    let directory = scratch("cpp");
    let source = write(&directory, "Main.tz", ADD);
    let bitcode = directory.join("add.bc");
    build(&source, &bitcode, bitcode_options()).unwrap();
    let host = write(&directory, "host.cpp", ADD_HOST_CPP);
    let inlined = link(
        &compiler,
        &directory,
        "inlined",
        &[&host, &bitcode],
        true,
        &[],
    );
    assert_eq!(run(&inlined), ADD_TOTAL);
    let calls = instructions_naming(&objdump, &inlined, "tz_add");
    assert!(calls.is_empty(), "the host still names tz_add: {calls:?}");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn the_c_runtime_is_merged_into_the_bitcode_and_hidden() {
    let (Some(nm), Some(_)) = (llvm_tool("llvm-nm"), llvm_tool("llvm-link")) else {
        return;
    };
    if !thinlto_link_works() {
        return;
    }
    let directory = scratch("runtime");
    let source = root().join("tests/fixtures/tzroutine/Main.tz");
    let (bitcode, object) = (
        directory.join("tzroutine.bc"),
        directory.join("tzroutine.o"),
    );
    build(&source, &bitcode, bitcode_options()).unwrap();
    build(
        &source,
        &object,
        BuildOptions {
            emit: Emit::Object,
            ..bitcode_options()
        },
    )
    .unwrap();
    // The program's exports are the only strong symbols: the tzroutine scheduler, the CPU detection, and the rest
    // of the C runtime are inside, and a second library built the same way would not collide with them.
    let module = Project::load(&source).unwrap().analyze().unwrap();
    let exports: BTreeSet<String> = module
        .functions
        .iter()
        .filter(|function| function.exported)
        .map(|function| format!("tz_{}", function.name))
        .collect();
    assert!(exports.len() >= 7, "{exports:?}");
    assert_eq!(defined(&nm, &bitcode, "TDBR"), exports);
    let weak = defined(&nm, &bitcode, "WV");
    assert!(
        weak.iter().all(|name| {
            name.starts_with("tz_soft_")
                || name.starts_with("tz_bid")
                || name.starts_with("tz_fix")
                || name.starts_with("tz_rat")
                || name.starts_with("tsuzuri_")
        }),
        "{weak:?}"
    );
    let host = write(&directory, "host.c", TZROUTINE_HOST);
    let linked = link(
        &clang(),
        &directory,
        "from-object",
        &[&host, &object],
        false,
        &["-pthread"],
    );
    let inlined = link(
        &clang(),
        &directory,
        "from-bitcode",
        &[&host, &bitcode],
        true,
        &["-pthread"],
    );
    // 0 + 1 + ... + 9, the 2^4 - 1 nodes of a tree of depth 3, and one call and one drop of Routine.go.
    assert_eq!(run(&linked), "45 15 11\n");
    assert_eq!(run(&inlined), "45 15 11\n");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn cpu_kernels_agree_through_bitcode_and_an_object() {
    if llvm_tool("llvm-link").is_none() || !thinlto_link_works() {
        return;
    }
    let directory = scratch("kernels");
    let source = root().join("tests/fixtures/cpu_kernels/Main.tz");
    let exports: Vec<String> = fs::read_to_string(&source)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("export def ")?.split_whitespace().next())
        .map(str::to_owned)
        .collect();
    assert!(exports.len() >= 24, "{exports:?}");
    let mut text = String::from("#include <stdint.h>\n#include <stdio.h>\n");
    for name in &exports {
        text.push_str(&format!("int64_t tz_{name}(int64_t pattern);\n"));
    }
    text.push_str("int main(void) {\n    for (int64_t pattern = 0; pattern < 5; pattern++) {\n");
    for name in &exports {
        text.push_str(&format!(
            "        printf(\"{name} %lld %lld\\n\", (long long)pattern, (long long)tz_{name}(pattern));\n"
        ));
    }
    text.push_str("    }\n    return 0;\n}\n");
    let host = write(&directory, "host.c", &text);
    // The `@cpu` versions of F08 name their own target features: a link that merged the attributes of the
    // functions would run an instruction that this machine lacks, or give other results.
    let (bitcode, object) = (directory.join("kernels.bc"), directory.join("kernels.o"));
    build(&source, &bitcode, bitcode_options()).unwrap();
    build(
        &source,
        &object,
        BuildOptions {
            emit: Emit::Object,
            ..bitcode_options()
        },
    )
    .unwrap();
    let linked = link(
        &clang(),
        &directory,
        "from-object",
        &[&host, &object],
        false,
        &["-pthread"],
    );
    let inlined = link(
        &clang(),
        &directory,
        "from-bitcode",
        &[&host, &bitcode],
        true,
        &["-pthread"],
    );
    let expected = run(&linked);
    assert_eq!(expected.lines().count(), exports.len() * 5);
    assert_eq!(run(&inlined), expected);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn every_allocator_works_through_bitcode() {
    if llvm_tool("llvm-link").is_none() || !thinlto_link_works() {
        return;
    }
    let directory = scratch("allocators");
    let source = write(&directory, "Main.tz", BUFFERS);
    let host = write(&directory, "host.c", BUFFERS_HOST);
    let host_allocator = write(&directory, "allocator.c", HOST_ALLOCATOR_HOST);
    // The counting allocator's statistics and the host's own allocator both see every block freed.
    let cases: [(&str, Allocator, &Path, &[&str], &str); 4] = [
        ("system", Allocator::System, &host, &[], "100 42 6\n"),
        ("small", Allocator::Small, &host, &[], "100 42 6\n"),
        (
            "counting",
            Allocator::Counting,
            &host,
            &["-DCOUNTING"],
            "100 42 6\n1 0\n",
        ),
        ("host", Allocator::Host, &host_allocator, &[], "100 1 0\n"),
    ];
    for (name, allocator, main, extra, expected) in cases {
        let bitcode = directory.join(format!("{name}.bc"));
        let options = BuildOptions {
            allocator,
            ..bitcode_options()
        };
        build(&source, &bitcode, options)
            .unwrap_or_else(|error| panic!("{name}: {}", error.message));
        let program = link(&clang(), &directory, name, &[main, &bitcode], true, extra);
        assert_eq!(run(&program), expected, "{name}");
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn a_trap_returns_to_a_host_that_links_the_bitcode() {
    let Some(nm) = llvm_tool("llvm-nm") else {
        return;
    };
    if llvm_tool("llvm-link").is_none() || !thinlto_link_works() {
        return;
    }
    let directory = scratch("traps");
    let source = write(&directory, "Main.tz", TRAPS);
    let bitcode = directory.join("traps.bc");
    build(
        &source,
        &bitcode,
        BuildOptions {
            trap_return: true,
            ..bitcode_options()
        },
    )
    .unwrap();
    let strong = defined(&nm, &bitcode, "TDBR");
    for name in [
        "tz_div",
        "tz_sum_to",
        "tsuzuri_try_div",
        "tsuzuri_try_sum_to",
    ] {
        assert!(strong.contains(name), "{name} is missing: {strong:?}");
    }
    let host = write(&directory, "host.c", TRAPS_HOST);
    let program = link(
        &clang(),
        &directory,
        "traps",
        &[&host, &bitcode],
        true,
        &["-pthread"],
    );
    assert_eq!(run(&program), "0 42 1 3 4950\n");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn bitcode_is_the_same_bytes_every_time() {
    if llvm_tool("llvm-link").is_none() {
        return;
    }
    let directory = scratch("determinism");
    for source in [
        write(&directory, "Main.tz", BUFFERS),
        root().join("tests/fixtures/tzroutine/Main.tz"),
    ] {
        let name = source.parent().unwrap().file_name().unwrap().to_owned();
        let first = directory.join(format!("{}-1.bc", name.to_string_lossy()));
        let second = directory.join(format!("{}-2.bc", name.to_string_lossy()));
        build(&source, &first, bitcode_options()).unwrap();
        build(&source, &second, bitcode_options()).unwrap();
        assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
    }
    fs::remove_dir_all(directory).unwrap();
}

/// Runs `tsuzuri build --emit bitcode` on `source` with `arguments` and `environment`, which must fail, and returns its
/// stderr. The failed build leaves no output behind.
#[cfg(unix)]
fn build_failure(
    source: &Path,
    output: &Path,
    arguments: &[&str],
    environment: &[(&str, &OsStr)],
) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
    command
        .arg("build")
        .arg(source)
        .args(["--emit", "bitcode", "--no-cache", "-o"])
        .arg(output)
        .args(arguments);
    for (name, value) in environment {
        command.env(name, value);
    }
    let result = command.output().unwrap();
    assert!(!result.status.success());
    assert!(!output.exists());
    String::from_utf8_lossy(&result.stderr).into_owned()
}

#[test]
#[cfg(unix)]
fn a_clang_that_drops_lto_is_an_error() {
    let directory = scratch("without-lto");
    // The bundled launcher compiled IR without `-flto=thin` for a while: it wrote a native object instead.
    let wrapper = script(
        &directory,
        "clang-without-lto",
        "n=$#\nwhile [ $n -gt 0 ]; do a=$1; shift; n=$((n - 1)); [ \"$a\" = -flto=thin ] || set -- \"$@\" \"$a\"; done\nexec \"$REAL_CLANG\" \"$@\"",
    );
    let source = write(&directory, "Main.tz", ADD);
    let real = clang();
    let message = build_failure(
        &source,
        &directory.join("add.bc"),
        &[],
        &[
            ("TSUZURI_CLANG", wrapper.as_os_str()),
            ("REAL_CLANG", real.as_os_str()),
        ],
    );
    assert!(message.contains("error[E2002]"), "{message}");
    assert!(
        message.contains("did not write LLVM bitcode for --emit bitcode"),
        "{message}"
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn a_missing_llvm_link_names_the_variable() {
    let directory = scratch("no-llvm-link");
    let missing = directory.join("no-such-llvm-link");
    let message = build_failure(
        &root().join("tests/fixtures/tzroutine/Main.tz"),
        &directory.join("tzroutine.bc"),
        &[],
        &[("TSUZURI_LLVM_LINK", missing.as_os_str())],
    );
    assert!(
        message.contains("error[E2002]: cannot execute"),
        "{message}"
    );
    assert!(
        message.contains("bitcode with the C runtime requires llvm-link matching Clang; set TSUZURI_LLVM_LINK, or put llvm-link next to Clang"),
        "{message}"
    );
    fs::remove_dir_all(directory).unwrap();
}

/// The host of the WebAssembly tests: `run` calls the exported function in a loop.
#[cfg(unix)]
const WASM_ADD_HOST: &str = r#"#include <stdint.h>

int64_t tz_add(int64_t x, int64_t y);

int64_t run(int64_t n) {
    int64_t total = 0;
    for (int64_t i = 0; i < n; i++) total = tz_add(total, i);
    return total;
}
"#;

/// `run` of the SIMD fixture calls its `transform` once.
#[cfg(unix)]
const WASM_SIMD_HOST: &str = r#"#include <stdint.h>

int64_t tz_transform(int64_t count, int32_t seed);

int64_t run(int64_t n) { return tz_transform(n, 5); }
"#;

/// Instantiates the module without imports, and prints its imports and `run(n)`.
#[cfg(unix)]
const NODE_RUN: &str = "const m = new WebAssembly.Module(require('fs').readFileSync(process.argv[1])); const i = new WebAssembly.Instance(m, {}); console.log(JSON.stringify({imports: WebAssembly.Module.imports(m), result: String(i.exports.run(BigInt(process.argv[2])))}));";

/// What the WebAssembly tests need besides Clang: a Clang with the WebAssembly backend, `wasm-ld`, and Node.
#[cfg(unix)]
struct WasmTools {
    wasm_ld: OsString,
}

#[cfg(unix)]
fn wasm_tools() -> Option<WasmTools> {
    let clang = clang();
    let beside = Path::new(&clang).with_file_name("wasm-ld").into_os_string();
    let wasm_ld = std::env::var_os("TSUZURI_WASM_LD")
        .into_iter()
        .chain([beside, OsString::from("wasm-ld")])
        .find(|tool| runs(tool));
    let Some(wasm_ld) = wasm_ld else {
        unavailable(
            "wasm-ld was not found: set TSUZURI_WASM_LD or put it next to Clang or on PATH",
        );
        return None;
    };
    if !runs(OsStr::new("node")) {
        unavailable("node is not installed");
        return None;
    }
    let directory = scratch("wasm-probe");
    let source = write(
        &directory,
        "probe.c",
        "int tsuzuri_probe(void) { return 0; }\n",
    );
    let compiled = Command::new(&clang)
        .args(["--target=wasm32-unknown-unknown", "-c"])
        .arg(&source)
        .arg("-o")
        .arg(directory.join("probe.o"))
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(directory);
    if !compiled.status.success() {
        unavailable(&format!(
            "this Clang has no WebAssembly backend: {}",
            String::from_utf8_lossy(&compiled.stderr)
        ));
        return None;
    }
    Some(WasmTools { wasm_ld })
}

/// Links `inputs` with `host` into `directory/name.wasm`, which exports only `run`, with `wasm-ld`'s LTO or not.
#[cfg(unix)]
fn link_wasm(
    tools: &WasmTools,
    directory: &Path,
    name: &str,
    inputs: &[&Path],
    lto: bool,
) -> PathBuf {
    let module = directory.join(format!("{name}.wasm"));
    let mut linker = OsString::from("--ld-path=");
    linker.push(&tools.wasm_ld);
    let mut command = Command::new(clang());
    command
        .args(["--target=wasm32-unknown-unknown", "-O3", "-nostdlib"])
        .arg(&linker)
        .args(["-Wl,--no-entry", "-Wl,--export=run"]);
    if lto {
        command.arg("-flto=thin");
    }
    let result = command
        .args(inputs)
        .arg("-o")
        .arg(&module)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    module
}

/// The output of Node for `run(n)`: `{"imports":[],"result":"..."}`.
#[cfg(unix)]
fn run_wasm(module: &Path, n: u64) -> String {
    let output = Command::new("node")
        .args(["-e", NODE_RUN])
        .arg(module)
        .arg(n.to_string())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}: {}",
        module.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// The disassembly of `file` (`llvm-objdump -d`).
#[cfg(unix)]
fn disassembly(objdump: &OsStr, file: &Path) -> String {
    let output = Command::new(objdump)
        .args(["-d", "--no-show-raw-insn"])
        .arg(file)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The lines of the disassembly of `module` that contain one of `needles`.
#[cfg(unix)]
fn disassembly_matches(objdump: &OsStr, module: &Path, needles: &[&str]) -> usize {
    disassembly(objdump, module)
        .lines()
        .filter(|line| needles.iter().any(|needle| line.contains(needle)))
        .count()
}

/// The instructions of the native `executable` that name `symbol`: a call, a branch, or a jump to it. The line that
/// starts its own definition (`<symbol>:`) is not one: what a link leaves in the symbol table says nothing about
/// calls, because lld keeps the definition that nothing calls any more in an ELF executable.
#[cfg(unix)]
fn instructions_naming(objdump: &OsStr, executable: &Path, symbol: &str) -> Vec<String> {
    disassembly(objdump, executable)
        .lines()
        .filter(|line| line.contains(symbol) && !line.trim_end().ends_with(">:"))
        .map(str::to_owned)
        .collect()
}

#[test]
#[cfg(unix)]
fn wasm_ld_inlines_wasm32_bitcode_and_the_module_has_no_import() {
    let Some(objdump) = llvm_tool("llvm-objdump") else {
        return;
    };
    let Some(tools) = wasm_tools() else {
        return;
    };
    let directory = scratch("wasm");
    let source = write(&directory, "Main.tz", ADD);
    let (bitcode, object) = (directory.join("add.bc"), directory.join("add.o"));
    let wasm = BuildOptions {
        target: driver::Target::Wasm32,
        ..bitcode_options()
    };
    build(&source, &bitcode, wasm).unwrap();
    build(
        &source,
        &object,
        BuildOptions {
            emit: Emit::Object,
            ..wasm
        },
    )
    .unwrap();
    assert!(is_bitcode(&fs::read(&bitcode).unwrap()));
    // The bitcode of a program is the same bytes every time, as for a native target.
    let again = directory.join("again.bc");
    build(&source, &again, wasm).unwrap();
    assert_eq!(fs::read(&bitcode).unwrap(), fs::read(&again).unwrap());
    let host = write(&directory, "host.c", WASM_ADD_HOST);
    let called = link_wasm(&tools, &directory, "called", &[&host, &object], false);
    let inlined = link_wasm(&tools, &directory, "inlined", &[&host, &bitcode], true);
    let expected = r#"{"imports":[],"result":"4999950000"}"#;
    assert_eq!(run_wasm(&called, 100_000), expected);
    assert_eq!(run_wasm(&inlined, 100_000), expected);
    // The module of the object has `tz_add` and calls it; the LTO link inlined it and dropped it.
    assert!(disassembly_matches(&objdump, &called, &["tz_add"]) > 0);
    assert_eq!(disassembly_matches(&objdump, &inlined, &["tz_add"]), 0);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn wasm32_bitcode_keeps_its_simd_through_the_link() {
    let Some(objdump) = llvm_tool("llvm-objdump") else {
        return;
    };
    let Some(tools) = wasm_tools() else {
        return;
    };
    let directory = scratch("wasm-simd");
    let source = root().join("tests/fixtures/wasm_simd/Main.tz");
    let host = write(&directory, "host.c", WASM_SIMD_HOST);
    let simd_instructions = ["v128.", "i32x4.", "i64x2.", "i8x16.", "i16x8."];
    let mut counts = Vec::new();
    // The host is built without -msimd128 either way: the functions of the bitcode carry the feature themselves.
    for simd in [false, true] {
        let bitcode = directory.join(format!("simd-{simd}.bc"));
        let options = BuildOptions {
            target: driver::Target::Wasm32,
            wasm_simd: simd,
            ..bitcode_options()
        };
        build(&source, &bitcode, options).unwrap();
        let module = link_wasm(
            &tools,
            &directory,
            &format!("simd-{simd}"),
            &[&host, &bitcode],
            true,
        );
        // sum of ((i + 5) * 3 + 7) for i < 100000
        assert_eq!(
            run_wasm(&module, 100_000),
            r#"{"imports":[],"result":"15002050000"}"#,
            "simd {simd}"
        );
        counts.push(disassembly_matches(&objdump, &module, &simd_instructions));
    }
    assert_eq!(counts[0], 0, "no SIMD without --wasm-feature simd128");
    assert!(counts[1] > 0, "the link dropped the SIMD of the bitcode");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn the_bitcode_defines_every_symbol_that_a_shared_library_exports() {
    let Some(nm) = llvm_tool("llvm-nm") else {
        return;
    };
    if llvm_tool("llvm-link").is_none() {
        return;
    }
    let directory = scratch("exports");
    // A project of its own for each source, so that a module is not named like one of the standard library.
    let project = |name: &str, text: &str| {
        let folder = directory.join(name);
        fs::create_dir(&folder).unwrap();
        write(&folder, "Main.tz", text)
    };
    let cases = [
        // The C runtime of the tzroutines is merged into the bitcode, and its exports stay.
        (
            "tzroutine",
            root().join("tests/fixtures/tzroutine/Main.tz"),
            bitcode_options(),
            vec!["tz_sum_atomic", "tz_go_owned"],
        ),
        (
            "hello",
            root().join("examples/hello/Main.tz"),
            bitcode_options(),
            vec!["tsuzuri_main", "tz_answer"],
        ),
        (
            "counting",
            project("counting", BUFFERS),
            BuildOptions {
                allocator: Allocator::Counting,
                ..bitcode_options()
            },
            vec!["tsuzuri_alloc_stats", "tsuzuri_alloc", "tz_bytes"],
        ),
        (
            "trap-return",
            project("trap-return", TRAPS),
            BuildOptions {
                trap_return: true,
                ..bitcode_options()
            },
            vec!["tsuzuri_try_div", "tz_div"],
        ),
    ];
    for (name, source, options, expected) in cases {
        let bitcode = directory.join(format!("{name}.bc"));
        let shared = directory.join(format!("{name}.shared"));
        build(&source, &bitcode, options)
            .unwrap_or_else(|error| panic!("{name}: {}", error.message));
        build(
            &source,
            &shared,
            BuildOptions {
                emit: Emit::Shared,
                ..options
            },
        )
        .unwrap_or_else(|error| panic!("{name}: {}", error.message));
        // The public C ABI of the shared library, which `shared_exports` lists, is what the bitcode must define too.
        let exported: BTreeSet<String> = externals(&nm, &shared)
            .into_iter()
            .filter(|symbol| symbol.starts_with("tz_") || symbol.starts_with("tsuzuri_"))
            .collect();
        let kept = externals(&nm, &bitcode);
        for symbol in expected {
            assert!(
                exported.contains(symbol),
                "{name}: {symbol} in {exported:?}"
            );
        }
        let lost: Vec<_> = exported.difference(&kept).collect();
        assert!(lost.is_empty(), "{name}: the bitcode lost {lost:?}");
    }
    fs::remove_dir_all(directory).unwrap();
}

/// A script that `tsuzuri` runs as Clang: `text` is the body of a `sh` script.
#[cfg(unix)]
fn script(directory: &Path, name: &str, text: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = write(directory, name, &format!("#!/bin/sh\n{text}\n"));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
#[cfg(unix)]
fn a_failed_final_compile_names_llvm_link_only_when_it_ran() {
    let directory = scratch("final-compile");
    // Every run of Clang goes to the real one, except the compile that writes the bitcode (the one with -flto=thin).
    let wrapper = script(
        &directory,
        "clang-fails-final",
        "for a in \"$@\"; do\n  if [ \"$a\" = -flto=thin ]; then echo 'fake clang: the final compile fails' >&2; exit 1; fi\ndone\nexec \"$REAL_CLANG\" \"$@\"",
    );
    let real = clang();
    let mut environment = vec![
        ("TSUZURI_CLANG", wrapper.as_os_str()),
        ("REAL_CLANG", real.as_os_str()),
    ];
    let hint = "the IR was merged by llvm-link, which must come from the same LLVM as Clang: set TSUZURI_LLVM_LINK";
    // llvm-link merges the C runtime of a native program only: a program without one and WebAssembly never run it.
    let source = write(&directory, "Main.tz", ADD);
    for (name, arguments) in [("native", &[][..]), ("wasm32", &["--target", "wasm32"][..])] {
        let message = build_failure(
            &source,
            &directory.join(format!("{name}.bc")),
            arguments,
            &environment,
        );
        assert!(message.contains("error[E2002]"), "{name}: {message}");
        assert!(
            message.contains("fake clang: the final compile fails"),
            "{name}: {message}"
        );
        assert!(!message.contains("llvm-link"), "{name}: {message}");
    }
    let Some(link) = llvm_tool("llvm-link") else {
        return;
    };
    environment.push(("TSUZURI_LLVM_LINK", link.as_os_str()));
    let message = build_failure(
        &root().join("tests/fixtures/tzroutine/Main.tz"),
        &directory.join("tzroutine.bc"),
        &[],
        &environment,
    );
    assert!(
        message.contains("fake clang: the final compile fails"),
        "{message}"
    );
    assert!(message.contains(hint), "{message}");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn bitcode_takes_the_options_of_an_object() {
    if llvm_tool("llvm-link").is_none() || !thinlto_link_works() {
        return;
    }
    let directory = scratch("options");
    let source = write(&directory, "Main.tz", BUFFERS);
    let host = write(&directory, "host.c", BUFFERS_HOST);
    // `-g` is linked with the host's default DWARF 5, which only warns (see native-interop.md).
    let cases = [
        (
            "debug",
            BuildOptions {
                debug_info: true,
                ..bitcode_options()
            },
        ),
        (
            "native",
            BuildOptions {
                cpu: Cpu::Native,
                ..bitcode_options()
            },
        ),
        (
            "O0",
            BuildOptions {
                optimization: OptLevel::O0,
                ..bitcode_options()
            },
        ),
        (
            "Oz",
            BuildOptions {
                optimization: OptLevel::Oz,
                ..bitcode_options()
            },
        ),
        (
            "trap-info",
            BuildOptions {
                trap_info: true,
                ..bitcode_options()
            },
        ),
    ];
    for (name, options) in cases {
        let bitcode = directory.join(format!("{name}.bc"));
        build(&source, &bitcode, options)
            .unwrap_or_else(|error| panic!("{name}: {}", error.message));
        assert!(is_bitcode(&fs::read(&bitcode).unwrap()), "{name}");
        let program = link(
            &clang(),
            &directory,
            name,
            &[&host, &bitcode],
            true,
            &["-pthread"],
        );
        assert_eq!(run(&program), "100 42 6\n", "{name}");
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn thin_lto_builds_match_full_across_levels_and_wasm() {
    use tsuzuri::driver::{LtoMode, OptLevel, Target};
    if Command::new(clang()).arg("--version").output().is_err() {
        return;
    }
    let directory = scratch("thin-lto-e2e");
    fs::write(
        directory.join("Helper.tz"),
        "def transform :: i64 -> i64\nfn transform x = x * 7 + 13\n",
    )
    .unwrap();
    fs::write(
        directory.join("Main.tz"),
        "def rec sum_up :: i64 -> i64 -> i64\nfn rec sum_up n acc = if n <= 0 then acc else sum_up (n - 1) (acc + Helper.transform n)\ndef main :: unit -> i32 = \\() ->\n    do! IO.puts (sum_up 250 0)\n    0\n",
    )
    .unwrap();
    let project = Project::load(&directory).unwrap();
    let module = project.analyze().unwrap();
    let ext = if cfg!(windows) { ".exe" } else { "" };
    let full_out = directory.join(format!("full{ext}"));
    driver::build(
        &module,
        &project,
        &full_out,
        BuildOptions {
            optimization: OptLevel::O3,
            lto: LtoMode::Full,
            cache: false,
            ..BuildOptions::default()
        },
    )
    .unwrap();
    let expected = Command::new(&full_out).output().unwrap();
    assert!(expected.status.success());

    for (label, opt, debug_info, trap_info) in [
        ("O1", OptLevel::O1, false, false),
        ("O2", OptLevel::O2, false, false),
        ("O3", OptLevel::O3, false, false),
        ("Oz", OptLevel::Oz, false, false),
        ("trap", OptLevel::O3, false, true),
        ("debug", OptLevel::O3, true, false),
    ] {
        let thin_out = directory.join(format!("thin-{label}{ext}"));
        driver::build(
            &module,
            &project,
            &thin_out,
            BuildOptions {
                optimization: opt,
                lto: LtoMode::Thin,
                debug_info,
                trap_info,
                cache: false,
                ..BuildOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("{label}: {}", e.message));
        let got = Command::new(&thin_out).output().unwrap();
        assert_eq!(got.status.code(), expected.status.code(), "{label}");
        assert_eq!(got.stdout, expected.stdout, "{label}");
        if label == "O3"
            && let Ok(dis) = Command::new("llvm-objdump")
                .args(["-d", "--no-show-raw-insn"])
                .arg(&thin_out)
                .output()
            && dis.status.success()
        {
            let text = String::from_utf8_lossy(&dis.stdout);
            let uninlined: Vec<&str> = text
                .lines()
                .filter(|line| {
                    line.contains("Helper")
                        && !line.trim_end().ends_with(">:")
                        && !line.contains("file format")
                })
                .collect();
            assert!(
                uninlined.is_empty(),
                "cross-unit call to Helper.transform was not inlined under -O3 --lto thin: {uninlined:?}"
            );
        }
    }

    // Verify incremental `<cache>/thinlto/` stability across distinct staging directories:
    // editing one module of a multi-module project must recompile only the edited module's unit.
    {
        let inc_dir = directory.join("incremental");
        let cache_dir = directory.join("cache");
        fs::create_dir_all(&inc_dir).unwrap();
        for idx in 0..4 {
            fs::write(
                inc_dir.join(format!("M{idx}.tz")),
                format!(
                    "def f :: i64 -> i64\nfn f x = x * {} + {}\n",
                    idx + 3,
                    idx + 1
                ),
            )
            .unwrap();
        }
        fs::write(
            inc_dir.join("Main.tz"),
            "def main :: unit -> i32 = \\() ->\n    let v = M0.f 10 + M1.f 10 + M2.f 10 + M3.f 10\n    do! IO.puts v\n    0\n",
        )
        .unwrap();
        let inc_out = directory.join(format!("inc{ext}"));
        let status = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "-O3", "--lto", "thin", "--no-kg", "-o"])
            .arg(&inc_out)
            .arg(&inc_dir)
            .env("TSUZURI_CACHE_DIR", &cache_dir)
            .status()
            .unwrap();
        assert!(status.success());
        let first_run = Command::new(&inc_out).output().unwrap();
        assert!(first_run.status.success());
        assert_eq!(String::from_utf8_lossy(&first_run.stdout).trim(), "190");
        let thin_cache = cache_dir.join("thinlto");
        let count_entries = |dir: &Path| -> usize {
            fs::read_dir(dir)
                .map(|rd| {
                    rd.filter_map(Result::ok)
                        .filter(|e| {
                            let name = e.file_name();
                            let s = name.to_string_lossy();
                            !s.contains("timestamp") && !s.ends_with(".tmp")
                        })
                        .count()
                })
                .unwrap_or(0)
        };
        let before_count = count_entries(&thin_cache);
        if before_count >= 8 {
            fs::write(
                inc_dir.join("M2.tz"),
                "def f :: i64 -> i64\nfn f x = x * 19 + 77\n",
            )
            .unwrap();
            let status2 = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(["build", "-O3", "--lto", "thin", "--no-kg", "-o"])
                .arg(&inc_out)
                .arg(&inc_dir)
                .env("TSUZURI_CACHE_DIR", &cache_dir)
                .status()
                .unwrap();
            assert!(status2.success());
            let second_run = Command::new(&inc_out).output().unwrap();
            assert!(second_run.status.success());
            assert_eq!(String::from_utf8_lossy(&second_run.stdout).trim(), "404");
            let after_count = count_entries(&thin_cache);
            let added = after_count.saturating_sub(before_count);
            assert!(
                (1..=4).contains(&added) && added * 2 < before_count,
                "expected edited ThinLTO unit to recompile while untouched units hit cache, got {added} new entries ({before_count} -> {after_count})"
            );
        }
    }

    let wasm_ld = std::env::var_os("TSUZURI_WASM_LD").unwrap_or_else(|| "wasm-ld".into());
    let probe_c = directory.join("wasm_probe.c");
    let probe_o = directory.join("wasm_probe.o");
    fs::write(&probe_c, "int tz_wasm_probe(void) { return 0; }\n").unwrap();
    let clang_supports_wasm32 = Command::new(clang())
        .args(["--target=wasm32-unknown-unknown", "-c"])
        .arg(&probe_c)
        .arg("-o")
        .arg(&probe_o)
        .output()
        .is_ok_and(|out| out.status.success());
    if clang_supports_wasm32
        && Command::new(&wasm_ld)
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success())
    {
        let wdir = directory.join("wasm");
        fs::create_dir_all(&wdir).unwrap();
        fs::write(
            wdir.join("A.tz"),
            "def scale :: i64 -> i64\nfn scale x = x * 11 + 3\n",
        )
        .unwrap();
        fs::write(
            wdir.join("Main.tz"),
            "export def total :: i64 -> i64\nfn total x = A.scale x + A.scale (x + 2)\n",
        )
        .unwrap();
        let wproj = Project::load(&wdir).unwrap();
        let wmod = wproj.analyze().unwrap();
        let wout = wdir.join("thin.wasm");
        driver::build(
            &wmod,
            &wproj,
            &wout,
            BuildOptions {
                target: Target::Wasm32,
                emit: Emit::Wasm,
                optimization: OptLevel::O3,
                lto: LtoMode::Thin,
                cache: false,
                ..BuildOptions::default()
            },
        )
        .unwrap();
        let wasm_bytes = fs::read(&wout).unwrap();
        assert_eq!(&wasm_bytes[..4], b"\0asm");
    }
    fs::remove_dir_all(directory).unwrap();
}

/// PB37 S2: ThinLTO adaptive bucket partitioning depends strictly on IR byte size, never host CPU
/// count or thread settings, so `TSUZURI_JOBS=1`/`TSUZURI_THREADS=1` and `8` produce identical
/// `<cache>/units/` keys, bitcode SHA-256 digests, and program outputs.
#[test]
fn thinlto_adaptive_buckets_are_deterministic_across_thread_counts() {
    use std::collections::BTreeMap;

    let directory = scratch("thinlto-determinism");
    let proj = directory.join("proj");
    fs::create_dir_all(&proj).unwrap();
    for idx in 0..10 {
        fs::write(
            proj.join(format!("Mod{idx}.tz")),
            format!(
                "def compute :: i64 -> i64\nfn compute x = x * {} + {}\n",
                idx + 5,
                idx * 3 + 1
            ),
        )
        .unwrap();
    }
    let calls: String = (0..10)
        .map(|idx| format!("Mod{idx}.compute 7"))
        .collect::<Vec<_>>()
        .join(" + ");
    fs::write(
        proj.join("Main.tz"),
        format!("def main :: unit -> i32 = \\() ->\n    do! IO.puts ({calls})\n    0\n"),
    )
    .unwrap();

    let ext = if cfg!(windows) { ".exe" } else { "" };
    let build_with = |label: &str, jobs: &str| -> (BTreeMap<String, String>, String) {
        let cache_dir = directory.join(format!("cache-{label}"));
        let out = directory.join(format!("app-{label}{ext}"));
        let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "-O3", "--lto", "thin", "--no-kg", "-o"])
            .arg(&out)
            .arg(&proj)
            .env("TSUZURI_CACHE_DIR", &cache_dir)
            .env("TSUZURI_JOBS", jobs)
            .env("TSUZURI_THREADS", jobs)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "jobs={jobs} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let run = Command::new(&out).output().unwrap();
        assert!(run.status.success());
        let stdout = String::from_utf8_lossy(&run.stdout).trim().to_owned();
        let units_dir = cache_dir.join("units");
        let mut units = BTreeMap::new();
        for entry in fs::read_dir(&units_dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
                let meta_bytes = fs::read(entry.path().join("metadata.json")).unwrap();
                let meta: serde_json::Value = serde_json::from_slice(&meta_bytes).unwrap();
                let sha = meta["files"]["artifact"]["sha256"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                units.insert(name, sha);
            }
        }
        assert!(!units.is_empty(), "expected ThinLTO units in {units_dir:?}");
        (units, stdout)
    };

    let (units_1, out_1) = build_with("j1", "1");
    let (units_8, out_8) = build_with("j8", "8");
    assert_eq!(out_1, out_8);
    assert_eq!(
        units_1, units_8,
        "ThinLTO unit keys and bitcode digests must be identical across TSUZURI_JOBS/TSUZURI_THREADS"
    );
    fs::remove_dir_all(directory).unwrap();
}

/// PB43: default `-O3` without `--lto` keeps small programs (`examples/hello`, pruned IR < 192 KiB)
/// on single-module compilation while automatically selecting deterministic parallel ThinLTO
/// (`<cache>/units/` + `<cache>/thinlto/`) on 20-module projects (`>= 192 KiB`), and explicit
/// `--lto full` / `--lto thin` remain honored.
#[test]
fn default_o3_selects_single_module_for_hello_and_auto_thinlto_for_medium_projects() {
    use std::collections::BTreeMap;

    if Command::new(clang()).arg("--version").output().is_err() {
        return;
    }
    let directory = scratch("pb43-auto-thinlto");
    let ext = if cfg!(windows) { ".exe" } else { "" };

    // 1. Small program (`examples/hello`): pruned IR < 192 KiB -> stays single-module (no units).
    let hello_cache = directory.join("hello-cache");
    let hello_out = directory.join(format!("hello{ext}"));
    let hello_build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["build", "-O3", "-o"])
        .arg(&hello_out)
        .arg(root().join("examples/hello"))
        .env("TSUZURI_CACHE_DIR", &hello_cache)
        .env_remove("TSUZURI_CODEGEN_UNITS")
        .output()
        .unwrap();
    assert!(
        hello_build.status.success(),
        "{}",
        String::from_utf8_lossy(&hello_build.stderr)
    );
    assert!(
        !hello_cache.join("units").exists(),
        "small hello program should stay single-module under default -O3"
    );
    let hello_run = Command::new(&hello_out).output().unwrap();
    assert!(hello_run.status.success());

    // 2. 20-module project with pruned IR >= 192 KiB: default `-O3` auto-selects ThinLTO
    // deterministically across thread counts, while explicit `--lto full` stays single-module.
    let proj = directory.join("medium");
    fs::create_dir_all(&proj).unwrap();
    for idx in 0..20 {
        let mut body = String::from("record Pair { left: i64, right: i64 }\n");
        for f in 0..16 {
            body.push_str(&format!(
                "private def f{f} :: i64 -> i64 = \\x ->\n    let p = Pair {{ left: x + {}, right: x * {} + {} }}\n    let s = \"m{idx}-{f}-\" + str (p.left + p.right)\n    p.left + (String.len s)\n",
                idx * 17 + f + 1,
                (f % 5) + 2,
                idx + 3
            ));
        }
        body.push_str("def run :: i64 -> i64 = \\seed ->\n    let mut v = seed\n");
        for f in 0..16 {
            body.push_str(&format!("    v = f{f} v\n"));
        }
        body.push_str("    v\n");
        fs::write(proj.join(format!("Mod{idx}.tz")), body).unwrap();
    }
    let mut main_src = String::from("def main :: unit -> i32 = \\() ->\n    let mut sum = 0\n");
    for idx in 0..20 {
        main_src.push_str(&format!("    sum = sum + Mod{idx}.run {idx}\n"));
    }
    main_src.push_str("    do! IO.puts sum\n    0\n");
    fs::write(proj.join("Main.tz"), main_src).unwrap();

    let full_cache = directory.join("full-cache");
    let full_out = directory.join(format!("medium-full{ext}"));
    let full_build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["build", "-O3", "--lto", "full", "-o"])
        .arg(&full_out)
        .arg(&proj)
        .env("TSUZURI_CACHE_DIR", &full_cache)
        .env_remove("TSUZURI_CODEGEN_UNITS")
        .output()
        .unwrap();
    assert!(
        full_build.status.success(),
        "{}",
        String::from_utf8_lossy(&full_build.stderr)
    );
    assert!(
        !full_cache.join("units").exists(),
        "explicit --lto full must remain single-module"
    );
    let expected_stdout =
        String::from_utf8_lossy(&Command::new(&full_out).output().unwrap().stdout)
            .trim()
            .to_owned();

    let run_auto = |label: &str, jobs: &str| -> (BTreeMap<String, String>, String) {
        let cdir = directory.join(format!("auto-{label}"));
        let out = directory.join(format!("medium-{label}{ext}"));
        let res = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "-O3", "-o"])
            .arg(&out)
            .arg(&proj)
            .env("TSUZURI_CACHE_DIR", &cdir)
            .env("TSUZURI_JOBS", jobs)
            .env("TSUZURI_THREADS", jobs)
            .env_remove("TSUZURI_CODEGEN_UNITS")
            .output()
            .unwrap();
        assert!(
            res.status.success(),
            "auto {label} failed: {}",
            String::from_utf8_lossy(&res.stderr)
        );
        let exec = Command::new(&out).output().unwrap();
        assert!(exec.status.success());
        let stdout = String::from_utf8_lossy(&exec.stdout).trim().to_owned();
        let mut units = BTreeMap::new();
        if let Ok(rd) = fs::read_dir(cdir.join("units")) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
                    let meta_bytes = fs::read(entry.path().join("metadata.json")).unwrap();
                    let meta: serde_json::Value = serde_json::from_slice(&meta_bytes).unwrap();
                    let sha = meta["files"]["artifact"]["sha256"]
                        .as_str()
                        .unwrap()
                        .to_owned();
                    units.insert(name, sha);
                }
            }
        }
        (units, stdout)
    };

    let (units_1, stdout_1) = run_auto("j1", "1");
    let (units_8, stdout_8) = run_auto("j8", "8");
    assert_eq!(stdout_1, expected_stdout);
    assert_eq!(stdout_8, expected_stdout);
    assert_eq!(
        units_1, units_8,
        "auto ThinLTO units must be deterministic across thread counts"
    );
    if cfg!(target_os = "macos") || Command::new("ld.lld").arg("--version").output().is_ok() {
        assert!(
            !units_1.is_empty(),
            "medium >=192 KiB -O3 build should auto-select ThinLTO when supported by host linker"
        );
    }

    fs::remove_dir_all(directory).unwrap();
}
