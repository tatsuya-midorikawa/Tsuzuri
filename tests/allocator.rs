use std::{collections::BTreeSet, path::Path};

use tsuzuri::driver::{BuildOptions, Emit, Project, Target};
use tsuzuri::llvm::{self, Allocator, EmitOptions, Entry};
use tsuzuri::target::{Platform, PlatformScope, Triple};
use tsuzuri::trap::{TrapKind, TrapSource};

const HOST_HEAP: &str = include_str!("../src/runtime/heap-host.ll");
const NATIVE_HEAP: &str = include_str!("../src/runtime/heap-native.ll");
const COUNTING_HEAP: &str = include_str!("../src/runtime/heap-counting.ll");
const SMALL_HEAP: &str = include_str!("../src/runtime/heap-small.ll");
const SMALL_SHIM: &str = include_str!("../src/runtime/heap-small-native.ll");

fn fixture() -> tsuzuri::check::CheckedModule {
    Project::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/host_abi/Main.tz"))
        .unwrap()
        .analyze()
        .unwrap()
}

fn options(wasm: bool, allocator: Allocator) -> EmitOptions {
    EmitOptions {
        entry: Entry::Library,
        wasm,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator,
        f16: llvm::F16Path::Soft,
    }
}

fn emit(module: &tsuzuri::check::CheckedModule, wasm: bool, allocator: Allocator) -> String {
    llvm::emit_with_options(module, options(wasm, allocator)).unwrap()
}

#[test]
fn system_allocator_output_is_unchanged() {
    let module = fixture();
    for wasm in [false, true] {
        assert_eq!(
            emit(&module, wasm, Allocator::System),
            llvm::emit_target(&module, Entry::Library, wasm).unwrap()
        );
    }
}

/// The heap files as they are: a Mach-O target changes `@tz.realloc` (`mach_o_realloc_moves_large_blocks`).
fn not_mach_o() -> PlatformScope {
    PlatformScope::enter(Platform::new(Some(Triple::X86_64LinuxGnu)))
}

#[test]
fn host_allocator_swaps_only_the_heap_runtime() {
    let _target = not_mach_o();
    let module = fixture();
    let system = emit(&module, false, Allocator::System);
    let host = emit(&module, false, Allocator::Host);
    assert_eq!(host, emit(&module, false, Allocator::Host));
    assert!(system.contains(NATIVE_HEAP) && host.contains(HOST_HEAP));
    assert_eq!(
        host.replacen(HOST_HEAP, "", 1),
        system.replacen(NATIVE_HEAP, "", 1)
    );
    assert_eq!(
        host.matches("declare ptr @tsuzuri_host_alloc(i64, i64)")
            .count(),
        1
    );
    for libc in ["@malloc", "@free(", "@realloc("] {
        assert!(!host.contains(libc), "{libc}");
    }
    // A WASM module imports the three functions instead of linking them.
    let wasm = emit(&module, true, Allocator::Host);
    for name in ["alloc", "free", "realloc"] {
        assert!(
            wasm.contains(&format!(
                "\"wasm-import-module\"=\"tsuzuri_heap\" \"wasm-import-name\"=\"{name}\""
            )),
            "{name}"
        );
    }
    assert!(
        !wasm.contains("@tz.heap.free = "),
        "the module keeps no free list"
    );
}

