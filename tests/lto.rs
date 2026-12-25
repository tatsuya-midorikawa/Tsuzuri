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
            name.starts_with("tsuzuri_soft_")
                || name.starts_with("tsuzuri_bid")
                || name.starts_with("tsuzuri_fix")
                || name.starts_with("tsuzuri_rat")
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

/// PB49: dominant modules (>= 64 KiB module-owned IR) receive dedicated ThinLTO units without
/// colliding in hashed `b.*` buckets. Keys, bitcode digests, and outputs are identical across
/// `TSUZURI_JOBS`/`TSUZURI_THREADS` (1 vs 8) and cold vs warm caches (whole-build entry removed,
/// `units/` and `thinlto/` kept), and `--lto thin --trap-info` preserves the exact `(kind, path,
/// line, column)` site set of `--lto full --trap-info`.
#[test]
fn pb49_dominant_module_promotion_is_deterministic_and_preserves_trap_sites() {
    use std::collections::{BTreeMap, BTreeSet};

    let directory = scratch("pb49-dominant-split");
    let proj = directory.join("proj");
    fs::create_dir_all(&proj).unwrap();

    // Two large modules (>= 64 KiB emitted IR each, ~87 KiB with 64 functions) plus 8 small modules (> 8 ThinLTO buckets).
    for (big_name, salt) in [("BigA", 3i64), ("BigB", 7i64)] {
        let mut src = String::new();
        for f in 0..64 {
            src.push_str(&format!(
                "def step{f} :: i64 -> i64 = \\x ->\n\
                 \x20   let a = (x + {}) * {}\n\
                 \x20   let b = (a ^ {}) + (a / {})\n\
                 \x20   let c = (b * {}) - (x + {})\n\
                 \x20   let d = (c ^ {}) + (b / {})\n\
                 \x20   (d + c) / {}\n",
                f + salt,
                (f % 5) + 2,
                f * 13 + salt,
                (f % 7) + 2,
                (f % 3) + 3,
                f * 11,
                f * 17 + 1,
                (f % 6) + 2,
                (f % 4) + 2,
            ));
        }
        let sum_expr: String = (0..64)
            .map(|f| format!("step{f} (x + {f})"))
            .collect::<Vec<_>>()
            .join(" + ");
        src.push_str(&format!(
            "def total :: i64 -> i64 = \\x ->\n    let d = if x == 0 then 1 else x\n    ({sum_expr}) / d\n"
        ));
        fs::write(proj.join(format!("{big_name}.tz")), src).unwrap();
    }
    for idx in 0..8 {
        fs::write(
            proj.join(format!("Small{idx}.tz")),
            format!(
                "def compute :: i64 -> i64 = \\x -> (x * {} + {}) / {}\n",
                idx + 3,
                idx + 1,
                idx + 2
            ),
        )
        .unwrap();
    }
    let small_sum: String = (0..8)
        .map(|idx| format!("Small{idx}.compute 19"))
        .collect::<Vec<_>>()
        .join(" + ");
    fs::write(
        proj.join("Main.tz"),
        format!(
            "def main :: unit -> i32 = \\() ->\n\
             \x20   do! IO.puts (BigA.total 5 + BigB.total 7 + {small_sum})\n\
             \x20   0\n"
        ),
    )
    .unwrap();

    let ext = if cfg!(windows) { ".exe" } else { "" };
    let read_units = |cache_dir: &Path| -> BTreeMap<String, String> {
        let mut units = BTreeMap::new();
        for entry in fs::read_dir(cache_dir.join("units")).unwrap().flatten() {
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
        units
    };
    let build_thin = |cache_dir: &Path, out: &Path, jobs: &str, trap_info: bool| -> String {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        cmd.args(["build", "-O3", "--lto", "thin", "--no-kg"]);
        if trap_info {
            cmd.arg("--trap-info");
        }
        let output = cmd
            .arg("-o")
            .arg(out)
            .arg(&proj)
            .env("TSUZURI_CACHE_DIR", cache_dir)
            .env("TSUZURI_JOBS", jobs)
            .env("TSUZURI_THREADS", jobs)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "jobs={jobs} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let run = Command::new(out).output().unwrap();
        assert!(run.status.success());
        String::from_utf8_lossy(&run.stdout).trim().to_owned()
    };

    // Cold j=1 vs cold j=8.
    let cache_j1 = directory.join("cache-j1");
    let out_j1 = directory.join(format!("app-j1{ext}"));
    let stdout_j1 = build_thin(&cache_j1, &out_j1, "1", false);
    let units_j1 = read_units(&cache_j1);
    // Small0..Small7 + Main populate all 8 hashed buckets plus >=1 global bucket; promoting both
    // BigA and BigB out of hashed buckets yields at least 11 units total.
    assert!(
        units_j1.len() >= 11,
        "expected promoted dominant ThinLTO units (>= 11): {}",
        units_j1.len()
    );

    let cache_j8 = directory.join("cache-j8");
    let out_j8 = directory.join(format!("app-j8{ext}"));
    let stdout_j8 = build_thin(&cache_j8, &out_j8, "8", false);
    let units_j8 = read_units(&cache_j8);
    assert_eq!(stdout_j1, stdout_j8);
    assert_eq!(
        units_j1, units_j8,
        "unit keys/bitcode must match j=1 vs j=8"
    );

    // Warm cache: delete only whole-build 64-hex entries from cache_j8, keep units/ and thinlto/.
    for entry in fs::read_dir(&cache_j8).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
            let path = entry.path();
            if path.is_dir() {
                fs::remove_dir_all(path).unwrap();
            } else {
                fs::remove_file(path).unwrap();
            }
        }
    }
    let out_warm = directory.join(format!("app-warm{ext}"));
    let stdout_warm = build_thin(&cache_j8, &out_warm, "8", false);
    let units_warm = read_units(&cache_j8);
    assert_eq!(stdout_j1, stdout_warm);
    assert_eq!(
        units_j1, units_warm,
        "warm-cache rebuild must preserve identical ThinLTO unit keys and bitcode"
    );

    // Trap-site equivalence between --lto full (Dense) and --lto thin (Stable).
    let full_cache = directory.join("cache-full-trap");
    let full_out = directory.join(format!("app-full-trap{ext}"));
    let full_res = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args([
            "build",
            "-O3",
            "--lto",
            "full",
            "--trap-info",
            "--no-kg",
            "-o",
        ])
        .arg(&full_out)
        .arg(&proj)
        .env("TSUZURI_CACHE_DIR", &full_cache)
        .output()
        .unwrap();
    assert!(
        full_res.status.success(),
        "{}",
        String::from_utf8_lossy(&full_res.stderr)
    );
    let thin_trap_cache = directory.join("cache-thin-trap");
    let thin_trap_out = directory.join(format!("app-thin-trap{ext}"));
    let stdout_trap = build_thin(&thin_trap_cache, &thin_trap_out, "8", true);
    assert_eq!(stdout_trap, stdout_j1);

    let site_set = |bin_path: &Path| -> BTreeSet<(String, String, u64, u64)> {
        let mut trap_path = bin_path.as_os_str().to_os_string();
        trap_path.push(".trap.json");
        let parsed: serde_json::Value =
            serde_json::from_slice(&fs::read(trap_path).unwrap()).unwrap();
        parsed["sites"]
            .as_array()
            .unwrap()
            .iter()
            .map(|site| {
                (
                    site["kind"].as_str().unwrap().to_owned(),
                    site["path"].as_str().unwrap().to_owned(),
                    site["span"]["line"].as_u64().unwrap(),
                    site["span"]["column"].as_u64().unwrap(),
                )
            })
            .collect()
    };
    let full_sites = site_set(&full_out);
    let thin_sites = site_set(&thin_trap_out);
    assert!(!full_sites.is_empty());
    assert_eq!(
        full_sites, thin_sites,
        "--lto thin trap site (kind, path, line, column) set must match --lto full"
    );

    fs::remove_dir_all(directory).unwrap();
}

/// Normalizes only wall-clock PE timestamps (COFF header, Export Directory, and Debug Directory
/// entries emitted e.g. by `/CETCOMPAT`) on Windows so cross-build comparisons stay strict on
/// code, data, symbols, and headers while macOS/Linux/WASM compare raw bytes verbatim.
fn normalize_artifact_bytes(mut bytes: Vec<u8>) -> Vec<u8> {
    let read_u16 = |buf: &[u8], off: usize| u16::from_le_bytes([buf[off], buf[off + 1]]);
    let read_u32 = |buf: &[u8], off: usize| {
        u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    };
    if cfg!(windows) && bytes.len() >= 64 && read_u16(&bytes, 0) == 0x5a4d {
        let pe = read_u32(&bytes, 0x3c) as usize;
        if pe >= 64
            && pe.checked_add(24).is_some_and(|e| e <= bytes.len())
            && read_u32(&bytes, pe) == 0x0000_4550
        {
            let sections = read_u16(&bytes, pe + 6) as usize;
            let opt_size = read_u16(&bytes, pe + 20) as usize;
            let opt_offset = pe + 24;
            let sec_offset = opt_offset + opt_size;
            assert!(
                sections > 0
                    && sec_offset
                        .checked_add(sections * 40)
                        .is_some_and(|e| e <= bytes.len()),
                "invalid PE section headers"
            );
            bytes[pe + 8..pe + 12].fill(0);
            let rva_to_offset = |buf: &[u8], rva: u32, size: u32| -> Option<usize> {
                for i in 0..sections {
                    let sh = sec_offset + i * 40;
                    let vsize = read_u32(buf, sh + 8);
                    let vaddr = read_u32(buf, sh + 12);
                    let raw_size = read_u32(buf, sh + 16);
                    let raw_ptr = read_u32(buf, sh + 20);
                    let span = if vsize > 0 {
                        vsize.min(raw_size)
                    } else {
                        raw_size
                    };
                    if rva >= vaddr
                        && rva
                            .checked_add(size)
                            .is_some_and(|end| end <= vaddr.saturating_add(span))
                    {
                        let off = (raw_ptr as usize).checked_add((rva - vaddr) as usize)?;
                        if off.checked_add(size as usize)? <= buf.len() {
                            return Some(off);
                        }
                    }
                }
                None
            };
            let magic = if opt_size >= 2 {
                read_u16(&bytes, opt_offset)
            } else {
                0
            };
            let dd_base = match magic {
                0x20b => 112usize,
                0x10b => 96usize,
                _ => 0usize,
            };
            if dd_base > 0 && opt_size >= dd_base {
                let num_rva = read_u32(&bytes, opt_offset + dd_base - 4) as usize;
                assert!(
                    dd_base
                        .checked_add(num_rva * 8)
                        .is_some_and(|e| e <= opt_size),
                    "invalid PE data directories"
                );
                if num_rva > 0 {
                    let exp_rva = read_u32(&bytes, opt_offset + dd_base);
                    let exp_size = read_u32(&bytes, opt_offset + dd_base + 4);
                    if exp_rva > 0
                        && exp_size >= 40
                        && let Some(exp_off) = rva_to_offset(&bytes, exp_rva, 40)
                    {
                        bytes[exp_off + 4..exp_off + 8].fill(0);
                    }
                }
                if num_rva > 6 {
                    let dbg_rva = read_u32(&bytes, opt_offset + dd_base + 48);
                    let dbg_size = read_u32(&bytes, opt_offset + dd_base + 52);
                    if dbg_rva > 0 && dbg_size > 0 {
                        assert_eq!(dbg_size % 28, 0, "invalid PE debug directory size");
                        let dbg_off = rva_to_offset(&bytes, dbg_rva, dbg_size)
                            .expect("invalid PE debug directory RVA");
                        for off in (0..dbg_size as usize).step_by(28) {
                            bytes[dbg_off + off + 4..dbg_off + off + 8].fill(0);
                        }
                    }
                }
            }
        }
    }
    bytes
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hash = tsuzuri::cache::Sha256::new();
    hash.update(bytes);
    hash.hex()
}