#[test]
fn small_allocator_swaps_only_the_heap_runtime() {
    let _target = not_mach_o();
    let module = fixture();
    let system = emit(&module, false, Allocator::System);
    let small = emit(&module, false, Allocator::Small);
    assert_eq!(small, emit(&module, false, Allocator::Small));
    // The heap is the end of the module, so what precedes it is the same with either allocator.
    assert!(system.ends_with(NATIVE_HEAP));
    let program = &system[..system.len() - NATIVE_HEAP.len()];
    assert!(small.starts_with(program));
    assert!(small.ends_with(SMALL_SHIM));
    let heap = &small[program.len()..];
    assert!(heap.starts_with("; Generated from heap-small.c by generate_heap.py"));
    // The generated runtime keeps its lines; only a declaration that the program has already made is dropped once.
    for line in SMALL_HEAP
        .lines()
        .filter(|line| !line.starts_with("declare"))
    {
        assert!(heap.contains(line), "{line}");
    }
    let count = |text: &str, needle: &str| text.matches(needle).count();
    // LLVM drops an allocation that is freed unread only while it sees a call to a function with the allocation attributes,
    // so the two entry points stay calls (noinline) and carry them; realloc is opaque.
    assert_eq!(
        count(&small, "define internal noalias ptr @tsuzuri_small_alloc("),
        1
    );
    assert_eq!(
        count(
            &small,
            "define internal void @tsuzuri_small_free(ptr noundef allocptr "
        ),
        1
    );
    assert_eq!(
        count(
            &small,
            "noinline allockind(\"alloc,uninitialized\") allocsize(0) \"alloc-family\"=\"tsuzuri_small\" {"
        ),
        1
    );
    assert_eq!(
        count(
            &small,
            "noinline allockind(\"free\") \"alloc-family\"=\"tsuzuri_small\" {"
        ),
        1
    );
    assert_eq!(
        count(&small, "define internal ptr @tsuzuri_small_realloc("),
        1
    );
    assert_eq!(
        count(&small, "define weak hidden void @tsuzuri_small_stats("),
        1
    );
    assert_eq!(
        count(&small, "@tsuzuri_small_shared = weak hidden global"),
        1
    );
    assert_eq!(count(&small, " thread_local "), 1);
    assert_eq!(
        small
            .lines()
            .filter(|line| line.starts_with("define") && line.contains("@tz.alloc("))
            .count(),
        1
    );
    // The C library serves the blocks over 512 bytes; nothing else of the system is needed.
    for declaration in [
        "declare ptr @malloc(",
        "declare ptr @realloc(",
        "declare void @free(",
    ] {
        assert_eq!(count(&small, declaration), 1, "{declaration}");
    }
    for call in [
        "@aligned_alloc",
        "@posix_memalign",
        "@mmap",
        "@calloc",
        "@pthread_",
    ] {
        assert!(!small.contains(call), "{call}");
    }
    // The default output never mentions the size classes.
    assert!(!system.contains("tsuzuri_small"));
    assert_eq!(emit(&module, false, Allocator::System), system);
}

/// TZ14: the callback of `Parallel.*` grows a `Vec` (`tsuzuri_small_realloc`, which finds its thread's
/// cache through `@llvm.threadlocal.address`) on either side of a nested `Parallel.init` of two
/// chunks, where the helper tzroutine that runs it waits and may go on on another thread.
const NESTED_GROWTH: &str = "export def grow :: i64 -> i64
fn grow i =
    let mut v: Vec<i64> = Vec.empty()
    for k in 1 ..= 40 do
        v = Vec.add k v
    let inner = Parallel.init 8192 (\\j -> j + i)
    let s = Array.sum (ref inner)
    for k in 1 ..= 40 do
        v = Vec.add (k + s) v
    Vec.len (ref v)

export def run :: i64 -> i64
fn run n =
    let outer = Parallel.init n (\\i -> grow i)
    Array.sum (ref outer)
";

/// TZ14: the callback of `Parallel.*` grows a `Vec` and does nothing that can wait: no call through
/// a closure, no extern, no runtime function other than the allocator, no nested `Parallel.*`.
const FLAT_GROWTH: &str = "export def grow :: i64 -> i64
fn grow i =
    let mut v: Vec<i64> = Vec.empty()
    for k in 1 ..= 64 do
        v = Vec.add (k + i) v
    Vec.len (ref v)

export def run :: i64 -> i64
fn run n =
    let outer = Parallel.init n (\\i -> grow i)
    Array.sum (ref outer)
";