fn read_runtime_cache_digests(cache_dir: &Path) -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    let Ok(rd) = fs::read_dir(cache_dir.join("runtime")) else {
        return map;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
            let meta_bytes = fs::read(entry.path().join("metadata.json")).unwrap();
            let meta: serde_json::Value = serde_json::from_slice(&meta_bytes).unwrap();
            let expected_sha = meta["files"]["artifact"]["sha256"]
                .as_str()
                .unwrap()
                .to_owned();
            let mut artifact = fs::read(entry.path().join("artifact")).unwrap();
            assert_eq!(
                sha256_hex(&artifact),
                expected_sha,
                "runtime cache artifact SHA-256 mismatch for {name}"
            );
            if cfg!(windows) && artifact.len() >= 20 {
                let machine = u16::from_le_bytes(artifact[0..2].try_into().unwrap());
                let sections = usize::from(u16::from_le_bytes(artifact[2..4].try_into().unwrap()));
                if matches!(machine, 0x14c | 0x8664 | 0xaa64)
                    && artifact[16..18] == [0, 0]
                    && sections > 0
                    && 20 + sections * 40 <= artifact.len()
                {
                    // Native Clang COFF `.o` embeds wall-clock TimeDateStamp at bytes 4..8.
                    artifact[4..8].fill(0);
                }
            }
            map.insert(name, sha256_hex(&artifact));
        }
    }
    map
}

fn strip_whole_build_entries(cache_dir: &Path) {
    if let Ok(rd) = fs::read_dir(cache_dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
    let _ = fs::remove_dir_all(cache_dir.join("inputs"));
}

/// PB47 S1/S2 & Phase 2 (D4): parallel runtime object compilation (and Phase 2 split single-module
/// compile + link) produces byte-identical artifacts, stderr messages, and `<cache>/runtime/`
/// entries across cold runtime cache, warm runtime cache (whole-build entry removed),
/// `TSUZURI_THREADS=1`, and `TSUZURI_THREADS=8` for native `-O3` (ThinLTO and single-module
/// `--lto full` / `--strip`), wasm32 `-O3 --wasm-host wasi`, and `examples/tzroutines` native `-g`.
#[test]
fn pb47_parallel_runtime_objects_are_byte_identical_across_cache_and_threads() {
    if Command::new(clang()).arg("--version").output().is_err() {
        return;
    }
    let directory = scratch("pb47-identity");
    let proj = directory.join("proj");
    fs::create_dir_all(&proj).unwrap();
    for idx in 0..8 {
        fs::write(
            proj.join(format!("Mod{idx}.tz")),
            format!(
                "def step :: f64 -> f64\nfn step x = Math.sin (x + {}.0) + {}.25\n",
                idx + 1,
                idx
            ),
        )
        .unwrap();
    }
    let sum_expr: String = (0..8)
        .map(|idx| format!("Mod{idx}.step 0.5"))
        .collect::<Vec<_>>()
        .join(" + ");
    fs::write(
        proj.join("Main.tz"),
        format!(
            "def main :: unit -> i32 = \\() ->\n    let total = {sum_expr}\n    do! IO.puts (str total)\n    0\n"
        ),
    )
    .unwrap();

    let ext = if cfg!(windows) { ".exe" } else { "" };

    let run_mode = |project: &Path,
                    extra_args: &[&str],
                    out_path: &Path,
                    cache_dir: &Path,
                    threads: Option<&str>|
     -> (Vec<u8>, Vec<u8>) {
        let _ = fs::remove_file(out_path);
        let mut dwarf = out_path.as_os_str().to_owned();
        dwarf.push(".dwarf");
        let _ = fs::remove_file(PathBuf::from(&dwarf));
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        cmd.arg("build")
            .arg(project)
            .args(extra_args)
            .arg("--no-kg")
            .arg("-o")
            .arg(out_path)
            .env("TSUZURI_CACHE_DIR", cache_dir)
            .env_remove("TSUZURI_CODEGEN_UNITS");
        match threads {
            Some(value) => {
                cmd.env("TSUZURI_THREADS", value);
            }
            None => {
                cmd.env_remove("TSUZURI_THREADS");
            }
        }
        let output = cmd.output().unwrap();
        assert!(
            output.status.success(),
            "build {:?} (threads={threads:?}) failed:\n{}",
            extra_args,
            String::from_utf8_lossy(&output.stderr)
        );
        (fs::read(out_path).unwrap(), output.stderr)
    };

    let check_4modes = |label: &str, project: &Path, extra_args: &[&str], is_wasm: bool| {
        let work = directory.join(label);
        fs::create_dir_all(&work).unwrap();
        let out = work.join(if is_wasm {
            "app.wasm".to_owned()
        } else {
            format!("app{ext}")
        });
        let c_cold = work.join("cache-cold");
        let c_t1 = work.join("cache-t1");
        let c_t8 = work.join("cache-t8");

        let (cold_bytes, cold_err) = run_mode(project, extra_args, &out, &c_cold, None);
        let cold_rt = read_runtime_cache_digests(&c_cold);
        let expected_run = (!is_wasm).then(|| {
            let r = Command::new(&out).output().unwrap();
            assert!(r.status.success());
            r.stdout
        });

        strip_whole_build_entries(&c_cold);
        let (warm_bytes, warm_err) = run_mode(project, extra_args, &out, &c_cold, None);
        let (t1_bytes, t1_err) = run_mode(project, extra_args, &out, &c_t1, Some("1"));
        let t1_rt = read_runtime_cache_digests(&c_t1);
        let (t8_bytes, t8_err) = run_mode(project, extra_args, &out, &c_t8, Some("8"));
        let t8_rt = read_runtime_cache_digests(&c_t8);
        if let Some(ref expected) = expected_run {
            let r = Command::new(&out).output().unwrap();
            assert!(r.status.success());
            assert_eq!(&r.stdout, expected, "{label}: t8 stdout diverged");
        }

        assert_eq!(cold_err, warm_err, "{label}: cold vs warm stderr diverged");
        assert_eq!(cold_err, t1_err, "{label}: cold vs t1 stderr diverged");
        assert_eq!(cold_err, t8_err, "{label}: cold vs t8 stderr diverged");
        assert!(
            !cold_rt.is_empty(),
            "{label}: expected runtime cache entries"
        );
        assert_eq!(
            cold_rt, t1_rt,
            "{label}: cold vs t1 runtime cache digests diverged"
        );
        assert_eq!(
            cold_rt, t8_rt,
            "{label}: cold vs t8 runtime cache digests diverged"
        );

        let n_cold = normalize_artifact_bytes(cold_bytes);
        let n_warm = normalize_artifact_bytes(warm_bytes);
        let n_t1 = normalize_artifact_bytes(t1_bytes);
        let n_t8 = normalize_artifact_bytes(t8_bytes);
        assert_eq!(n_cold, n_warm, "{label}: cold vs warm artifact diverged");
        assert_eq!(n_cold, n_t1, "{label}: cold vs t1 artifact diverged");
        assert_eq!(n_cold, n_t8, "{label}: cold vs t8 artifact diverged");
    };

    // 1. Native -O3 ThinLTO (Phase 1 overlap with codegen units)
    check_4modes("native-o3-thin", &proj, &["-O3", "--lto", "thin"], false);
    // 2. Native -O3 --lto full (Phase 2 split single-module compile+link cold/t8 vs combined warm/t1)
    check_4modes("native-o3-full", &proj, &["-O3", "--lto", "full"], false);
    if !cfg!(windows) {
        check_4modes(
            "native-o3-full-strip",
            &proj,
            &["-O3", "--lto", "full", "--strip"],
            false,
        );
    }

    // 3. WebAssembly -O3 --wasm-host wasi (overlaps numeric + math + wasi with module.ll -c)
    let wasm_ld = std::env::var_os("TSUZURI_WASM_LD").unwrap_or_else(|| "wasm-ld".into());
    let probe_c = directory.join("pb47_wasm_probe.c");
    let probe_o = directory.join("pb47_wasm_probe.o");
    fs::write(&probe_c, "int tz_pb47_probe(void) { return 0; }\n").unwrap();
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
        check_4modes(
            "wasm-o3-wasi",
            &proj,
            &["-O3", "--target", "wasm32", "--wasm-host", "wasi"],
            true,
        );
    }

    // 4. `examples/tzroutines` native `-g` (`native-c` + `stack-debug` + `report-darwin` on macOS).
    let tz_work = directory.join("tzroutines-g");
    fs::create_dir_all(&tz_work).unwrap();
    let tz_out = tz_work.join(format!("tz{ext}"));
    let tz_proj = root().join("examples/tzroutines");
    let tz_cold = tz_work.join("cache-cold");
    let tz_t1 = tz_work.join("cache-t1");
    let tz_t8 = tz_work.join("cache-t8");

    let (tz_cold_bytes, tz_cold_err) = run_mode(&tz_proj, &["-O0", "-g"], &tz_out, &tz_cold, None);
    let tz_cold_rt = read_runtime_cache_digests(&tz_cold);
    let tz_text_cold = cfg!(target_os = "macos").then(|| {
        let out = Command::new("otool")
            .args(["-t"])
            .arg(&tz_out)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
    });
    let tz_run_cold = Command::new(&tz_out).output().unwrap();
    assert!(tz_run_cold.status.success());
    assert_eq!(
        String::from_utf8_lossy(&tz_run_cold.stdout).trim(),
        "21325334000"
    );

    strip_whole_build_entries(&tz_cold);
    let (tz_warm_bytes, tz_warm_err) = run_mode(&tz_proj, &["-O0", "-g"], &tz_out, &tz_cold, None);
    let (tz_t1_bytes, tz_t1_err) = run_mode(&tz_proj, &["-O0", "-g"], &tz_out, &tz_t1, Some("1"));
    let tz_t1_rt = read_runtime_cache_digests(&tz_t1);
    let (tz_t8_bytes, tz_t8_err) = run_mode(&tz_proj, &["-O0", "-g"], &tz_out, &tz_t8, Some("8"));
    let tz_t8_rt = read_runtime_cache_digests(&tz_t8);
    let tz_text_t8 = cfg!(target_os = "macos").then(|| {
        let out = Command::new("otool")
            .args(["-t"])
            .arg(&tz_out)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
    });
    let tz_run_t8 = Command::new(&tz_out).output().unwrap();
    assert!(tz_run_t8.status.success());
    assert_eq!(tz_run_t8.stdout, tz_run_cold.stdout);

    assert_eq!(tz_cold_err, tz_warm_err);
    assert_eq!(tz_cold_err, tz_t1_err);
    assert_eq!(tz_cold_err, tz_t8_err);
    assert!(!tz_cold_rt.is_empty());
    assert_eq!(tz_cold_rt, tz_t1_rt);
    assert_eq!(tz_cold_rt, tz_t8_rt);
    if cfg!(target_os = "macos") {
        // Apple ld records per-invocation N_OSO temp-dir path/mtime in Mach-O `-g` symbol tables;
        // verify code bytes (`__TEXT,__text`) and every cached runtime object are bit-identical.
        assert_eq!(tz_text_cold, tz_text_t8);
    } else if !cfg!(windows) {
        assert_eq!(tz_cold_bytes, tz_warm_bytes);
        assert_eq!(tz_cold_bytes, tz_t1_bytes);
        assert_eq!(tz_cold_bytes, tz_t8_bytes);
    }

    fs::remove_dir_all(directory).unwrap();
}