/// TZ14: LLVM may keep the address that `@llvm.threadlocal.address` returns across a call, so a
/// native program in which a tzroutine may move to another thread keeps the runtime's function that
/// reads thread storage out of line: a program that spawns (TZ10), and one that calls `Parallel.*`
/// and whose helper tzroutines may wait inside a callback (a nested `Parallel.*`). A program whose
/// helpers cannot wait keeps its IR (a helper moves only at a wait, and the caller of a top-level
/// `Parallel.*` is a thread's pseudo-G), and so does a program without tzroutines.
#[test]
fn parallel_programs_keep_thread_storage_out_of_callbacks() {
    const REALLOC: &str = "define internal ptr @tsuzuri_small_realloc(";
    // The header of src/runtime/heap-small.ll, and the same with ` noinline` before its ` {`.
    let generated = SMALL_HEAP
        .lines()
        .find(|line| line.starts_with(REALLOC))
        .unwrap();
    let out_of_line = format!("{} noinline {{", generated.strip_suffix(" {").unwrap());
    let header = |source: &str| -> String {
        let module = tsuzuri::analyze(source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        // The other allocators read no thread storage in IR, so their IR has nothing to change.
        for allocator in [Allocator::System, Allocator::Host] {
            let ir = emit(&module, false, allocator);
            assert!(!ir.contains("@llvm.threadlocal.address"), "{allocator:?}");
        }
        let small = emit(&module, false, Allocator::Small);
        assert_eq!(small, emit(&module, false, Allocator::Small));
        let headers: Vec<&str> = small
            .lines()
            .filter(|line| line.starts_with(REALLOC))
            .collect();
        assert_eq!(headers.len(), 1, "{source}");
        // A program with tzroutines probes its frames (TZ02); Windows probes with `__chkstk` instead.
        headers[0].replace(" \"probe-stack\"=\"inline-asm\"", "")
    };
    let spawn = "export def go :: i64 -> i64\nfn go n =\n    tzroutine { () }\n    n\n";
    let sequential = NESTED_GROWTH.replace("Parallel.init", "Array.init");
    assert_eq!(
        header(&sequential),
        generated,
        "a program without tzroutines"
    );
    assert_eq!(
        header(FLAT_GROWTH),
        generated,
        "Parallel.* without a spawn, whose helpers cannot wait"
    );
    assert_eq!(
        header(NESTED_GROWTH),
        out_of_line,
        "Parallel.* without a spawn, whose helpers wait for a nested Parallel.*"
    );
    for source in [FLAT_GROWTH, NESTED_GROWTH] {
        assert_eq!(
            header(&format!("{source}{spawn}")),
            out_of_line,
            "a program that spawns (TZ10)"
        );
    }
}

/// PR61: the slot of a moved value holds null, and the drops at the end of its scope pass that null to `@tz.free`. Every
/// heap returns for null in its first block: it calls no allocator, and the threads heap does not take its lock.
#[test]
fn free_returns_for_null_before_it_touches_the_heap() {
    for (name, heap) in [
        ("heap-native.ll", NATIVE_HEAP),
        ("heap-small-native.ll", SMALL_SHIM),
        ("heap-host.ll", HOST_HEAP),
        ("heap-counting.ll", COUNTING_HEAP),
        ("heap-wasm.ll", include_str!("../src/runtime/heap-wasm.ll")),
        (
            "heap-wasm64.ll",
            include_str!("../src/runtime/heap-wasm64.ll"),
        ),
        (
            "heap-wasm-threads.ll",
            include_str!("../src/runtime/heap-wasm-threads.ll"),
        ),
    ] {
        let start = heap
            .find("define internal void @tz.free(ptr ")
            .unwrap_or_else(|| panic!("{name} defines @tz.free"));
        let body = &heap[start..start + heap[start..].find("\n}\n").unwrap()];
        let exit = body
            .split_once("{\nentry:\n  %null = icmp eq ptr %pointer, null\n  br i1 %null, label %")
            .and_then(|(_, rest)| rest.split_once(','))
            .unwrap_or_else(|| panic!("{name} tests for null first:\n{body}"))
            .0;
        assert!(
            body.contains(&format!("\n{exit}:\n  ret void")),
            "{name} returns for null:\n{body}"
        );
    }
}

/// PR61: a value that only some paths move (tests/fixtures/moved_values). The drops at the end of the scope get null on the
/// paths that moved it and the value on the others; the counting heap sees every block freed once either way.
#[test]
fn moved_values_are_freed_once_on_every_path() {
    use std::process::Command;
    use tsuzuri::driver::OptLevel;

    // A round with `size` elements makes the two blocks of its Vecs and one block per name, or none if it is empty.
    let rounds = 3000;
    let size = |round: i64| round % 7;
    let total: i64 = (0..rounds)
        .map(|round| 1 + size(round) * if round % 3 == 0 { 2 } else { 1 })
        .sum();
    let blocks: i64 = (0..rounds)
        .map(size)
        .filter(|&size| size > 0)
        .map(|size| size + 2)
        .sum();
    let source = format!(
        "{}
export def moved_blocks :: own i64 -> i64 = \\rounds ->
    let start = Alloc.snapshot ()
    let total = moved_total rounds
    let used = Alloc.since start
    if used.allocs == used.frees && total > 0 then used.allocs else -1

$\"{{moved_total {rounds}}} {{moved_blocks {rounds}}}\"
",
        include_str!("fixtures/moved_values/Main.tz")
    );
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("pr61-moved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Main.tz"), source).unwrap();
    let project = Project::load(&dir.join("Main.tz")).unwrap();
    let checked = project.analyze().unwrap();
    let build = |output: &Path, options: BuildOptions| {
        let options = BuildOptions {
            allocator: Allocator::Counting,
            ..options
        };
        tsuzuri::driver::build(&checked, &project, output, options)
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    };
    let stdout = |command: &mut Command| {
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    for optimization in [OptLevel::O0, OptLevel::O3] {
        let native = dir.join(format!("moved-{optimization:?}"));
        build(
            &native,
            BuildOptions {
                target: Target::Native,
                emit: Emit::Executable,
                optimization,
                ..BuildOptions::default()
            },
        );
        assert_eq!(
            stdout(&mut Command::new(&native)),
            format!("{total} {blocks}"),
            "native {optimization:?}"
        );

        let wasm = dir.join(format!("moved-{optimization:?}.wasm"));
        build(
            &wasm,
            BuildOptions {
                target: Target::Wasm32,
                emit: Emit::Wasm,
                optimization,
                ..BuildOptions::default()
            },
        );
        let script = format!(
            "const {{ exports }} = new WebAssembly.Instance(new WebAssembly.Module(require('fs').readFileSync({wasm:?}))); \
             console.log(`${{exports.tz_moved_total({rounds}n)}} ${{exports.tz_moved_blocks({rounds}n)}}`);"
        );
        let output = stdout(Command::new("node").args(["-e", &script]));
        let (wasm_total, wasm_blocks) = output.split_once(' ').unwrap();
        assert_eq!(wasm_total, total.to_string(), "wasm32 {optimization:?}");
        // wasm32 has no inline strings, so the number that a name ends with is a block too.
        assert!(
            wasm_blocks.parse::<i64>().unwrap() >= blocks,
            "wasm32 {optimization:?}: {output}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn counting_allocator_wraps_the_target_heap() {
    let module = fixture();
    for wasm in [false, true] {
        let counting = emit(&module, wasm, Allocator::Counting);
        assert_eq!(counting, emit(&module, wasm, Allocator::Counting));
        assert!(counting.contains(COUNTING_HEAP));
        assert!(counting.contains("define void @tsuzuri_alloc_stats(ptr %stats)"));
        for function in ["@tz.alloc(", "@tz.free(", "@tz.realloc("] {
            let base = function.replace('(', ".base(");
            assert_eq!(
                counting
                    .lines()
                    .filter(|line| line.starts_with("define") && line.contains(function))
                    .count(),
                1,
                "{function}"
            );
            assert_eq!(
                counting
                    .lines()
                    .filter(|line| line.starts_with("define") && line.contains(&base))
                    .count(),
                1,
                "{base}"
            );
        }
        if !wasm {
            assert!(counting.contains("declare ptr @malloc(i64)"));
        }
    }
}

/// GA28: the C library of macOS keeps the pages of a large block that `realloc` grew in place to about twice its size
/// after `free`, so the `@tz.realloc` of a Mach-O target moves a block of 1 MiB or more by allocating, copying and
/// freeing with its own heap's functions, and keeps the heap's resize for the smaller blocks. The other native targets,
/// WebAssembly and `--allocator host` keep their `@tz.realloc` as it is; the tracked heap of `--trap-mode return` also
/// keeps its IR wrapper calling `@tsuzuri_tracked_realloc`, which performs the large-block move on macOS inside
/// `src/runtime/trap.c` so the block remains with its existing trap domain (GA53).
#[test]
fn mach_o_realloc_moves_large_blocks() {
    let source = "export def grow :: i64 -> i64\nfn grow count =\n    let mut values: Vec<i64> = Vec.empty()\n    for index in 1i64 ..= count do values = Vec.push_owned index values\n    let result = Vec.to_array values\n    Array.sum ref result\n";
    let module = tsuzuri::analyze(source)
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let sources = [TrapSource {
        path: "Main.tz",
        text: source,
    }];
    let body = |ir: &str, define: &str| -> String {
        let start = ir.find(define).unwrap_or_else(|| panic!("{define}\n{ir}"));
        ir[start..start + ir[start..].find("\n}\n").unwrap()].to_owned()
    };
    let threshold = "  %large = icmp uge i64 %old_size, 1048576\n";
    let copy = "  call void @llvm.memcpy.p0.p0.i64(ptr %fresh, ptr %old, i64 %bytes, i1 false)\n";
    // The allocator, the function of the heap that resizes, and the heap's allocation, free and resize.
    let heaps = [
        (
            Allocator::System,
            "define internal ptr @tz.realloc(",
            "@malloc",
            "@free",
            "@realloc",
        ),
        (
            Allocator::Counting,
            "define internal ptr @tz.realloc.base(",
            "@malloc",
            "@free",
            "@realloc",
        ),
        (
            Allocator::Small,
            "define internal ptr @tz.realloc(",
            "@tsuzuri_small_alloc",
            "@tsuzuri_small_free",
            "@tsuzuri_small_realloc",
        ),
        (
            // --trap-mode return: the tracked heap of the trap runtime keeps its IR wrapper;
            // macOS moves large blocks inside src/runtime/trap.c (GA53).
            Allocator::System,
            "define internal ptr @tz.realloc(",
            "@tsuzuri_tracked_malloc",
            "@tsuzuri_tracked_free",
            "@tsuzuri_tracked_realloc",
        ),
    ];
    for triple in [
        Triple::Aarch64AppleDarwin,
        Triple::Aarch64LinuxGnu,
        Triple::X86_64LinuxGnu,
        Triple::X86_64WindowsMsvc,
    ] {
        let _target = PlatformScope::enter(Platform::new(Some(triple)));
        for (allocator, define, allocate, free, resize) in heaps {
            let moves =
                triple == Triple::Aarch64AppleDarwin && !allocate.starts_with("@tsuzuri_tracked_");
            let build = || {
                if allocate.starts_with("@tsuzuri_tracked_") {
                    llvm::emit_trap_return(
                        &module,
                        options(false, allocator),
                        &sources,
                        None,
                        false,
                    )
                    .unwrap()
                    .ir
                } else {
                    emit(&module, false, allocator)
                }
            };
            let ir = build();
            assert_eq!(ir, build(), "{triple:?} {allocate}");
            let realloc = body(&ir, define);
            let label = format!("{triple:?} {allocate}\n{realloc}");
            assert!(
                realloc.contains(&format!("call ptr {resize}(ptr %old, i64 %new_size)\n")),
                "{label}"
            );
            if moves {
                for part in [
                    threshold,
                    &format!("  %fresh = call ptr {allocate}(i64 %new_size)\n"),
                    copy,
                    &format!("  call void {free}(ptr %old)\n  ret ptr %fresh\n"),
                ] {
                    assert!(realloc.contains(part), "{part}\n{label}");
                }
                assert_eq!(
                    ir.matches("declare void @llvm.memcpy.p0.p0.i64(").count(),
                    1,
                    "{label}"
                );
            } else {
                assert!(
                    !realloc.contains("1048576") && !realloc.contains("@llvm.memcpy"),
                    "{label}"
                );
            }
        }
        for (wasm, allocator) in [(true, Allocator::System), (false, Allocator::Host)] {
            let realloc = body(
                &emit(&module, wasm, allocator),
                "define internal ptr @tz.realloc(",
            );
            assert!(!realloc.contains("1048576"), "{triple:?} {allocator:?}");
        }
    }
}

#[test]
fn allocators_keep_allocation_failure_traps() {
    let source = "export def make :: i64 -> [i64]\nfn make count = new [i64](count, index -> index)\nexport def total :: i64 -> i64\nfn total count = Array.sum (make count)";
    let module = tsuzuri::analyze(source).unwrap();
    let sources = [TrapSource {
        path: "Main.tz",
        text: source,
    }];
    for wasm in [false, true] {
        let kinds = |allocator| {
            llvm::emit_with_trap_info(&module, options(wasm, allocator), &sources)
                .unwrap()
                .trap_sites
                .iter()
                .map(|site| site.kind)
                .collect::<BTreeSet<_>>()
        };
        let system = kinds(Allocator::System);
        assert!(system.contains(&TrapKind::AllocationFailure), "{system:?}");
        assert_eq!(kinds(Allocator::Host), system, "wasm: {wasm}");
        assert_eq!(kinds(Allocator::Counting), system, "wasm: {wasm}");
        if !wasm {
            assert_eq!(kinds(Allocator::Small), system);
        }
    }
}

#[test]
fn headers_list_the_allocator_functions() {
    let module = fixture();
    let plain = llvm::header(&module);
    assert_eq!(
        plain,
        llvm::header_with_allocator(&module, Allocator::System)
    );
    assert!(!plain.contains("tsuzuri_host_alloc") && !plain.contains("tsuzuri_alloc_stats"));
    let host = llvm::header_with_allocator(&module, Allocator::Host);
    let closing = host.rfind("#ifdef __cplusplus").unwrap();
    for prototype in [
        "void *tsuzuri_host_alloc(uint64_t size, uint64_t align);",
        "void tsuzuri_host_free(void *ptr, uint64_t size, uint64_t align);",
        "void *tsuzuri_host_realloc(void *ptr, uint64_t old_size, uint64_t new_size, uint64_t align);",
    ] {
        let at = host
            .find(prototype)
            .unwrap_or_else(|| panic!("{prototype}"));
        assert!(at < closing, "{prototype} is inside extern \"C\"");
    }
    let counting = llvm::header_with_allocator(&module, Allocator::Counting);
    let closing = counting.rfind("#ifdef __cplusplus").unwrap();
    let at = counting
        .find("void tsuzuri_alloc_stats(tsuzuri_allocation_stats *stats);")
        .unwrap();
    assert!(at < closing);
    assert!(counting.contains("#ifndef TSUZURI_ALLOCATION_STATS_DEFINED"));
    // The size classes add nothing to the interface.
    assert_eq!(
        llvm::header_with_allocator(&module, Allocator::Small),
        plain
    );
}

#[test]
fn allocator_options_reject_unsupported_outputs() {
    let reject = |options: BuildOptions, message: &str| {
        let error = options.validate().unwrap_err();
        assert_eq!(error.code, "E2000");
        assert!(error.message.contains(message), "{}", error.message);
    };
    let base = BuildOptions {
        emit: Emit::Object,
        ..BuildOptions::default()
    };
    for allocator in [Allocator::Host, Allocator::Counting] {
        for emit in [Emit::Object, Emit::Llvm, Emit::Header] {
            BuildOptions {
                emit,
                allocator,
                ..base
            }
            .validate()
            .unwrap();
        }
        for target in [Target::Wasm32, Target::Wasm64] {
            BuildOptions {
                target,
                emit: Emit::Wasm,
                allocator,
                ..base
            }
            .validate()
            .unwrap();
        }
        let executable = BuildOptions {
            emit: Emit::Executable,
            allocator,
            ..base
        };
        if allocator == Allocator::Counting {
            executable.validate().unwrap();
        } else {
            reject(
                executable,
                "requires object, LLVM IR, header, or WebAssembly output",
            );
        }
        reject(
            BuildOptions {
                allocator,
                trap_return: true,
                ..base
            },
            "--trap-mode return keeps its own tracked allocator",
        );
    }
    BuildOptions {
        target: Target::Wasm32,
        emit: Emit::Wasm,
        wasm_threads: true,
        allocator: Allocator::Counting,
        ..base
    }
    .validate()
    .unwrap();
    reject(
        BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            wasm_threads: true,
            allocator: Allocator::Host,
            ..base
        },
        "--allocator host cannot be combined with --wasm-feature threads",
    );
    let error = llvm::emit_with_options(&fixture(), options(true, Allocator::Host));
    assert!(
        error.is_ok(),
        "the library API accepts a WASM host allocator"
    );
}

#[test]
fn small_allocator_is_for_native_outputs() {
    let reject = |options: BuildOptions, message: &str| {
        let error = options.validate().unwrap_err();
        assert_eq!(error.code, "E2000");
        assert!(error.message.contains(message), "{}", error.message);
    };
    let base = BuildOptions {
        emit: Emit::Object,
        allocator: Allocator::Small,
        ..BuildOptions::default()
    };
    for emit in [Emit::Executable, Emit::Object, Emit::Llvm, Emit::Header] {
        BuildOptions { emit, ..base }.validate().unwrap();
    }
    for target in [Target::Wasm32, Target::Wasm64] {
        reject(
            BuildOptions {
                target,
                emit: Emit::Wasm,
                ..base
            },
            "--allocator small requires a native target",
        );
    }
    reject(
        BuildOptions {
            emit: Emit::Wgsl,
            ..base
        },
        "--allocator small requires executable, object, shared library, LLVM IR, or header output",
    );
    reject(
        BuildOptions {
            trap_return: true,
            ..base
        },
        "--trap-mode return keeps its own tracked allocator",
    );
    reject(
        BuildOptions {
            freestanding: true,
            ..base
        },
        "--freestanding requires --allocator host",
    );
    // The library API refuses a WebAssembly module as well.
    let error = llvm::emit_with_options(&fixture(), options(true, Allocator::Small)).unwrap_err();
    assert_eq!(error.code, "E2000");
    assert!(
        error
            .message
            .contains("the small allocator is for native targets")
    );
}

#[test]
fn freestanding_needs_a_host_allocator_and_native_library_output() {
    let reject = |options: BuildOptions, message: &str| {
        let error = options.validate().unwrap_err();
        assert_eq!(error.code, "E2000");
        assert!(error.message.contains(message), "{}", error.message);
    };
    let freestanding = BuildOptions {
        emit: Emit::Object,
        allocator: Allocator::Host,
        freestanding: true,
        ..BuildOptions::default()
    };
    for emit in [Emit::Object, Emit::Llvm, Emit::Header] {
        BuildOptions {
            emit,
            ..freestanding
        }
        .validate()
        .unwrap();
    }
    reject(
        BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            ..freestanding
        },
        "--freestanding requires a native target",
    );
    reject(
        BuildOptions {
            emit: Emit::Executable,
            ..freestanding
        },
        "requires object, LLVM IR, header, or WebAssembly output",
    );
    reject(
        BuildOptions {
            allocator: Allocator::System,
            ..freestanding
        },
        "--freestanding requires --allocator host",
    );
    reject(
        BuildOptions {
            trap_info: true,
            ..freestanding
        },
        "--freestanding cannot be combined with --trap-info or --debug-output",
    );
    reject(
        BuildOptions {
            debug_output: true,
            ..freestanding
        },
        "--freestanding cannot be combined with --trap-info or --debug-output",
    );
}

#[test]
fn pm29_small_allocator_alloc_family_and_stack_buffer_promotion() {
    use std::process::Command;
    use tsuzuri::driver::OptLevel;

    // 1. Phase 3: `@tz.alloc` and `@tz.free` in `heap-small-native.ll` use `"alloc-family"="tsuzuri_small"`
    //    matching `@tsuzuri_small_alloc`/`@tsuzuri_small_free` and keep `@llvm.trap()` OOM traps without `willreturn`.
    let small = emit(&fixture(), false, Allocator::Small);
    assert!(small.contains(
        "define internal noalias ptr @tz.alloc(i64 %size) nounwind allockind(\"alloc,uninitialized\") allocsize(0) \"alloc-family\"=\"tsuzuri_small\" {"
    ));
    assert!(small.contains(
        "define internal void @tz.free(ptr allocptr %pointer) nounwind allockind(\"free\") \"alloc-family\"=\"tsuzuri_small\" {"
    ));
    assert!(!small.contains("\"alloc-family\"=\"tz.small\""));
    let alloc_start = small
        .find("define internal noalias ptr @tz.alloc(")
        .unwrap();
    let alloc_end = alloc_start + small[alloc_start..].find("\n}\n").unwrap();
    let alloc_body = &small[alloc_start..alloc_end];
    assert!(alloc_body.contains("call void @llvm.trap()"));
    assert!(!alloc_body.contains("willreturn"));

    // 2. Phase 2: non-escaping constant small buffers (<= 256 B) in a 100k-iteration loop promote
    //    to a single entry-block `alloca` with `llvm.lifetime.start`/`end` and zero `@tz.alloc`,
    //    while escaping, > 256 B, and loop-growing `Vec`s stay heap-allocated.
    let source = "
const BUF_LEN: i64 = 8

export def loop_stack_buffers :: i64 -> i64 = \\iters ->
    let mut total = 0
    for i in 0 ..< iters do
        let mut v: Vec<i64> = Vec.with_cap 4
        Vec.push_mut (i & 7) (ref mut v)
        Vec.push_mut ((i + 1) & 7) (ref mut v)
        let mut a = Array.zero_create BUF_LEN
        Array.write 0 (i & 3) (ref mut a)
        let w = Vec.of_array (Array.zero_create 4)
        total = total + v[0] + v[1] + a[0] + w[0]
    total

export def loop_drop_vec :: i64 -> i64 = \\iters ->
    let mut total = 0
    for i in 0 ..< iters do
        let mut vs: Vec<string> = Vec.with_cap 2
        Vec.push_mut (\"a\" + \"b\") (ref mut vs)
        total = total + vs[0].length
    total

def escaping_vec :: i64 -> Vec<i64> = \\x ->
    let mut v: Vec<i64> = Vec.with_cap 4
    Vec.push_mut x (ref mut v)
    v

export def oversize_vec :: i64 -> i64 = \\x ->
    let mut v: Vec<i64> = Vec.with_cap 64
    Vec.push_mut x (ref mut v)
    v[0]

export def loop_growing_vec :: i64 -> i64 = \\n ->
    let mut v: Vec<i64> = Vec.with_cap 4
    for i in 0 ..< n do
        Vec.push_mut i (ref mut v)
    Vec.len (ref v)
";
    let module = tsuzuri::analyze(source).unwrap();
    let fn_body = |ir: &str, name: &str| -> String {
        let start = ir
            .find(&format!("@tz.fn.Main.{name}("))
            .unwrap_or_else(|| panic!("missing {name}"));
        let end = start + ir[start..].find("\n}\n").unwrap();
        ir[start..end].to_owned()
    };
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, Entry::Library, wasm).unwrap();
        let promoted = fn_body(&ir, "loop_stack_buffers");
        assert!(!promoted.contains("@tz.alloc"), "wasm={wasm}:\n{promoted}");
        assert!(
            !promoted.contains("Vec.with_cap"),
            "wasm={wasm}:\n{promoted}"
        );
        assert!(
            !promoted.contains("Vec.of_array"),
            "wasm={wasm}:\n{promoted}"
        );
        assert!(
            promoted.contains("alloca [4 x i64], align 16"),
            "wasm={wasm}:\n{promoted}"
        );
        assert!(
            promoted.contains("alloca [8 x i64], align 16"),
            "wasm={wasm}:\n{promoted}"
        );
        assert!(
            promoted.contains("@llvm.lifetime.start.p0"),
            "wasm={wasm}:\n{promoted}"
        );
        assert!(
            promoted.contains("@llvm.lifetime.end.p0"),
            "wasm={wasm}:\n{promoted}"
        );
        // Every `alloca` must sit in the entry block (never inside the loop body).
        let after_entry = promoted
            .split_once("\n  br ")
            .map(|(_, rest)| rest)
            .unwrap_or("");
        assert!(
            !after_entry.contains(" = alloca "),
            "alloca inside loop body (wasm={wasm}):\n{promoted}"
        );

        // Escaping, > 256 B, and loop-growing `Vec`s stay on the heap.
        for heap_fn in ["escaping_vec", "oversize_vec", "loop_growing_vec"] {
            let body = fn_body(&ir, heap_fn);
            assert!(
                body.contains("Vec.with_cap"),
                "{heap_fn} should stay heap-allocated (wasm={wasm}):\n{body}"
            );
        }
    }

    // 3. Execute 100,000 iterations on Native & Wasm32 at `-O0` and `-O3` to verify O(1) stack
    //    safety and exact results (including element `Drop` for `Vec<string>`).
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("pm29-buf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Main.tz"),
        format!(
            "{source}\n$\"{{loop_stack_buffers 100000}} {{loop_drop_vec 1000}} {{oversize_vec 9}} {{loop_growing_vec 10}}\"\n"
        ),
    )
    .unwrap();
    // For i in 0..100000:
    //   avg((i & 7) + ((i + 1) & 7)) = 7.0 -> 700000
    //   avg(i & 3) = 1.5 -> 150000
    //   total = 850000; loop_drop_vec 1000 = 2000; oversize_vec 9 = 9; loop_growing_vec 10 = 10
    let expected = "850000 2000 9 10";
    let project = Project::load(&dir.join("Main.tz")).unwrap();
    let checked = project.analyze().unwrap();
    for opt in [OptLevel::O0, OptLevel::O3] {
        let exe = dir.join(format!("buf-{opt:?}"));
        let opts = BuildOptions {
            target: Target::Native,
            emit: Emit::Executable,
            optimization: opt,
            ..BuildOptions::default()
        };
        tsuzuri::driver::build(&checked, &project, &exe, opts).unwrap();
        let out = Command::new(&exe).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), expected);

        let wasm_out = dir.join(format!("buf-{opt:?}.wasm"));
        let wasm_opts = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            optimization: opt,
            ..BuildOptions::default()
        };
        tsuzuri::driver::build(&checked, &project, &wasm_out, wasm_opts).unwrap();
        let script = format!(
            "const fs=require('fs'); WebAssembly.instantiate(fs.readFileSync({:?})).then(({{instance}})=>{{ const e=instance.exports; console.log([e.tz_loop_stack_buffers(100000n), e.tz_loop_drop_vec(1000n), e.tz_oversize_vec(9n), e.tz_loop_growing_vec(10n)].map(String).join(' ')); }});",
            wasm_out
        );
        let node = Command::new("node").args(["-e", &script]).output().unwrap();
        assert!(node.status.success(), "{node:?}");
        assert_eq!(String::from_utf8_lossy(&node.stdout).trim(), expected);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