/// PB47: `TSUZURI_THREADS=1` preserves serial Clang invocation order (`numeric.ll` before units,
/// `runtime.c` after units), and failure precedence under `TSUZURI_THREADS=8` matches
/// `TSUZURI_THREADS=1` across concurrent runtime + unit/module failures.
#[test]
fn pb47_serial_order_and_failure_precedence_match_single_thread() {
    if Command::new(clang()).arg("--version").output().is_err() {
        return;
    }
    let directory = scratch("pb47-order-errors");
    let ext = if cfg!(windows) { ".exe" } else { "" };
    // Wrapper MUST be named `clang` so `is_llvm_clang_tool()` and `is_standard_clang_tool()` stay true.
    let wrapper_dir = directory.join("bin");
    fs::create_dir_all(&wrapper_dir).unwrap();
    let wrapper_src = directory.join("clang_wrap.rs");
    let wrapper = wrapper_dir.join(format!("clang{ext}"));
    fs::write(
        &wrapper_src,
        r#"
use std::{env, fs::OpenOptions, io::Write, path::Path, process::{Command, exit}};
fn main() {
    let mut args: Vec<_> = env::args_os().skip(1).collect();
    let compiler = env::var_os("PB47_REAL_CLANG").unwrap();
    if cfg!(windows) && Path::new(&compiler).file_stem().is_some_and(|n| n == "tsuzuri-clang") {
        for arg in &mut args {
            if arg == "-Wl,/OPT:REF" { *arg = "-Wl,--gc-sections".into(); }
        }
    }
    let is_probe = args.iter().any(|a| a == "--version" || a == "-dM");
    let joined: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    if !is_probe {
        if let Ok(log_path) = env::var("PB47_LOG") {
            let mut f = OpenOptions::new().create(true).append(true).open(log_path).unwrap();
            let line = format!("{joined:?}\n");
            f.write_all(line.as_bytes()).unwrap();
        }
        if let Ok(fail_spec) = env::var("PB47_FAIL") {
            for pat in fail_spec.split(',').filter(|s| !s.is_empty()) {
                if joined.iter().any(|a| {
                    let fname = Path::new(a).file_name().and_then(|n| n.to_str()).unwrap_or("");
                    fname == pat
                        || (pat == "numeric.ll"
                            && (fname == "numeric.ll"
                                || (fname.starts_with("numeric-") && fname.ends_with(".ll"))))
                }) {
                    eprintln!("pb47 injected failure on {pat}");
                    exit(1);
                }
            }
        }
    }
    let status = Command::new(compiler).args(args).status().unwrap();
    exit(status.code().unwrap_or(1));
}
"#,
    )
    .unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let compiled = Command::new(rustc)
        .args(["--edition=2024", "-O"])
        .arg(&wrapper_src)
        .arg("-o")
        .arg(&wrapper)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "failed to compile wrapper: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let proj = directory.join("proj");
    fs::create_dir_all(&proj).unwrap();
    for idx in 0..4 {
        fs::write(
            proj.join(format!("Mod{idx}.tz")),
            format!(
                "def calc :: f64 -> f64\nfn calc x = Math.sin x + {}.25\n",
                idx + 1
            ),
        )
        .unwrap();
    }
    fs::write(
        proj.join("Main.tz"),
        "def main :: unit -> i32 = \\() ->\n    do! IO.puts (str (Mod0.calc 1.0 + Mod1.calc 2.0 + Mod2.calc 3.0 + Mod3.calc 4.0))\n    0\n",
    )
    .unwrap();

    // 1. Verify `TSUZURI_THREADS=1` invokes `numeric.ll` and `math.ll` before units and `runtime.c` after units.
    let order_log = directory.join("order.log");
    let order_out = directory.join(format!("order{ext}"));
    let order_cache = directory.join("order-cache");
    let order_res = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["build", "-O3", "--lto", "thin", "--no-kg", "-o"])
        .arg(&order_out)
        .arg(&proj)
        .env("TSUZURI_CACHE_DIR", &order_cache)
        .env("TSUZURI_CLANG", &wrapper)
        .env("PB47_REAL_CLANG", clang())
        .env("PB47_LOG", &order_log)
        .env("TSUZURI_THREADS", "1")
        .output()
        .unwrap();
    assert!(
        order_res.status.success(),
        "serial build failed: {}",
        String::from_utf8_lossy(&order_res.stderr)
    );
    let lines: Vec<String> = fs::read_to_string(&order_log)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    let numeric_pos = lines
        .iter()
        .position(|l| {
            l.contains("\"numeric.ll\"") || (l.contains("\"numeric-") && l.contains(".ll\""))
        })
        .expect("numeric.ll invocation logged");
    let math_pos = lines
        .iter()
        .position(|l| l.contains("\"math.ll\""))
        .expect("math.ll invocation logged");
    let first_unit_pos = lines
        .iter()
        .position(|l| l.contains("\"u00000.ll\""))
        .expect("unit invocation logged");
    let last_unit_pos = lines
        .iter()
        .rposition(|l| l.contains(".ll\"") && l.contains("\"u000"))
        .expect("last unit invocation logged");
    let runtime_c_pos = lines
        .iter()
        .position(|l| l.contains("\"runtime.c\""))
        .expect("runtime.c invocation logged");
    assert!(
        numeric_pos < math_pos && math_pos < first_unit_pos,
        "TSUZURI_THREADS=1 must compile numeric.ll then math.ll before units:\n{lines:#?}"
    );
    assert!(
        last_unit_pos < runtime_c_pos,
        "TSUZURI_THREADS=1 must compile runtime.c after units:\n{lines:#?}"
    );

    // 2. Verify failure precedence under TSUZURI_THREADS=8 matches TSUZURI_THREADS=1.
    let scenarios: &[(&str, &Path, &[&str], &str, &str)] = &[
        (
            "numeric-and-math-thin",
            &proj,
            &["-O3", "--lto", "thin"],
            "numeric.ll,math.ll",
            "pb47 injected failure on numeric.ll",
        ),
        (
            "numeric-and-unit",
            &proj,
            &["-O3", "--lto", "thin"],
            "numeric.ll,u00000.ll",
            "pb47 injected failure on numeric.ll",
        ),
        (
            "numeric-only",
            &proj,
            &["-O3", "--lto", "thin"],
            "numeric.ll",
            "pb47 injected failure on numeric.ll",
        ),
        (
            "runtime-c-only",
            &proj,
            &["-O3", "--lto", "thin"],
            "runtime.c",
            "pb47 injected failure on runtime.c",
        ),
        (
            "runtime-c-and-module",
            &proj,
            &["-O3", "--lto", "full"],
            "runtime.c,module.ll",
            "pb47 injected failure on runtime.c",
        ),
    ];
    let check_fail_scenario =
        |name: &str, target_proj: &Path, flags: &[&str], fail_spec: &str, expected_needle: &str| {
            let run_fail = |threads: &str| {
                let cache_dir = directory.join(format!("cache-{name}-t{threads}"));
                let out = directory.join(format!("out-{name}-t{threads}{ext}"));
                let res = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                    .arg("build")
                    .arg(target_proj)
                    .args(flags)
                    .args(["--no-kg", "-o"])
                    .arg(&out)
                    .env("TSUZURI_CACHE_DIR", &cache_dir)
                    .env("TSUZURI_CLANG", &wrapper)
                    .env("PB47_REAL_CLANG", clang())
                    .env("PB47_FAIL", fail_spec)
                    .env("TSUZURI_THREADS", threads)
                    .output()
                    .unwrap();
                assert!(
                    !res.status.success(),
                    "{name} (t={threads}) unexpectedly succeeded"
                );
                (res.status.code(), res.stderr)
            };
            let (code1, err1) = run_fail("1");
            let (code8, err8) = run_fail("8");
            assert_eq!(
                code1, code8,
                "{name}: exit code diverged between t=1 and t=8"
            );
            let text1 = String::from_utf8_lossy(&err1);
            let text8 = String::from_utf8_lossy(&err8);
            assert_eq!(
                text1, text8,
                "{name}: diagnostic stderr diverged between t=1 and t=8"
            );
            assert!(
                text8.contains(expected_needle),
                "{name}: expected `{expected_needle}` in stderr, got:\n{text8}"
            );
        };
    for &(name, target_proj, flags, fail_spec, expected_needle) in scenarios {
        check_fail_scenario(name, target_proj, flags, fail_spec, expected_needle);
    }

    // 3. Regression for `wait_pre_unit` -> `fail_stage2`: when both PreUnit jobs (`numeric.ll` and
    // `math.ll`) fail during a wasm32 `--backend fast` build, `wait_pre_unit` must not leave the
    // second error in `RuntimeJobs` for `fail_stage2` to overwrite `numeric.ll`'s first error.
    let wasm_ld = std::env::var_os("TSUZURI_WASM_LD").unwrap_or_else(|| "wasm-ld".into());
    let probe_c = directory.join("pb47_fail_wasm_probe.c");
    let probe_o = directory.join("pb47_fail_wasm_probe.o");
    fs::write(&probe_c, "int tz_pb47_fail_probe(void) { return 0; }\n").unwrap();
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
        let wasm_proj = directory.join("wasm_dual_preunit");
        fs::create_dir_all(&wasm_proj).unwrap();
        fs::write(
            wasm_proj.join("Main.tz"),
            "export def check :: bool = str 3.25 == \"3.25\" && Math.sin 0.0 == 0.0\n",
        )
        .unwrap();
        check_fail_scenario(
            "numeric-and-math-wasm-fast",
            &wasm_proj,
            &["-O0", "--target", "wasm32", "--backend", "fast"],
            "numeric.ll,math.ll",
            "pb47 injected failure on numeric.ll",
        );
    }

    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn gc18_thin_lto_inlines_equal_struct_and_tuple_calls() {
    use tsuzuri::driver::{LtoMode, OptLevel};
    if Command::new(clang()).arg("--version").output().is_err() {
        return;
    }
    let objdump = std::env::var_os("TSUZURI_OBJDUMP").unwrap_or_else(|| "llvm-objdump".into());
    if !Command::new(&objdump)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return;
    }
    let ext = if cfg!(windows) { ".exe" } else { "" };
    for (label, geo_src, call_expr) in [
        (
            "record",
            "record Size { w: i64, h: i64 }\nrecord Point { x: i64, y: i64 }\ndef area :: Size -> i64 = \\s -> s.w * s.h\ndef reach :: Point -> i64 = \\p -> Int.max p.x p.y\n",
            "Geo.area (Geo.Size { w: 3, h: 5 })",
        ),
        (
            "tuple",
            "record Point { x: i64, y: i64 }\ndef area :: (i64 * i64) -> i64 = \\s -> { let (w, h) = s; w * h }\ndef reach :: Point -> i64 = \\p -> Int.max p.x p.y\n",
            "Geo.area (3, 5)",
        ),
    ] {
        let directory = scratch(&format!("gc18-inline-{label}"));
        fs::write(directory.join("Geo.tz"), geo_src).unwrap();
        fs::write(
            directory.join("Main.tz"),
            format!(
                "def total :: ref [i64] -> ref [i64] -> i64 = \\xs ys ->\n    let mut sum = 0\n    for i in 0 ..< xs.length do sum = sum + Geo.reach (Geo.Point {{ x: xs[i], y: ys[i] }})\n    sum\ndef main :: unit -> i32 = \\() ->\n    let xs = Array.init 64 (\\i -> i * 37 % 4001)\n    let ys = Array.init 64 (\\i -> i * 91 % 3989)\n    let sum = {call_expr} + total (ref xs) (ref ys)\n    do! IO.puts $\"{{sum}}\"\n    0\n"
            ),
        )
        .unwrap();
        let project = Project::load(&directory).unwrap();
        let module = project.analyze().unwrap();
        let out = directory.join(format!("thin{ext}"));
        driver::build(
            &module,
            &project,
            &out,
            BuildOptions {
                optimization: OptLevel::O3,
                lto: LtoMode::Thin,
                cache: false,
                ..BuildOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("{label}: {}", e.message));
        let calls = instructions_naming(&objdump, &out, "Geo.reach");
        assert!(
            calls.is_empty(),
            "{label}: Geo.reach was not inlined under -O3 --lto thin: {calls:?}"
        );
        fs::remove_dir_all(directory).unwrap();
    }
}

#[test]
fn gc18_thin_lto_wasm_fixed_arrays_match_full() {
    use tsuzuri::driver::{LtoMode, OptLevel, Target};
    let wasm_ld = std::env::var_os("TSUZURI_WASM_LD").unwrap_or_else(|| "wasm-ld".into());
    if Command::new(clang()).arg("--version").output().is_err()
        || !Command::new(&wasm_ld)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        return;
    }
    let directory = scratch("gc18-wasm-fixed");
    type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);
    let cases: &[Case<'_>] = &[
        (
            "vec_push",
            &[(
                "Main.tz",
                "record Size { w: i64, h: i64 }\nrecord Point { x: i64, y: i64 }\nexport def f :: i64 -> i64 = \\k ->\n    let mut sizes: Vec<Size> = Vec.empty()\n    Vec.push_mut (Size { w: k, h: 3 }) (ref mut sizes)\n    let mut edges: Vec<[Point; 2]> = Vec.empty()\n    let edge: [Point; 2] = [Point { x: k, y: 2 }, Point { x: 5, y: k }]\n    Vec.push_mut edge (ref mut edges)\n    $\"{sizes[0].w} {edges[0][1].y}\".length\nexport def g :: i64 -> i64 = \\k ->\n    let mut pairs: Vec<[string; 2]> = Vec.empty()\n    let mut pair: [string; 2] = [$\"key number {k}\", $\"value {k}\"]\n    Array.swap_in 0 1 (ref mut pair)\n    Vec.push_mut pair (ref mut pairs)\n    pairs[0][0].length\n",
            )],
            "console.log(`${e.tz_f(3n)} ${e.tz_f(1234n)} ${e.tz_g(3n)} ${e.tz_g(1234n)}`);",
        ),
        (
            "shapes",
            &[
                (
                    "Geo.tz",
                    "record Size { w: i64, h: i64 }\nrecord Point { x: i64, y: i64 }\ndef area :: Size -> i64 = \\s -> s.w * s.h\ndef cross :: [Point; 2] -> i64 = \\p -> p[0].x * p[1].y - p[0].y * p[1].x\ndef moved :: Point -> [Point; 2] -> i64 = \\a p -> a.x * p[1].y\ndef tagged :: [(Point * i64); 1] -> i64 = \\p -> { let (a, b) = p[0]; a.x * b }\ndef ends2 :: i64 -> [Point; 2] = \\k -> [Point { x: k, y: 2 }, Point { x: 5, y: k }]\ndef ends3 :: i64 -> [Point; 3] = \\k -> [Point { x: k, y: 2 }, Point { x: 5, y: k }, Point { x: 1, y: k }]\n",
                ),
                (
                    "Main.tz",
                    "export def area :: i64 -> i64 = \\k -> $\"{k} {Geo.area (Geo.Size { w: k, h: 3 })}\".length\nexport def cross :: i64 -> i64 = \\k -> $\"{k} {Geo.cross [Geo.Point { x: k, y: 2 }, Geo.Point { x: 5, y: k }]}\".length\nexport def moved :: i64 -> i64 = \\k -> $\"{k} {Geo.moved (Geo.Point { x: k, y: 1 }) [Geo.Point { x: k, y: 2 }, Geo.Point { x: 5, y: k }]}\".length\nexport def tagged :: i64 -> i64 = \\k -> $\"{k} {Geo.tagged [(Geo.Point { x: k, y: 2 }, k)]}\".length\nexport def ends2 :: i64 -> i64 = \\k -> { let p = Geo.ends2 k; $\"{k} {p[0].x * p[1].y}\".length }\nexport def ends3 :: i64 -> i64 = \\k -> { let p = Geo.ends3 k; $\"{k} {p[0].x * p[2].y}\".length }\nexport def value :: i64 -> i64 = \\k -> { let edges: [[Geo.Point; 2]] = [[Geo.Point { x: k, y: 2 }, Geo.Point { x: 5, y: k }]]; let all = Array.map Geo.cross edges; $\"{k} {all[0]}\".length }\n",
                ),
            ],
            "console.log([e.tz_cross(3n), e.tz_moved(3n), e.tz_tagged(3n), e.tz_ends2(3n), e.tz_ends3(3n), e.tz_value(3n)].join(' '));",
        ),
        (
            "tuple_checked",
            &[
                (
                    "Geo.tz",
                    "record Point { x: i64, y: i64 }\nrecord Seat { row: i64, free: bool }\ndef area :: (i64 * i64) -> i64 = \\size -> { let (w, h) = size; w * h }\ndef cross :: [Point; 2] -> i64 = \\p -> p[0].x * p[1].y - p[0].y * p[1].x\ndef first_free :: [Seat; 2] -> i64 = \\seats -> if seats[0].free then seats[0].row else seats[1].row\n",
                ),
                (
                    "Main.tz",
                    "export def area :: i64 -> i64 = \\k -> $\"{k} {Geo.area (k, 3)}\".length\nexport def cross :: i64 -> i64 = \\k -> $\"{k} {Geo.cross [Geo.Point { x: k, y: 2 }, Geo.Point { x: 5, y: k }]}\".length\nexport def seat :: i64 -> i64 = \\k -> { let mut sum = 0; for i in 0 .. k .. 100 do sum = sum + Geo.first_free [Geo.Seat { row: i, free: i > 10 }, Geo.Seat { row: k, free: true }]; $\"{sum}\".length }\n",
                ),
            ],
            "console.log(`${e.tz_cross(3n)} ${e.tz_cross(1234n)} ${e.tz_seat(3n)} ${e.tz_seat(1234n)}`);",
        ),
        (
            "union_alias",
            &[(
                "Main.tz",
                "union Color = Red | Green\nrecord Size { w: i64, c: Color }\nrecord Point { x: i64, y: i8 }\nexport def f :: i64 -> i64 = \\k ->\n    let mut sizes: Vec<Size> = Vec.empty()\n    Vec.push_mut (Size { w: k, c: Color.Green }) (ref mut sizes)\n    let mut edges: Vec<[Point; 2]> = Vec.empty()\n    let edge: [Point; 2] = [Point { x: k, y: 2 }, Point { x: k, y: 5 }]\n    Vec.push_mut edge (ref mut edges)\n    $\"{sizes[0].w} {edges[0][1].x}\".length\n",
            )],
            "console.log(`${e.tz_f(3n)} ${e.tz_f(1234n)}`);",
        ),
    ];
    for (name, files, js) in cases {
        let dir = directory.join(name);
        fs::create_dir_all(&dir).unwrap();
        for (file, body) in *files {
            fs::write(dir.join(file), body).unwrap();
        }
        let project = Project::load(&dir).unwrap();
        let module = project.analyze().unwrap();
        let run_wasm = |lto: LtoMode| {
            let wasm = dir.join(format!("{name}-{lto:?}.wasm"));
            driver::build(
                &module,
                &project,
                &wasm,
                BuildOptions {
                    target: Target::Wasm32,
                    emit: tsuzuri::driver::Emit::Wasm,
                    optimization: OptLevel::O3,
                    lto,
                    cache: false,
                    ..BuildOptions::default()
                },
            )
            .unwrap_or_else(|e| panic!("{name} {lto:?}: {}", e.message));
            let script = format!(
                "const e = new WebAssembly.Instance(new WebAssembly.Module(require('fs').readFileSync({:?}))).exports; {js}",
                wasm
            );
            let out = Command::new("node").args(["-e", &script]).output().unwrap();
            assert!(
                out.status.success(),
                "{name} {lto:?} failed:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap()
        };
        let expected = run_wasm(LtoMode::Full);
        let got = run_wasm(LtoMode::Thin);
        assert_eq!(got, expected, "{name}");
    }
    fs::remove_dir_all(directory).unwrap();
}
