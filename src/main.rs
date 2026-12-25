use std::collections::BTreeSet;
use std::env;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tsuzuri::check::contracts::ContractMode;
use tsuzuri::diagnostic::{Diagnostic, DiagnosticKind, Span, json_string};
use tsuzuri::driver::{
    self, Backend, BuildOptions, Cpu, Emit, OptLevel, Project, Target, TargetProfile, Triple,
    WasmHost,
};
use tsuzuri::llvm::Allocator;
use tsuzuri::server;

#[path = "main_find.rs"]
mod find_command;
#[path = "main_kg.rs"]
mod kg_command;

/// `eprintln!` to `err`. A failed write panics with the message that `eprintln!` has.
macro_rules! errln {
    ($err:expr) => {
        if let Err(error) = writeln!($err) {
            panic!("failed printing to stderr: {error}");
        }
    };
    ($err:expr, $($arg:tt)*) => {
        if let Err(error) = writeln!($err, $($arg)*) {
            panic!("failed printing to stderr: {error}");
        }
    };
}

/// The exit codes of the commands that `cli` runs. `ExitCode` cannot be read back, and the build
/// server hands the number to its client.
const EXIT_SUCCESS: u8 = 0;
const EXIT_FAILURE: u8 = 1;
const EXIT_USAGE: u8 = 2;

const HELP: &str = "\
Tsuzuri - a statically typed language with ownership, powered by LLVM

Usage:
    tsuzuri lsp
    tsuzuri mcp [--root DIR] [--kg-dir DIR]
  tsuzuri check source.tz|source.tt|source.tc|directory|package.tzlib [--json] [--report parallel|specialization]
                             [--target native|wasm32|wasm64|TRIPLE]
    tsuzuri doc source.tz|source.tt|source.tc|directory|package.tzlib -o outdir [--target native|wasm32|wasm64|TRIPLE] [--json]
    tsuzuri fmt [--check] source.tz|source.tt|source.tc|directory [--json]
    tsuzuri test source.tz|directory [--list] [--filter TEXT] [--index N] [--json] [-O0|-O1|-O2|-O3]
                             [--target native|wasm32|wasm64|TRIPLE] [--wasm-max-memory SIZE] [--wasm-stack-size SIZE]
                             [--coverage PATH] [--seed N] [--affected BASE]
    tsuzuri test source.tz|directory --index N -g -o PATH [-O0|-O1|-O2|-O3] [--seed N] [--json]
                             Build test N alone with debug information as PATH without running it;
                             a debugger starts PATH with the printed argument 0
    tsuzuri bench source.tz|directory [--list] [--filter TEXT] [--index N] [--json] [--samples N] [--allocs]
                              [-O0|-O1|-O2|-O3] [--target native|TRIPLE]
    tsuzuri watch check|build|test source.tz|directory [options of that command]
                             Run it again each time a source or manifest that it reads changes
    tsuzuri serve directory [--idle-timeout SECONDS]
    tsuzuri serve --status directory | --stop directory
                             A build server (Unix) that runs check and build for that project
  tsuzuri [build] source.tz|source.tt|source.tc|directory [options]
  tsuzuri run Main.tz|directory [-O0|-O1|-O2|-O3|-Os|-Oz] [--target native|TRIPLE] [--cpu generic|native]
                    [--profile-generate DIR|--profile-use PATH] [--emit-relocs] [--bolt-use PATH] [--json]
  tsuzuri repl [-O0|-O1|-O2|-O3] [--cpu generic|native] [--no-cache] [--timeout SECONDS]
  tsuzuri script [-O0|-O1|-O2|-O3] [--cpu generic|native] [--no-cache] [--json] FILE [arguments...]
  tsuzuri new directory [--namespace NAME] [--no-agent-files]
  tsuzuri fetch directory|package.tzlib [--json]
  tsuzuri publish directory --git URL --rev COMMIT [--json]
  tsuzuri publish directory|package.tzlib --tzlib-url URL [--tzlib FILE] [--json]
  tsuzuri api-diff old new [--target native|wasm32|wasm64|TRIPLE] [--effective] [--json]
  tsuzuri find [--project DIR] [--module NAME] [--limit N] [--json] QUERY
  tsuzuri find [--project DIR] [--module NAME] [--limit N] [--json] [--result TYPE] [--takes TYPE]...
                             Search std and, with --project, the project's declarations by type
  tsuzuri audit [PATH] [--json] [--deny-warnings] [--target native|wasm32|wasm64|TRIPLE]
                             Report the capabilities and extern functions of each package
  tsuzuri notarize Name.app --keychain-profile NAME
                             Notarize a bundle signed with a Developer ID and staple the ticket (macOS)
  tsuzuri prove [source.tz|directory] [--function NAME]... [--prove-timeout SECONDS] [--json]
                             Prove the contract lines with an SMT solver (z3 or cvc5, TSUZURI_SMT)
  tsuzuri kg build [PATH] [--kg-dir DIR] [--force] [--json] | kg build --std [--force] [--json]
  tsuzuri kg verify [PATH] [--kg-dir DIR] [--json]
  tsuzuri kg clean [PATH] [--kg-dir DIR] | kg clean --std
  tsuzuri kg export [PATH] [--kg-dir DIR] (--nodes | --edges | --facts) [--no-refresh]
  tsuzuri kg brief [ID | --project | --module M] [query options]
  tsuzuri kg show|tests-for ID [query options] | kg uses TYPE [query options]
  tsuzuri kg callers|callees ID [--depth N] [query options]
  tsuzuri kg search TEXT [--std] [query options]
  tsuzuri kg find TYPE | --result TYPE [--takes TYPE]... [--module M] [--limit N] [query options]
  tsuzuri kg path FROM TO [--rel R[,R...]] [--depth N] [query options]
                             query options: [--budget N] [--path PATH] [--kg-dir DIR] [--no-refresh] [--json]
  tsuzuri kg impact (--git REV | --from PATH [--to PATH]) [--path PATH] [--kg-dir DIR] [--no-refresh] [--json]
  tsuzuri kg diagram module|types|calls|ownership|concurrency|layout|transitions [ID] [--format mermaid|dot]
                             [--max-nodes N] [--depth N] [--path PATH] [--kg-dir DIR] [--no-refresh] [--json]
  tsuzuri guide [--level 0|1] [--topic NAME] [--list] [--json]
  tsuzuri guide std [MODULE] [--json]
  tsuzuri guide --agents [DIR] | --llms-txt [DIR]
  tsuzuri explain TARGET [--json]
  tsuzuri explain --catalog [--json]
  tsuzuri fix [--applicability certain|likely|maybe] [--dry-run] [--json] source.tz|source.tt|source.tc|directory
  tsuzuri bindgen header.h -o Module.tz [--include-dir DIR]... [--buffer F:P:L]...
                    [--consume F:P]... [--nonnull F:T]... [--json]
  tsuzuri bindgen --winmd FILE --api LIST -o DIR [--json]
  tsuzuri bindgen --objc --framework NAME... --api LIST -o DIR [-F DIR]...
                    [--min-version X.Y] [--json]
  tsuzuri toolchain info

Each source file is one module named after its filename:
  .tz  Code (records, unions, functions, and type class instances)
  .tt  Type class declarations (multiple classes per file)
  .tc  One computation expression builder (its operations and helpers)
All .tz, .tt, and .tc files below the project root are loaded recursively.
Module filenames start with an uppercase ASCII letter. A module's full name is
its namespace and filename joined by '::': 'namespace Sample::Shapes' as a
file's first declaration sets the namespace, and 'using Sample::Features'
lines after it let the file name that namespace's modules without the
namespace. Otherwise the namespace is the package namespace (Tsuzuri.toml
namespace, else the package or folder name) followed by subdirectories
(Geometry/Point.tz becomes App::Geometry::Point). Members follow a module with
'.', as in Sample::Shapes::Circle.area.
`tsuzuri test --coverage PATH` writes the line and function coverage of the passing
tests as an lcov file (native only) and prints a summary after the test summary.
`tsuzuri test --seed N` sets the seed of property tests (Gen.for_all); without it they
use the fixed seed 11400714819323198485, so every run tries the same values.
`tsuzuri bench` runs each `bench \"name\" = body` declaration (body: i64 -> i64, iterations to
nanoseconds; see Bench.with_input and Bench.of) in its own native process, one at a time: it
doubles the iterations until a sample takes 10 ms, discards one warm-up sample, and prints the
median, minimum, and maximum time per iteration of --samples samples (default 11, at most 1000)
at -O3 by default. It has no pass or fail threshold.
`tsuzuri watch check|build|test PATH [options]` runs that command, then again each time a source
or manifest that it reads changes: it polls every 100 ms, and a save that leaves the text as it
was does not count. After each run it writes `watch: run N finished with exit code C` (with --json,
the object {\"type\":\"watch\",\"run\":N,\"exit\":C}) to standard error. It runs in this process and
ends only when it is stopped, for example with Ctrl-C. A directory named watch is built with
`tsuzuri build watch`.
`tsuzuri serve DIR` (macOS and Linux) is a build server for the project at DIR, in the foreground:
`tsuzuri check` and `tsuzuri build` of that project, started with the same compiler, working
directory, and environment variables that the compiler and its tools read (PATH, TSUZURI_*, the
SDK and locale variables, ...), ask it to run the command and print what it printed, and run the
command themselves, without a word, when no server is there or it refuses; --no-server skips the
asking. It keeps what it read between commands, and stops after --idle-timeout seconds (1 to
86400, default 1800) without a request, with `tsuzuri serve --stop DIR`, or when the compiler file
is replaced. `tsuzuri serve --status DIR` prints its counters. The sockets are in
TSUZURI_SERVER_DIR (an absolute path; empty turns servers off), by default the user's cache
(macOS) or runtime (Linux) directory, which only its owner can enter. A directory named serve is
built with `tsuzuri build serve`.
`tsuzuri mcp` is a Model Context Protocol server on standard input and output for AI agents: read-only
tools that type-check the project (tz_check), read the guide, explain diagnostics, query the knowledge
graph, search by type, compare versions, plan fixes, and draw diagrams. It never writes a file.
`tsuzuri new` creates Tsuzuri.toml, Main.tz, .gitignore, and for AI agents AGENTS.md and llms.txt
in an empty folder; --no-agent-files leaves out the last two.
`tsuzuri check`, and `-O0` `build`, `run`, and `test`, of a project (a root with Tsuzuri.toml or
Main.tz) write its knowledge graph to target/tz/kg: the declarations as nodes (nodes.jsonl), their
relations as edges (edges.jsonl), facts and layouts per module, diagnostics, and short English brief
cards. Optimized builds (-O1..-O3, -Os, -Oz) skip it by default. Sources that did not change are not
written again. --kg or TSUZURI_KG=1 writes it for optimized builds and loose files too, --no-kg or
TSUZURI_KG=0 does not write it, and --kg-dir DIR or TSUZURI_KG_DIR moves it;
a failure to write is one warning and changes neither the diagnostics nor the exit code.
`tsuzuri kg build|verify|clean|export` builds, checks, removes, and prints the graph; --std builds
the standard library's graph in the compiler's cache. `kg brief`, `show`, `callers`, `callees`,
`uses`, `tests-for`, `search`, `find` (by type), and `path` (a shortest chain of edges) answer from
the graph within --budget characters, rebuilding it first unless --no-refresh. `kg impact` lists
the changes between two graphs (--git REV: that commit of this project) and the tests that reach
them; `tsuzuri test --affected BASE` (a path, a graph directory, or a git revision) runs only those.
`kg diagram` draws the modules, types, calls, ownership, concurrency, layout, or transitions as
Mermaid, DOT, or Markdown; the graph keeps the modules, types, and concurrency diagrams in views/.
`tsuzuri guide` prints a short English guide to the language for AI agents (level 0, about 6 KB);
--level 1 prints the full guide, --topic NAME one chapter (--list names them), `guide std [MODULE]`
the std index. --agents and --llms-txt print the AGENTS.md and llms.txt of the project in DIR.
`tsuzuri fetch` downloads the git dependencies of Tsuzuri.toml
({ git = \"https://...\", rev = \"<40-hex commit>\" }) and the registry dependencies
({ version = \"1.2.3\" }, the minimal versions that satisfy every requirement in the
[registry] index) with git 2.32 or later into the package store (packages/ in the
build cache) and records them in Tsuzuri.lock. A .tzlib dependency
({ tzlib = \"https://.../name.tzlib\", sha256 = \"<64-hex content hash>\" }) and a registry
version that is published as a .tzlib are one file: a file:/// url is read, an https:// url is
downloaded with curl (TSUZURI_CURL names the program; on Windows the curl.exe of System32
comes before PATH), and the file is unpacked into the store only when it is a valid .tzlib
with that content hash. Other commands never run git or curl or use the network; they read
Tsuzuri.lock and the store. `tsuzuri publish` checks a package and prints the registry index
entry of its commit (--git and --rev), or with --tzlib-url URL the entry of its .tzlib at
that url, for a package directory (--tzlib FILE checks that FILE was built from it) or for
the .tzlib itself. It changes no registry and downloads no .tzlib.
`tsuzuri api-diff old new` lists, one line per change, how the public API of the package or
project in `new` differs from `old` (each a directory, a file in the root directory, or a .tzlib): a
removed or changed declaration, a record field or union case that was added, and a class method
added without a default are `breaking`; an added declaration, a documentation change and a new
`@deprecated` tag are `non-breaking`. When either version uses target-conditional `[sources]` or
`@cfg`, all supported targets are compared by default (grouping identical APIs) and subset-only
changes carry target labels (such as `[windows]`; JSON adds \"targets\"); pass --target to compare
one target. It reads the declarations as `tsuzuri doc` shows them,
runs no type check, and loads no git or registry dependency by default. --effective loads the
locked dependencies, fully checks both versions, and compares resolved aliases, argument modes,
callable purity and region contracts; an analysis error never falls back to syntax comparison.
Exit status 1 means a breaking change or an analysis error; with --json each change and the
final summary is one JSON object per line.
`tsuzuri audit [PATH]` checks the project like `check` and reports, per package, the capabilities
(env ffi fs gpu net process random stdio time) that its code uses through std and extern
functions, what the manifests' [capabilities] allow, and whether each extern function is marked
'@trusted'. E1036 (a denied use) and W1010 (an unmarked extern function) go to standard error.
Exit status 1 means a denied use, a W1010 under --deny-warnings, or a project that does not
compile; with --json the report is JSON Lines (tz-audit/1). The check is static and is not a
run-time sandbox: a package allowed ffi can call any C code. The extern declarations that
[sources] or @cfg leave out for --target are read from their syntax and reported as used.
`tsuzuri notarize Name.app --keychain-profile NAME` (macOS) sends a bundle that `build --emit app`
signed with a Developer ID (Tsuzuri.toml [macos] sign_identity, hardened_runtime = true and
timestamp = true) to Apple's notary service with `xcrun notarytool submit` and waits for the result,
then staples the ticket with `xcrun stapler staple` and checks it with `stapler validate`. It checks the signature
with codesign first and uploads nothing when the bundle is not ready. It takes no secret: NAME is a
keychain profile that `xcrun notarytool store-credentials` made once. It does not build the bundle.
`tsuzuri fix PATH` applies the fixes that diagnostics carry: `certain` ones by default, and `likely`
ones too with --applicability likely. It checks the project again after each round and writes nothing
when the fixes would add a diagnostic; --dry-run prints the unified diff instead of writing.
`tsuzuri bindgen` writes extern declarations, constants (also from integer #defines),
records, opaque extern types, and type aliases for the C header's own declarations
whose ABI matches exactly (64-bit Linux and macOS, with TSUZURI_CLANG); it reports each
other declaration as W2002 and a '// skipped' line. --buffer FUNC:PTR:LEN makes a
pointer and the length after it one 'ref [T]' parameter; --consume FUNC:PARAM moves an
opaque handle into the call instead of borrowing it; --nonnull FUNC:TARGET marks a
parameter or 'return' non-null instead of Maybe. With --winmd FILE --api LIST -o DIR,
bindgen reads Win32 ECMA-335 metadata directly without Clang and emits one module per
namespace for the listed APIs and their type closure. With --objc --framework NAME --api LIST
-o DIR, bindgen reads the macOS SDK's framework headers with Clang (macOS only) and emits one
module per framework of extern class, category, and protocol declarations, C functions, data
symbols, constants, and C-layout records for the listed APIs and their closure.
`tsuzuri repl` reads declarations, top-level lets, and expressions from stdin one at a
time and prints each new let's type and each expression's type and value. Every input
is checked and run as a new program after the accepted ones (default -O0; --timeout 10
seconds per run, 0 for none). Its commands are :type, :load, :list, :reset, and :quit.
`tsuzuri script` runs one file of any name as the Main.tz of a project without other
files or dependencies, like `tsuzuri run`, and passes the arguments after the file to
'def main :: Array<string> -> i32'. A '#!' line at the start of any source file is a
comment, so a file that starts with '#!/usr/bin/env -S tsuzuri script' can run itself.
File inputs use their parent as the root; directory inputs use that directory.
Applications start in Main.tz; a directory selects it.
Other source inputs can be checked or built as libraries.

Build options:
  -o, --output PATH       Output path (defaults to the input with a new extension)
  --target native|wasm32|wasm64|TRIPLE
                         Target (default: native; wasm64 uses 64-bit memory). A TRIPLE, listed at the
                         end of this help, builds native code for that machine; its C headers, C
                         library, and linker come from the bundled toolchain or TSUZURI_SYSROOT.
                         `check` and `audit` take it too and build nothing: the [sources] of
                         each Tsuzuri.toml give the directories of that target
    --wasm-feature <name>   Opt in to simd128 (WASM build), threads (wasm32 build), jspi
                            (WASM build; the module waits through JavaScript Promise
                            Integration, and its exports return promises), webgpu (wasm32 build; Gpu.request Gpu.WebGpu and
                            the kernels on that device call the JSPI imports tsuzuri_gpu.open
                            and tsuzuri_gpu.run, which src/runtime/webgpu.mjs implements),
                            net (wasm32 build with jspi; the Net sockets become imports that
                            the generated JavaScript bindings implement on Node.js), or
                            tail-call (wasm32 or wasm64 object, LLVM IR, or WASM output; the
                            guaranteed tail calls become return_call, which Node.js 20 and
                            current browsers run, so a mutual recursion keeps a flat stack)
    --wasm-host wasi        Lower the standard IO and the File, Dir, Env, Time, Random, and
                            Process APIs to WASI preview1 (wasm32 object or WASM output;
                            the default wasm32 output rejects those APIs)
    --wasm-max-memory SIZE  WASM linear memory limit (WASM build/test; default 16MiB,
                            at most 4GiB-64KiB on wasm32 and 16GiB on wasm64)
    --wasm-stack-size SIZE  WASM main stack size (WASM output/test; default 1MiB)
                            Tsuzuri.toml [wasm] max-memory/stack-size set project defaults
    --emit KIND            exe, object, llvm, header, wasm, wgsl, wgsl-relaxed, spirv,
                         spirv-relaxed, shared, bitcode, bindings-js, bindings-cs, bindings-py,
                         bindings-cpp, bindings-swift, app, or tzlib
                         Default: exe for native, wasm for wasm32 and wasm64
                         wgsl writes the strict WebGPU compute shader of the one exported kernel
                         (i32 or i32u lanes); wgsl-relaxed also allows f32 lanes and values,
                         whose results follow WGSL's floating-point rules (Gpu.map_relaxed)
                         spirv writes the strict Vulkan compute module (SPIR-V binary) of the one
                         exported kernel (32- and 64-bit integer lanes, and f32 lanes whose
                         device must report the strict float controls); spirv-relaxed also
                         allows f32 division and follows the device's floating-point rules
                         shared links a native .dylib or .so that exports the C ABI
                         bitcode writes one ThinLTO LLVM bitcode file of the program and the
                         runtime it needs, for a host that links with -flto=thin and the same
                         Clang (native, where llvm-link is needed when the program uses the C
                         runtime, or --target wasm32, which links with wasm-ld)
                         bindings-js (with --target wasm32) writes a JavaScript module
                         NAME.mjs and its TypeScript declarations NAME.d.mts
                         bindings-cs, bindings-py, bindings-cpp, and bindings-swift write C#, Python
                         ctypes, C++20, and Swift bindings of the shared library NAME
                         app (on macOS) writes the application bundle NAME.app around the
                         executable NAME: Info.plist from Tsuzuri.toml [macos] (bundle_id is
                         required), its icon, resources and embedded libraries, signed ad hoc
                         or as [macos] sign_identity, entitlements, hardened_runtime and timestamp say;
                         -g writes NAME.app.dSYM
                         tzlib checks the package of a directory with Tsuzuri.toml (Main.tz is not
                         needed) and writes it as one file, NAME.tzlib by default: the manifest and
                         the .tz, .tt, and .tc sources with LF line endings, the same bytes on every
                         host, without its dependencies. Another package names the file with
                         path = \"vendor/NAME.tzlib\" in [dependencies]; check, doc, api-diff, and
                         audit also take a .tzlib as their input. It takes no target, optimization,
                         or other code generation option
  -O0, -O1, -O2, -O3    LLVM optimization level (default: -O3; no fast-math)
  -Os, -Oz               Optimize for size (LLVM -Os or -Oz) with build and run; test and bench
                         take -O0 to -O3. Language semantics, traps, and debug information do
                         not change; the code is usually slower than at -O3
  --backend llvm|fast    Code generator of build, run, and test (default: llvm; eligible -O0
                         builds try fast automatically and fall back to llvm). fast translates
                         the -O0 IR in the compiler itself instead of running Clang on it, for a
                         quicker edit-build-run loop; the code runs like -O0 code. It takes -O0
                         (its default, and test's) and two targets: native with --emit exe|object
                         (--trap-info, --strip, -g for function and line information, not
                         variables, --allocator, --freestanding, --trap-mode return), and wasm32
                         with --emit wasm|object (--trap-info, --allocator, --wasm-max-memory,
                         --wasm-stack-size). Stay with llvm: --cpu native, --profile-generate,
                         --profile-use, --emit-relocs, --bolt-use, wasm64, other targets and
                         --emit kinds, and for wasm32
                         --wasm-feature, --wasm-host, --wasm-opt, and -g; test runs the native
                         target only. Included in standard builds on macOS, Linux, and Windows
                         (AArch64 and x86-64; -g stays with llvm on Windows)
  --lto full|thin        Link-time optimization mode for optimized (-O1..-O3, -Os, -Oz) native
                         executables and wasm32 modules in build and run (default: adaptive thin
                         on large -O2/-O3 builds where supported, else full). full optimizes the
                         whole program as one LLVM module; thin splits the IR into up to 64
                         deterministic bitcode units compiled in parallel and links with parallel
                         ThinLTO and <cache>/thinlto/ for fast large release rebuilds (also
                         supports --profile-generate and --profile-use)
  --cpu generic|native   CPU tuning for native build/run (default: generic)
                         native uses this machine's ISA; not portable to older CPUs
  --link PATH            Link a host object or static library into a native executable
  -l NAME                Link a system library by name, such as -l sqlite3
  -L DIR                 Search DIR for system libraries
  --framework NAME       Link a macOS framework by name, such as --framework AppKit
  -F DIR                 Search DIR for macOS frameworks
  --rpath PATH           Add a macOS runtime search path (LC_RPATH)
                         These repeat and apply to build, run, and test of native
                         executables; Tsuzuri.toml [native] settings come first
  --json                 Emit machine-readable diagnostics on stderr
    --no-cache             Disable cache reads and writes: artifacts and parsed sources for
                           build/run/script, artifacts for repl
    --no-server            Run check or build in this process even where tsuzuri serve runs
                           for the project
    -g, --debug-info        Emit source-level DWARF debug information (Windows links with the
                            MSVC linker also emit CodeView and write OUTPUT.pdb with natvis views)
    --debug-map            With -g for a macOS executable (build) or test runner (test --index N -g -o):
                         build from codegen units and leave the DWARF in their objects, which the
                         build cache keeps and the debug map of the executable names, so that
                         dsymutil does not run and no OUTPUT.dwarf is written. A build that cannot
                         keep every object there (above -O0, --no-cache, link inputs, a build that is
                         not cut into units) writes OUTPUT.dwarf as it does without the option
    --deny-warnings        Fail check/build/run before code generation on warnings
    --warn implicit-copy   Report W1006 at implicit copies of arrays and lists
    --warn untrusted-extern
                         Report W1010 at extern functions that are used but not marked '@trusted'
    --warn unwrap          Report W1011 at Maybe.get, Result.get, and Result.err in root code
    --report parallel|specialization
                         check only: print a report on stdout after a successful check.
                         parallel: Array calls that Parallel can replace and whether Parallel
                         callbacks are pure; specialization: callback specializations refused
                         by the per-function or program budget
    --contracts off|check|test|prove
                         How build, run, test, and check use @requires and @ensures lines: off emits
                         no checks (build default), check traps when one is false (run and test
                         default), test also generates property tests (test only), prove proves
                         them first with an SMT solver and then goes on as check
    --prove-timeout SECONDS
                         With --contracts prove or the prove command: the solver time per
                         question (1 to 3600, default 10)
    --function NAME        With --contracts prove or the prove command: prove only Module.name (repeatable)
    --debug-output         Enable WASM Debug output imports (native always writes)
    --trap-info            Report trap locations and emit an output.trap.json table
                                                 Enabled by default for run; disabled by default for build
    --trap-mode return     Native object, llvm or header output: each export also comes as
                         tsuzuri_try_<name>, which returns a status and a trap record instead
                         of ending the process (implies --trap-info for object and llvm)
    --allocator system|host|counting|small
                         Heap of native or WASM output (default: small for standalone native
                         executables without Domain; system for objects, shared libraries, LLVM IR,
                         headers, bindings, WASM, --trap-mode return, and Domain programs; counting
                         also with run and test).
                         host calls tsuzuri_host_alloc/free/realloc, which the host defines
                         (WASM imports them from tsuzuri_heap); counting adds the counts that
                         tsuzuri_alloc_stats reports; small serves blocks of up to 512 bytes
                         from per-thread size classes (native 64-bit targets, also executables
                         and shared libraries; not WASM, --freestanding, or --trap-mode return)
    --freestanding         Native object, llvm, or header output that needs no C library;
                         requires --allocator host and rejects IO, OS APIs, Net sockets, tzroutines, and Debug
    --strip                Link a native executable without its local symbols (build only; not with -g;
                         a Windows link is left as it is)
    --subsystem console|windows
                         Windows PE subsystem of a native executable (build or run; default: console;
                         Tsuzuri.toml [windows] subsystem sets the project default)
    --cet-compat on|off  Windows x86_64 MSVC CET shadow-stack compatibility (build, run, test, or bench;
                         default: on where supported by the MSVC x86_64 linker, omitted elsewhere)
    --cf-guard off|tables|checks
                         Windows MSVC Control Flow Guard (build, run, test, or bench; default: tables on
                         Windows MSVC executable, shared library, object, and llvm output; checks also
                         guards indirect calls in generated code)
    --wasm-opt             Run Binaryen's wasm-opt -Oz over the linked .wasm (build with --target wasm32
                         only; not with -g or threads). It is never run unless asked: install Binaryen
                         or set TSUZURI_WASM_OPT, or the build fails with E2002
    --profile-generate DIR Native executable or object output, run, and a wasm32 module: instrument the
                         program so that it writes LLVM raw profiles (.profraw) under DIR when it exits
                         normally (a run that traps or is killed writes none). Run it on a typical
                         workload, then build again with --profile-use. An object needs
                         -fprofile-generate at its final link. A wasm32 module has no runtime: its host
                         calls writeProfile(instance) of the app.wasm.profile.mjs that the build writes
                         beside it (Clang 21; no indirect-call profile). The counters are not atomic:
                         code that runs on several threads at once is counted too low
    --profile-use PATH     Native executable or object output, run, and a wasm32 module: optimize with the
                         profile PATH, an indexed .profdata file or a directory of .profraw files that
                         llvm-profdata merges. Build both times with the same Clang and options (both
                         --lto full and --lto thin are supported); a profile that no longer matches is
                         one W2001 warning. Both profile options need a system LLVM Clang in
                         TSUZURI_CLANG (including Windows MSVC with clang_rt.profile and
                         llvm-profdata), not the bundled launcher; they are not available for Windows
                         MinGW, another machine's --target, wasm64, or another --emit kind such as
                         bitcode, llvm, or shared
    --emit-relocs          Linux ELF native executable output (build or run): pass -Wl,--emit-relocs to
                         the linker so post-link optimizers (perf2bolt / llvm-bolt) can rewrite the
                         binary. Non-Linux targets, WASM, non-executable --emit kinds, and --backend
                         fast are E2000
    --bolt-use PATH        Linux ELF native executable output (build or run): link with -Wl,--emit-relocs
                         and run LLVM BOLT (TSUZURI_LLVM_BOLT or llvm-bolt) with profile PATH (.fdata)
                         using -reorder-blocks=ext-tsp -reorder-functions=cdsort -split-functions
                         -split-all-cold -icf=1 to optimize the binary atomically (adds
                         -update-debug-sections with -g). Combines with --profile-use and --lto thin.
                         Non-Linux targets, WASM, non-executable --emit kinds, and --backend fast are
                         E2000; missing or failing llvm-bolt is E2002
  --                     Treat remaining arguments as paths
  -h, --help             Show this help
  --version              Show the compiler version

Threads:
  TSUZURI_THREADS        Threads that the compiler itself uses (1-32; default: the available
                         cores, at most 8). 1 runs the analysis on one thread. The output does
                         not depend on it, and it does not affect the programs that are built.

Toolchain:
  TSUZURI_CLANG          Clang executable (default: clang; LLVM 17+)
  TSUZURI_WASM_LD        WebAssembly linker (default: wasm-ld)
  TSUZURI_LLVM_LINK      LLVM IR linker for macOS debug objects and --emit bitcode with the
                         C runtime (default: llvm-link; --emit bitcode also tries the directory of Clang)
  TSUZURI_DSYMUTIL       macOS debug symbol linker (default: dsymutil)
  TSUZURI_CODESIGN       codesign that signs --emit app bundles and that notarize checks them with
                         (default: codesign)
  TSUZURI_WASM_OPT       Binaryen optimizer that --wasm-opt runs (default: wasm-opt). Setting it alone
                         does not run anything
  Each tool comes from its variable, then a distribution's bin/, then PATH.
  TSUZURI_NOTARYTOOL     notarytool that notarize runs (default: xcrun notarytool; there is none on PATH)
  TSUZURI_LLVM_PROFDATA  llvm-profdata that --profile-use runs to merge a directory of .profraw files
                         (default: the one beside Clang or in Clang's toolchain; PATH is not searched)
  TSUZURI_LLVM_BOLT      llvm-bolt that --bolt-use runs to optimize Linux ELF executables (default:
                         beside Clang, in Clang's toolchain, then PATH). Setting it alone runs nothing
  TSUZURI_RC             Windows resource compiler for [windows] .rc files (default: zig rc of the
                         bundled toolchain, llvm-rc beside Clang or on PATH, then rc.exe on PATH)
  TSUZURI_LINKER         Linker of a native executable or shared library: 'lld' makes Clang link with
                         LLD (-fuse-ld=lld; needs ld.lld or ld64.lld; the bundled Clang ignores it and
                         uses its own linker: bundled LLD on macOS Mach-O and Windows ARM64, Zig elsewhere);
                         'default' or unset leaves it to Clang. Windows targets reject 'lld'.
  TSUZURI_SYSROOT        Sysroot of a TRIPLE target (its C headers and libraries): Clang gets
                         --sysroot, or -isysroot for Apple targets. A build for the machine
                         itself or for WebAssembly does not read it.
  TSUZURI_RUNNER         Command that runs the executables of a TRIPLE target this machine
                         cannot run, for run and test, such as 'qemu-aarch64 -L /usr/aarch64-linux-gnu'.
                         It is split at white space; nothing is downloaded or installed.

Code generation:
  TSUZURI_RANGE_FLAGS    off, proven, or audit (default: proven). proven writes nsw/nuw on integer
                         + - * and on loop counters that a range proof shows cannot overflow;
                         off writes plain wrapping instructions; audit keeps the wrapping
                         instruction and traps where a proof is wrong, for tests. Any other value
                         is an error.
  TSUZURI_DROP_PLAN      off, static, or audit (default: static). static leaves out the drop and the
                         zero store of a value that has moved whatever path the code took; off
                         writes both for every value; audit writes both and traps where static
                         would lose a value or drop it twice, for tests. Any other value is an
                         error.
  TSUZURI_TAG_FACTS      off, proven, or audit (default: proven). proven emits unreachable for the
                         default of a union switch covering every case and llvm.assume on
                         pattern-matching reads of integer-stored tags; off keeps trapping
                         defaults and emits no facts; audit keeps trapping defaults and traps
                         on out-of-range tags, for tests. Any other value is an error.
  TSUZURI_SIMPLIFY       on or off (default: on). on runs generic typed-AST simplification (known
                         function propagation, lambda/higher-order inlining, capture embedding, and
                         cleanup) at -O1..-O3 when -g, --coverage, and --overflow-report are not
                         active; off skips it. Any other value is an error.

Exports use the tz_ prefix in both C and WebAssembly. Native executables print
the numeric, bool, or UTF-8 string result of Main.tz's top-level code; unit
results do not print anything. 'def main :: unit -> i32' and
'def main :: Array<string> -> i32' print nothing and return the exit code; the
Array<string> form receives the command-line arguments.
Standard input and output and the File, Dir, Env, Time, Random, and Process APIs are
built in on native, and so are the Net sockets on macOS, Linux, and Windows; a GUI belongs to the
host, not the language.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Lsp,
    Check,
    Doc,
    Build,
    Run,
    Fmt,
    Test,
    Bench,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Report {
    Parallel,
    Specialization,
}

impl Report {
    fn name(self) -> &'static str {
        match self {
            Self::Parallel => "parallel",
            Self::Specialization => "specialization",
        }
    }
}

#[derive(Debug)]
struct Arguments {
    action: Action,
    input: PathBuf,
    output: Option<PathBuf>,
    options: BuildOptions,
    links: driver::LinkInputs,
    /// `--profile-generate` or `--profile-use` (PR07, PR19).
    profile: driver::Profile,
    /// `--bolt-use PATH` (PR19 Phase 2).
    bolt_use: driver::BoltProfile,
    json: bool,
    deny_warnings: bool,
    warn_implicit_copy: bool,
    /// E15: report W1010 at the root package's used extern functions without `@trusted`.
    warn_untrusted_extern: bool,
    /// NS05: report W1011 at root-package uses of `Maybe.get`, `Result.get`, and `Result.err`.
    warn_unwrap: bool,
    /// F15 / PR73 `check --report parallel|specialization`: print the report on stdout after check.
    report: Option<Report>,
    format_check: bool,
    test_filter: Option<String>,
    test_list: bool,
    test_indices: Vec<usize>,
    /// `tsuzuri test --coverage PATH`: where the lcov report goes.
    coverage: Option<PathBuf>,
    /// `tsuzuri bench --samples N`.
    bench_samples: Option<usize>,
    /// Report allocation counts from a separate counting runner.
    bench_allocs: bool,
    /// `tsuzuri test --seed N`: the property-test seed.
    test_seed: Option<u64>,
    /// `--contracts off|check|test|prove` (A21); `None` takes the command's default.
    contracts: Option<ContractMode>,
    /// `--prove-timeout` and `--function` of `--contracts prove` (A21 Phase 5).
    prove: tsuzuri::prove::ProveOptions,
    /// `--no-server`: `check` and `build` run in this process even where a build server runs.
    no_server: bool,
    /// `--kg`, `--no-kg` and `--kg-dir` (G27): whether `check`, `build`, `run` and `test` write the
    /// knowledge graph, and where.
    kg: tsuzuri::kg::settings::KgFlags,
    /// `tsuzuri test --affected VALUE` (G28): run only the tests that the change since VALUE (a
    /// knowledge graph, a project, or a git revision) reaches.
    affected: Option<String>,
    /// `tsuzuri test --allow-overflow` (A23): a test whose arithmetic wraps passes, with warnings.
    allow_overflow: bool,
    /// `tsuzuri test --doc` (G34): check the examples of the doc comments instead of the tests.
    test_doc: bool,
}

/// A diagnostic of the command line: it has no position, and the caller prints it at
/// `<command line>`.
fn command_line_error(kind: DiagnosticKind, message: impl Into<String>) -> Diagnostic {
    Diagnostic::of(kind, message, Span::default())
}

fn parse_arguments(arguments: &[OsString]) -> Result<Arguments, Diagnostic> {
    if arguments.first().is_some_and(|argument| argument == "lsp") {
        if arguments.len() != 1 {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "lsp takes no paths or build options",
            ));
        }
        return Ok(Arguments {
            action: Action::Lsp,
            input: PathBuf::new(),
            output: None,
            options: BuildOptions::default(),
            links: driver::LinkInputs::default(),
            profile: driver::Profile::None,
            bolt_use: driver::BoltProfile::None,
            json: false,
            deny_warnings: false,
            warn_implicit_copy: false,
            warn_untrusted_extern: false,
            warn_unwrap: false,
            report: None,
            format_check: false,
            test_filter: None,
            test_list: false,
            test_indices: Vec::new(),
            coverage: None,
            bench_samples: None,
            bench_allocs: false,
            test_seed: None,
            contracts: None,
            prove: Default::default(),
            no_server: false,
            kg: Default::default(),
            affected: None,
            allow_overflow: false,
            test_doc: false,
        });
    }
    let mut position = 0;
    let action = match arguments.first().and_then(|value| value.to_str()) {
        Some("check") => {
            position = 1;
            Action::Check
        }
        Some("doc") => {
            position = 1;
            Action::Doc
        }
        Some("build") => {
            position = 1;
            Action::Build
        }
        Some("run") => {
            position = 1;
            Action::Run
        }
        Some("fmt") => {
            position = 1;
            Action::Fmt
        }
        Some("test") => {
            position = 1;
            Action::Test
        }
        Some("bench") => {
            position = 1;
            Action::Bench
        }
        _ => Action::Build,
    };
    let mut input = None;
    let mut output = None;
    let mut target = None;
    let mut triple = None;
    let mut emit = None;
    let mut optimization = None;
    let mut backend = None;
    let mut lto = None;
    let mut cpu = None;
    let mut json = false;
    let mut deny_warnings = false;
    let mut warn_implicit_copy = false;
    let mut warn_untrusted_extern = false;
    let mut warn_unwrap = false;
    let mut report: Option<Report> = None;
    let mut format_check = false;
    let mut test_filter = None;
    let mut test_list = false;
    let mut test_indices = Vec::new();
    let mut coverage = None;
    let mut bench_samples = None;
    let mut bench_allocs = false;
    let mut test_seed = None;
    let mut contracts: Option<ContractMode> = None;
    let mut prove = tsuzuri::prove::ProveOptions::default();
    let mut prove_timeout_given = false;
    let mut debug_output = false;
    let mut trap_info = false;
    let mut overflow_report = false;
    let mut allow_overflow = false;
    let mut test_doc = false;
    let mut trap_return = false;
    let mut allocator = None;
    let mut freestanding = false;
    let mut strip = false;
    let mut debug_map = false;
    let mut subsystem = None;
    let mut cet_compat = None;
    let mut cf_guard = None;
    let mut wasm_opt = false;
    let mut profile_generate = None;
    let mut profile_use = None;
    let mut emit_relocs = false;
    let mut bolt_use = None;
    let mut debug_info = false;
    let mut wasm_simd = false;
    let mut wasm_threads = false;
    let mut wasm_jspi = false;
    let mut wasm_webgpu = false;
    let mut wasm_net = false;
    let mut wasm_tail_call = false;
    let mut wasm_host = None;
    let mut wasm_max_memory = None;
    let mut wasm_stack_size = None;
    let mut no_cache = false;
    let mut no_server = false;
    let mut kg = tsuzuri::kg::settings::KgFlags::default();
    let mut affected: Option<String> = None;
    let mut links = driver::LinkInputs::default();
    let mut paths_only = false;
    while position < arguments.len() {
        let argument = &arguments[position];
        position += 1;
        if !paths_only {
            match argument.to_str() {
                Some("--") => {
                    paths_only = true;
                    continue;
                }
                Some("--json") => {
                    json = true;
                    continue;
                }
                Some("--no-cache") => {
                    if no_cache {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "no-cache specified more than once",
                        ));
                    }
                    no_cache = true;
                    continue;
                }
                Some("--affected") => {
                    if affected.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "affected specified more than once",
                        ));
                    }
                    affected = Some(
                        next_value(arguments, &mut position, "--affected")?
                            .to_string_lossy()
                            .into_owned(),
                    );
                    continue;
                }
                Some("--kg") => {
                    if kg.kg {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "kg specified more than once",
                        ));
                    }
                    kg.kg = true;
                    continue;
                }
                Some("--no-kg") => {
                    if kg.no_kg {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "no-kg specified more than once",
                        ));
                    }
                    kg.no_kg = true;
                    continue;
                }
                Some("--kg-dir") => {
                    if kg.dir.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "kg-dir specified more than once",
                        ));
                    }
                    let value = next_value(arguments, &mut position, "--kg-dir")?;
                    if value.is_empty() {
                        return Err(command_line_error(
                            DiagnosticKind::OptionInvalidValue,
                            "--kg-dir must not be empty",
                        ));
                    }
                    kg.dir = Some(PathBuf::from(value));
                    continue;
                }
                Some("--no-server") => {
                    if no_server {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "no-server specified more than once",
                        ));
                    }
                    no_server = true;
                    continue;
                }
                Some("--deny-warnings") => {
                    if deny_warnings {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "deny-warnings specified more than once",
                        ));
                    }
                    deny_warnings = true;
                    continue;
                }
                Some("--warn") => {
                    let supported = WARNINGS.join(", ");
                    let Some(name) = arguments.get(position) else {
                        return Err(command_line_error(
                            DiagnosticKind::OptionMissingValue,
                            format!("--warn requires a warning name; supported: {supported}"),
                        ));
                    };
                    position += 1;
                    let flag = match name.to_str() {
                        Some("implicit-copy") => &mut warn_implicit_copy,
                        Some("untrusted-extern") => &mut warn_untrusted_extern,
                        Some("unwrap") => &mut warn_unwrap,
                        _ => {
                            return Err(command_line_error(
                                DiagnosticKind::OptionInvalidValue,
                                format!(
                                    "unknown warning '{}' for --warn; supported: {supported}",
                                    name.to_string_lossy()
                                ),
                            ));
                        }
                    };
                    if *flag {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            format!("warn {} specified more than once", name.to_string_lossy()),
                        ));
                    }
                    *flag = true;
                    continue;
                }
                Some("--report") => {
                    let Some(name) = arguments.get(position) else {
                        return Err(command_line_error(
                            DiagnosticKind::OptionMissingValue,
                            "--report requires a report name; supported: parallel, specialization",
                        ));
                    };
                    position += 1;
                    let parsed = match name.to_str() {
                        Some("parallel") => Report::Parallel,
                        Some("specialization") => Report::Specialization,
                        _ => {
                            return Err(command_line_error(
                                DiagnosticKind::OptionInvalidValue,
                                format!(
                                    "unknown report '{}' for --report; supported: parallel, specialization",
                                    name.to_string_lossy()
                                ),
                            ));
                        }
                    };
                    if let Some(previous) = report {
                        let message = if previous == parsed {
                            format!("report {} specified more than once", parsed.name())
                        } else {
                            "only one --report may be specified".to_owned()
                        };
                        return Err(command_line_error(DiagnosticKind::DuplicateOption, message));
                    }
                    report = Some(parsed);
                    continue;
                }
                Some("--check") => {
                    if format_check {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "check specified more than once",
                        ));
                    }
                    format_check = true;
                    continue;
                }
                Some("--list") => {
                    if test_list {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "list specified more than once",
                        ));
                    }
                    test_list = true;
                    continue;
                }
                Some("--index") => {
                    let value = next_value(arguments, &mut position, "--index")?
                        .to_str()
                        .filter(|value| {
                            !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
                        })
                        .ok_or_else(|| {
                            command_line_error(
                                DiagnosticKind::OptionInvalidValue,
                                "test index must be a nonnegative integer",
                            )
                        })?
                        .parse::<usize>()
                        .map_err(|_| {
                            command_line_error(
                                DiagnosticKind::OptionInvalidValue,
                                "test index is too large",
                            )
                        })?;
                    test_indices.push(value);
                    continue;
                }
                Some("--filter") => {
                    if test_filter.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "filter specified more than once",
                        ));
                    }
                    test_filter = Some(
                        next_value(arguments, &mut position, "--filter")?
                            .to_str()
                            .ok_or_else(|| {
                                command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "test filter must be UTF-8",
                                )
                            })?
                            .to_owned(),
                    );
                    continue;
                }
                Some("--allocs") => {
                    if bench_allocs {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "allocs specified more than once",
                        ));
                    }
                    bench_allocs = true;
                    continue;
                }
                Some("--samples") => {
                    if bench_samples.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "samples specified more than once",
                        ));
                    }
                    bench_samples = Some(
                        next_value(arguments, &mut position, "--samples")?
                            .to_str()
                            .filter(|value| {
                                !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
                            })
                            .and_then(|value| value.parse::<usize>().ok())
                            .filter(|samples| (1..=1000).contains(samples))
                            .ok_or_else(|| {
                                command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "bench samples must be an integer between 1 and 1000",
                                )
                            })?,
                    );
                    continue;
                }
                Some("--prove-timeout") => {
                    if prove_timeout_given {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "prove timeout specified more than once",
                        ));
                    }
                    prove_timeout_given = true;
                    prove.timeout_seconds =
                        prove_timeout(next_value(arguments, &mut position, "--prove-timeout")?)?;
                    continue;
                }
                Some("--function") => {
                    let value = next_value(arguments, &mut position, "--function")?;
                    prove.functions.push(value.to_string_lossy().into_owned());
                    continue;
                }
                Some("--contracts") => {
                    if contracts.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "contracts specified more than once",
                        ));
                    }
                    let value = next_value(arguments, &mut position, "--contracts")?;
                    contracts = Some(
                        value
                            .to_str()
                            .and_then(ContractMode::from_name)
                            .ok_or_else(|| {
                                command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    format!(
                                        "unknown contract mode '{}'; use off, check, test, or prove",
                                        value.to_string_lossy()
                                    ),
                                )
                            })?,
                    );
                    continue;
                }
                Some("--seed") => {
                    if test_seed.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "seed specified more than once",
                        ));
                    }
                    test_seed = Some(
                        next_value(arguments, &mut position, "--seed")?
                            .to_str()
                            .filter(|value| {
                                !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
                            })
                            .and_then(|value| value.parse::<u64>().ok())
                            .ok_or_else(|| {
                                command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "property seed must be an integer between 0 and 18446744073709551615",
                                )
                            })?,
                    );
                    continue;
                }
                Some("--coverage") => {
                    if coverage.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "coverage specified more than once",
                        ));
                    }
                    coverage = Some(PathBuf::from(next_value(
                        arguments,
                        &mut position,
                        "--coverage",
                    )?));
                    continue;
                }
                Some("--debug-output") => {
                    if debug_output {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "debug-output specified more than once",
                        ));
                    }
                    debug_output = true;
                    continue;
                }
                Some("--trap-info") => {
                    if trap_info {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "trap-info specified more than once",
                        ));
                    }
                    trap_info = true;
                    continue;
                }
                Some("--overflow-report") => {
                    if overflow_report {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "overflow-report specified more than once",
                        ));
                    }
                    overflow_report = true;
                    continue;
                }
                Some("--doc") => {
                    if test_doc {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "doc specified more than once",
                        ));
                    }
                    test_doc = true;
                    continue;
                }
                Some("--allow-overflow") => {
                    if allow_overflow {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "allow-overflow specified more than once",
                        ));
                    }
                    allow_overflow = true;
                    continue;
                }
                Some("--trap-mode") => {
                    if trap_return {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "trap mode specified more than once",
                        ));
                    }
                    match next_value(arguments, &mut position, "--trap-mode")?.to_str() {
                        Some("return") => trap_return = true,
                        _ => {
                            return Err(command_line_error(
                                DiagnosticKind::OptionInvalidValue,
                                "trap mode must be 'return'",
                            ));
                        }
                    }
                    continue;
                }
                Some("--allocator") => {
                    if allocator.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "allocator specified more than once",
                        ));
                    }
                    allocator = Some(
                        match next_value(arguments, &mut position, "--allocator")?.to_str() {
                            Some("system") => Allocator::System,
                            Some("host") => Allocator::Host,
                            Some("counting") => Allocator::Counting,
                            Some("small") => Allocator::Small,
                            _ => {
                                return Err(command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "allocator must be 'system', 'host', 'counting', or 'small'",
                                ));
                            }
                        },
                    );
                    continue;
                }
                Some("--freestanding") => {
                    if freestanding {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "freestanding specified more than once",
                        ));
                    }
                    freestanding = true;
                    continue;
                }
                Some("--strip") => {
                    if strip {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "strip specified more than once",
                        ));
                    }
                    strip = true;
                    continue;
                }
                Some("--subsystem") => {
                    if subsystem.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "subsystem specified more than once",
                        ));
                    }
                    subsystem = Some(
                        match next_value(arguments, &mut position, "--subsystem")?.to_str() {
                            Some("console") => driver::Subsystem::Console,
                            Some("windows") => driver::Subsystem::Windows,
                            _ => {
                                return Err(command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "--subsystem must be console or windows",
                                ));
                            }
                        },
                    );
                    continue;
                }
                Some("--cet-compat") => {
                    if cet_compat.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "cet-compat specified more than once",
                        ));
                    }
                    cet_compat = Some(
                        match next_value(arguments, &mut position, "--cet-compat")?.to_str() {
                            Some("on") => true,
                            Some("off") => false,
                            _ => {
                                return Err(command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "--cet-compat must be on or off",
                                ));
                            }
                        },
                    );
                    continue;
                }
                Some("--cf-guard") => {
                    if cf_guard.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "cf-guard specified more than once",
                        ));
                    }
                    cf_guard = Some(
                        match next_value(arguments, &mut position, "--cf-guard")?.to_str() {
                            Some("off") => driver::CfGuard::Off,
                            Some("tables") => driver::CfGuard::Tables,
                            Some("checks") => driver::CfGuard::Checks,
                            _ => {
                                return Err(command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "--cf-guard must be off, tables, or checks",
                                ));
                            }
                        },
                    );
                    continue;
                }
                Some("--wasm-opt") => {
                    if wasm_opt {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "wasm-opt specified more than once",
                        ));
                    }
                    wasm_opt = true;
                    continue;
                }
                Some("--profile-generate") => {
                    if profile_generate.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "profile generation specified more than once",
                        ));
                    }
                    profile_generate = Some(profile_path(
                        next_value(arguments, &mut position, "--profile-generate")?,
                        "--profile-generate",
                    )?);
                    continue;
                }
                Some("--profile-use") => {
                    if profile_use.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "profile use specified more than once",
                        ));
                    }
                    profile_use = Some(profile_path(
                        next_value(arguments, &mut position, "--profile-use")?,
                        "--profile-use",
                    )?);
                    continue;
                }
                Some("--emit-relocs") => {
                    if emit_relocs {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "emit-relocs specified more than once",
                        ));
                    }
                    emit_relocs = true;
                    continue;
                }
                Some("--bolt-use") => {
                    if bolt_use.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "bolt-use specified more than once",
                        ));
                    }
                    bolt_use = Some(profile_path(
                        next_value(arguments, &mut position, "--bolt-use")?,
                        "--bolt-use",
                    )?);
                    continue;
                }
                Some("-g" | "--debug-info") => {
                    if debug_info {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "debug information specified more than once",
                        ));
                    }
                    debug_info = true;
                    continue;
                }
                Some("--debug-map") => {
                    if debug_map {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "debug map specified more than once",
                        ));
                    }
                    debug_map = true;
                    continue;
                }
                Some("-o" | "--output") => {
                    if output.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "output specified more than once",
                        ));
                    }
                    output = Some(PathBuf::from(next_value(
                        arguments,
                        &mut position,
                        "--output",
                    )?));
                    continue;
                }
                Some("--target") => {
                    if target.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "target specified more than once",
                        ));
                    }
                    let value = next_value(arguments, &mut position, "--target")?;
                    let name = value.to_str().ok_or_else(|| {
                        command_line_error(
                            DiagnosticKind::OptionInvalidValue,
                            "target names are UTF-8; use native, wasm32, wasm64, or a TRIPLE",
                        )
                    })?;
                    let (named, named_triple) =
                        tsuzuri::target::parse_target(name).map_err(|message| {
                            command_line_error(DiagnosticKind::UnknownTarget, message)
                        })?;
                    target = Some(named);
                    triple = named_triple;
                    continue;
                }
                Some("--wasm-feature") => {
                    let feature = match next_value(arguments, &mut position, "--wasm-feature")?
                        .to_str()
                    {
                        Some("simd128") => &mut wasm_simd,
                        Some("threads") => &mut wasm_threads,
                        Some("jspi") => &mut wasm_jspi,
                        Some("webgpu") => &mut wasm_webgpu,
                        Some("net") => &mut wasm_net,
                        Some("tail-call") => &mut wasm_tail_call,
                        _ => {
                            return Err(command_line_error(
                                DiagnosticKind::OptionInvalidValue,
                                "supported WASM features are 'simd128', 'threads', 'jspi', 'webgpu', 'net', and 'tail-call'; relaxed SIMD is not supported",
                            ));
                        }
                    };
                    if *feature {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "WASM feature specified more than once",
                        ));
                    }
                    *feature = true;
                    continue;
                }
                Some("--wasm-host") => {
                    if wasm_host.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "--wasm-host specified more than once",
                        ));
                    }
                    wasm_host = Some(
                        match next_value(arguments, &mut position, "--wasm-host")?.to_str() {
                            Some("wasi") => WasmHost::Wasi,
                            other => {
                                return Err(command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    format!(
                                        "unknown wasm host '{}'; the supported host is wasi",
                                        other.unwrap_or("?")
                                    ),
                                ));
                            }
                        },
                    );
                    continue;
                }
                Some(option @ ("--wasm-max-memory" | "--wasm-stack-size")) => {
                    let (slot, name) = if option == "--wasm-max-memory" {
                        (&mut wasm_max_memory, "maximum memory")
                    } else {
                        (&mut wasm_stack_size, "stack size")
                    };
                    if slot.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            format!("WASM {name} specified more than once"),
                        ));
                    }
                    *slot = Some(parse_size(
                        next_value(arguments, &mut position, option)?,
                        option,
                    )?);
                    continue;
                }
                Some("--emit") => {
                    if emit.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "emit kind specified more than once",
                        ));
                    }
                    emit = Some(
                        match next_value(arguments, &mut position, "--emit")?.to_str() {
                            Some("exe") => Emit::Executable,
                            Some("object") => Emit::Object,
                            Some("llvm") => Emit::Llvm,
                            Some("header") => Emit::Header,
                            Some("wasm") => Emit::Wasm,
                            Some("wgsl") => Emit::Wgsl,
                            Some("wgsl-relaxed") => Emit::WgslRelaxed,
                            Some("spirv") => Emit::Spirv,
                            Some("spirv-relaxed") => Emit::SpirvRelaxed,
                            Some("shared") => Emit::Shared,
                            Some("bitcode") => Emit::Bitcode,
                            Some("bindings-js") => Emit::BindingsJs,
                            Some("bindings-cs") => Emit::BindingsCs,
                            Some("bindings-py") => Emit::BindingsPy,
                            Some("bindings-cpp") => Emit::BindingsCpp,
                            Some("bindings-swift") => Emit::BindingsSwift,
                            Some("app") => Emit::App,
                            Some("tzlib") => Emit::Tzlib,
                            _ => {
                                return Err(command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "emit kind must be exe, object, llvm, header, wasm, wgsl, wgsl-relaxed, spirv, spirv-relaxed, shared, bitcode, bindings-js, bindings-cs, bindings-py, bindings-cpp, bindings-swift, app, or tzlib",
                                ));
                            }
                        },
                    );
                    continue;
                }
                Some(level @ ("-O0" | "-O1" | "-O2" | "-O3" | "-Os" | "-Oz")) => {
                    if optimization.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "optimization specified more than once",
                        ));
                    }
                    optimization = OptLevel::from_flag(level);
                    continue;
                }
                Some("--backend") => {
                    if backend.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "backend specified more than once",
                        ));
                    }
                    backend = Some(
                        match next_value(arguments, &mut position, "--backend")?.to_str() {
                            Some("llvm") => Backend::Llvm,
                            Some("fast") => Backend::Fast,
                            _ => {
                                return Err(command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "backend must be 'llvm' or 'fast'",
                                ));
                            }
                        },
                    );
                    continue;
                }
                Some("--lto") => {
                    if lto.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "lto specified more than once",
                        ));
                    }
                    lto = Some(
                        match next_value(arguments, &mut position, "--lto")?.to_str() {
                            Some("full") => driver::LtoMode::Full,
                            Some("thin") => driver::LtoMode::Thin,
                            _ => {
                                return Err(command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "lto must be 'full' or 'thin'",
                                ));
                            }
                        },
                    );
                    continue;
                }
                Some("--cpu") => {
                    if cpu.is_some() {
                        return Err(command_line_error(
                            DiagnosticKind::DuplicateOption,
                            "CPU tuning specified more than once",
                        ));
                    }
                    cpu = Some(
                        match next_value(arguments, &mut position, "--cpu")?.to_str() {
                            Some("generic") => Cpu::Generic,
                            Some("native") => Cpu::Native,
                            _ => {
                                return Err(command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "CPU tuning must be 'generic' or 'native'",
                                ));
                            }
                        },
                    );
                    continue;
                }
                Some("--link") => {
                    links.paths.push(PathBuf::from(next_value(
                        arguments,
                        &mut position,
                        "--link",
                    )?));
                    continue;
                }
                Some("-L") => {
                    links
                        .search
                        .push(PathBuf::from(next_value(arguments, &mut position, "-L")?));
                    continue;
                }
                Some("-l") => {
                    links.libraries.push(
                        next_value(arguments, &mut position, "-l")?
                            .to_str()
                            .ok_or_else(|| {
                                command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "library names must be UTF-8",
                                )
                            })?
                            .to_owned(),
                    );
                    continue;
                }
                Some("--framework") => {
                    links.frameworks.push(
                        next_value(arguments, &mut position, "--framework")?
                            .to_str()
                            .ok_or_else(|| {
                                command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "framework names must be UTF-8",
                                )
                            })?
                            .to_owned(),
                    );
                    continue;
                }
                Some("-F") => {
                    links.framework_search.push(PathBuf::from(next_value(
                        arguments,
                        &mut position,
                        "-F",
                    )?));
                    continue;
                }
                Some("--rpath") => {
                    links.rpaths.push(
                        next_value(arguments, &mut position, "--rpath")?
                            .to_str()
                            .ok_or_else(|| {
                                command_line_error(
                                    DiagnosticKind::OptionInvalidValue,
                                    "rpaths must be UTF-8",
                                )
                            })?
                            .to_owned(),
                    );
                    continue;
                }
                Some(value) if value.starts_with('-') => {
                    return Err(command_line_error(
                        DiagnosticKind::UnknownOption,
                        format!("unknown option '{value}'; use --help"),
                    ));
                }
                _ => {}
            }
        }
        if input.replace(PathBuf::from(argument)).is_some() {
            return Err(command_line_error(
                DiagnosticKind::InputCountInvalid,
                "pass one .tz, .tt, or .tc file or project directory; modules are loaded recursively",
            ));
        }
    }
    let input = input.ok_or_else(|| {
        command_line_error(
            DiagnosticKind::MissingInput,
            "missing .tz, .tt, or .tc input or project directory; use --help",
        )
    })?;
    if no_cache && !matches!(action, Action::Build | Action::Run) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--no-cache is only valid with build, run, script, or repl",
        ));
    }
    if backend.is_some() && !matches!(action, Action::Build | Action::Run | Action::Test) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--backend applies only to build, run, and test",
        ));
    }
    if lto.is_some() && !matches!(action, Action::Build | Action::Run) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--lto applies only to build and run",
        ));
    }
    if no_server && !matches!(action, Action::Check | Action::Build) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--no-server is only valid with check or build",
        ));
    }
    if emit.is_some_and(Emit::is_kernel)
        && (target.is_some() || optimization.is_some() || cpu.is_some())
    {
        return Err(command_line_error(
            DiagnosticKind::OptionRequiresBuild,
            if emit.is_some_and(Emit::is_spirv) {
                "SPIR-V output does not use target, optimization, or CPU options"
            } else {
                "WGSL output does not use target, optimization, or CPU options"
            },
        ));
    }
    // E28: the options with a default, which `BuildOptions::validate` cannot tell from an option
    // that was not given.
    if emit == Some(Emit::Tzlib) && (target.is_some() || optimization.is_some() || cpu.is_some()) {
        return Err(command_line_error(
            DiagnosticKind::OptionRequiresBuild,
            driver::TZLIB_OPTIONS,
        ));
    }
    if (wasm_simd || wasm_threads || wasm_jspi || wasm_webgpu || wasm_net || wasm_tail_call)
        && action != Action::Build
    {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--wasm-feature is only valid with build",
        ));
    }
    if wasm_host.is_some() && action != Action::Build {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--wasm-host is only valid with build",
        ));
    }
    if wasm_max_memory.is_some() || wasm_stack_size.is_some() {
        if !matches!(action, Action::Build | Action::Test) {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "--wasm-max-memory and --wasm-stack-size are only valid with build or test",
            ));
        }
        if action == Action::Test && !target.is_some_and(Target::is_wasm) {
            return Err(command_line_error(
                DiagnosticKind::OptionRequiresBuild,
                "--wasm-max-memory and --wasm-stack-size require --target wasm32 or wasm64",
            ));
        }
    }
    if debug_info && !matches!(action, Action::Build | Action::Run | Action::Test) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--debug-info is only valid with build, run, or test",
        ));
    }
    // G34: `test --doc` runs doc examples on this machine, one program each.
    if test_doc {
        let conflict = |message: &str| command_line_error(DiagnosticKind::OptionConflict, message);
        if action != Action::Test {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "--doc is only valid with test",
            ));
        }
        if coverage.is_some() {
            return Err(conflict("--doc cannot be combined with --coverage"));
        }
        if test_seed.is_some() {
            return Err(conflict("--doc cannot be combined with --seed"));
        }
        if debug_info || output.is_some() {
            return Err(conflict("--doc cannot be combined with -g or -o"));
        }
        if target.is_some() || triple.is_some() {
            return Err(conflict(
                "--doc does not use --target; examples run on this machine",
            ));
        }
        if !links.is_empty() {
            return Err(conflict(if links.has_macos_inputs() {
                "--doc does not use --link, -l, -L, --framework, -F, or --rpath; list native inputs in Tsuzuri.toml"
            } else {
                "--doc does not use --link, -l, or -L; list native inputs in Tsuzuri.toml"
            }));
        }
        if affected.is_some() {
            return Err(conflict("--doc cannot be combined with --affected"));
        }
        if contracts.is_some() {
            return Err(conflict(
                "--doc does not use --contracts; examples check contracts as run does",
            ));
        }
    }
    // `test --index N -g -o PATH` builds the runner of one test for a debugger (G16 Phase 2).
    if action == Action::Test && (debug_info || output.is_some()) {
        if !debug_info || output.is_none() {
            return Err(command_line_error(
                DiagnosticKind::OptionRequiresOption,
                "debugging a test needs both -g and -o with the runner's path",
            ));
        }
        if test_indices.len() != 1 || test_list || test_filter.is_some() {
            return Err(command_line_error(
                DiagnosticKind::OptionConflict,
                "debugging a test needs exactly one --index, without --list or --filter",
            ));
        }
        if target.is_some_and(Target::is_wasm) {
            return Err(command_line_error(
                DiagnosticKind::OptionRequiresBuild,
                "debugging a test requires the native target",
            ));
        }
    }
    if debug_output && !matches!(action, Action::Build | Action::Run) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--debug-output is only valid with build or run",
        ));
    }
    if trap_info && !matches!(action, Action::Build | Action::Run) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--trap-info is only valid with build or run",
        ));
    }
    if overflow_report && !matches!(action, Action::Build | Action::Run | Action::Test) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--overflow-report is only valid with build, run, or test",
        ));
    }
    if allow_overflow && action != Action::Test {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--allow-overflow is only valid with test",
        ));
    }
    if allow_overflow && debug_info {
        return Err(command_line_error(
            DiagnosticKind::OptionConflict,
            "--allow-overflow cannot be combined with -g; a debug runner only builds",
        ));
    }
    if trap_return && action != Action::Build {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--trap-mode is only valid with build",
        ));
    }
    if allocator.is_some()
        && action != Action::Build
        && !(matches!(action, Action::Run | Action::Test)
            && allocator == Some(tsuzuri::llvm::Allocator::Counting))
    {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--allocator is only valid with build",
        ));
    }
    if freestanding && action != Action::Build {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--freestanding is only valid with build",
        ));
    }
    if strip && action != Action::Build {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--strip is only valid with build",
        ));
    }
    if debug_map && !matches!(action, Action::Build | Action::Test) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--debug-map is only valid with build or test",
        ));
    }
    if subsystem.is_some() && !matches!(action, Action::Build | Action::Run) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--subsystem is only valid with build or run",
        ));
    }
    if cet_compat.is_some()
        && !matches!(
            action,
            Action::Build | Action::Run | Action::Test | Action::Bench
        )
    {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--cet-compat is only valid with build, run, test, or bench",
        ));
    }
    if cf_guard.is_some()
        && !matches!(
            action,
            Action::Build | Action::Run | Action::Test | Action::Bench
        )
    {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--cf-guard is only valid with build, run, test, or bench",
        ));
    }
    if wasm_opt && action != Action::Build {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--wasm-opt is only valid with build",
        ));
    }
    if (profile_generate.is_some() || profile_use.is_some())
        && !matches!(action, Action::Build | Action::Run)
    {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--profile-generate and --profile-use are only valid with build or run",
        ));
    }
    if emit_relocs && !matches!(action, Action::Build | Action::Run) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--emit-relocs is only valid with build or run",
        ));
    }
    if bolt_use.is_some() && !matches!(action, Action::Build | Action::Run) {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--bolt-use is only valid with build or run",
        ));
    }
    if format_check && action != Action::Fmt {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--check is only valid with fmt",
        ));
    }
    if report.is_some() && action != Action::Check {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--report is only valid with check",
        ));
    }
    // Both print on stdout: the proof's records would come before the report's header.
    if let Some(report) = report
        && contracts == Some(ContractMode::Prove)
    {
        return Err(command_line_error(
            DiagnosticKind::OptionConflict,
            format!(
                "--report {} cannot be combined with --contracts prove; run them separately",
                report.name()
            ),
        ));
    }
    if action == Action::Fmt
        && (optimization.is_some()
            || cpu.is_some()
            || deny_warnings
            || warn_implicit_copy
            || warn_untrusted_extern
            || warn_unwrap)
    {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "fmt does not use optimization, CPU tuning, or compiler warning options",
        ));
    }
    if matches!(action, Action::Test | Action::Bench)
        && optimization.is_some_and(|level| level.speed_level().is_none())
    {
        let name = if action == Action::Test {
            "test"
        } else {
            "bench"
        };
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidValue,
            format!("{name} supports -O0 to -O3; use -Os or -Oz with build or run"),
        ));
    }
    if !matches!(
        action,
        Action::Check | Action::Build | Action::Run | Action::Test
    ) && (kg.kg || kg.no_kg || kg.dir.is_some())
    {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--kg, --no-kg, and --kg-dir are only valid with check, build, run, or test",
        ));
    }
    if affected.is_some() {
        if action != Action::Test {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "--affected is only valid with test",
            ));
        }
        if test_filter.is_some() || !test_indices.is_empty() {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "--affected cannot be combined with --filter or --index",
            ));
        }
        if kg.no_kg {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "--affected needs the KG; remove --no-kg or TSUZURI_KG=0",
            ));
        }
    }
    if !matches!(action, Action::Test | Action::Bench)
        && (test_filter.is_some() || test_list || !test_indices.is_empty())
    {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--filter, --list, and --index are only valid with test or bench",
        ));
    }
    if action == Action::Test && cpu.is_some() {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "test does not use CPU tuning",
        ));
    }
    if bench_samples.is_some() && action != Action::Bench {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--samples is only valid with bench",
        ));
    }
    if bench_allocs && action != Action::Bench {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--allocs is only valid with bench",
        ));
    }
    if test_seed.is_some() && action != Action::Test {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--seed is only valid with test",
        ));
    }
    if (prove_timeout_given || !prove.functions.is_empty())
        && contracts != Some(ContractMode::Prove)
    {
        return Err(command_line_error(
            DiagnosticKind::OptionRequiresOption,
            "--prove-timeout and --function need --contracts prove or the prove command",
        ));
    }
    if let Some(mode) = contracts {
        if !matches!(
            action,
            Action::Build | Action::Run | Action::Test | Action::Check
        ) {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "--contracts is only valid with build, run, test, or check",
            ));
        }
        if mode == ContractMode::Test && action != Action::Test {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "--contracts test is only valid with test",
            ));
        }
        if action == Action::Check && mode != ContractMode::Prove {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "check always type-checks contracts; with check, --contracts takes only prove",
            ));
        }
    }
    if action == Action::Bench {
        if cpu.is_some() {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "bench does not use CPU tuning",
            ));
        }
        if target.is_some_and(Target::is_wasm) {
            return Err(command_line_error(
                DiagnosticKind::OptionRequiresBuild,
                "tsuzuri bench supports only the native target",
            ));
        }
    }
    if coverage.is_some() {
        if action != Action::Test {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "--coverage is only valid with test",
            ));
        }
        if target.is_some_and(Target::is_wasm) {
            return Err(command_line_error(
                DiagnosticKind::OptionRequiresBuild,
                "test coverage supports only the native target",
            ));
        }
        if test_list {
            return Err(command_line_error(
                DiagnosticKind::OptionConflict,
                "coverage cannot be combined with --list",
            ));
        }
        if debug_info {
            return Err(command_line_error(
                DiagnosticKind::OptionConflict,
                "coverage cannot be combined with -g; a debug runner only builds",
            ));
        }
    }
    if action == Action::Run && target.is_some_and(Target::is_wasm) {
        return Err(command_line_error(
            DiagnosticKind::OptionRequiresBuild,
            "run supports only a native target; build WebAssembly with 'tsuzuri build --target wasm32' and load the module in a host",
        ));
    }
    if output.is_some() && !matches!(action, Action::Build | Action::Doc | Action::Test)
        || emit.is_some() && action != Action::Build
        || target.is_some()
            && !matches!(
                action,
                Action::Build
                    | Action::Test
                    | Action::Bench
                    | Action::Run
                    | Action::Check
                    | Action::Doc
            )
    {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--output requires build or doc; --target and --emit require a supported build/test action",
        ));
    }
    if action == Action::Doc {
        if output.is_none() {
            return Err(command_line_error(
                DiagnosticKind::OptionRequiresOption,
                "doc requires -o or --output with an output directory",
            ));
        }
        if optimization.is_some() || cpu.is_some() {
            return Err(command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "doc does not use optimization or CPU tuning",
            ));
        }
    }
    if action == Action::Check && optimization.is_some() {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "check does not use an optimization level",
        ));
    }
    if action == Action::Check && cpu.is_some() {
        return Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "check does not use CPU tuning",
        ));
    }
    let target = target.unwrap_or(Target::Native);
    let backend_explicit = backend.is_some();
    let backend = backend.unwrap_or_default();
    let options = BuildOptions {
        target,
        emit: emit.unwrap_or(if target.is_wasm() {
            Emit::Wasm
        } else {
            Emit::Executable
        }),
        // The fast backend translates -O0 IR, so -O0 is its default.
        optimization: optimization.unwrap_or(
            if action == Action::Test || backend == Backend::Fast {
                OptLevel::O0
            } else {
                OptLevel::O3
            },
        ),
        backend,
        backend_explicit,
        cpu: cpu.unwrap_or(Cpu::Generic),
        debug_output,
        trap_info: trap_info
            || action == Action::Run
            || (trap_return
                && !emit.is_some_and(|emit| emit == Emit::Header || emit.is_bindings())),
        debug_info,
        wasm_simd,
        wasm_threads,
        wasm_jspi,
        wasm_webgpu,
        wasm_net,
        wasm_tail_call,
        wasm_host,
        wasm_max_memory,
        wasm_stack_size,
        cache: !no_cache,
        trap_return,
        allocator: allocator.unwrap_or_default(),
        allocator_explicit: allocator.is_some(),
        freestanding,
        strip,
        wasm_opt,
        triple,
        overflow_report,
        subsystem,
        cet_compat,
        cf_guard,
        macos_min_version: None,
        lto_explicit: lto.is_some(),
        lto: lto.unwrap_or_default(),
        debug_map,
        emit_relocs,
    };
    // These checks report `E2000` diagnostics without a position, as the command line does.
    options.validate()?;
    let profile = match (profile_generate, profile_use) {
        (Some(_), Some(_)) => {
            return Err(command_line_error(
                DiagnosticKind::OptionConflict,
                "--profile-generate and --profile-use cannot be combined; build once with each",
            ));
        }
        // A directory that cannot be made absolute is a value of the command line (`E2000`).
        (Some(directory), None) => driver::Profile::generate(&directory)
            .map_err(|error| error.recode(DiagnosticKind::OptionInvalidValue))?,
        (None, Some(path)) => driver::Profile::Use(path),
        (None, None) => driver::Profile::None,
    };
    // The profile of an application bundle is the profile of the executable inside it (M15).
    profile.validate(options.bundle_executable())?;
    let bolt_use = match bolt_use {
        Some(path) => driver::BoltProfile::Use(path),
        None => driver::BoltProfile::None,
    };
    bolt_use.validate(options)?;
    if let Some(error) = output.as_deref().and_then(|output| {
        driver::bindings_output_error(options.emit, output)
            .or_else(|| driver::app_output_error(options.emit, output))
            .or_else(|| driver::tzlib_output_error(options.emit, output))
            .or_else(|| driver::shared_output_error(options, output))
    }) {
        return Err(error);
    }
    links.check_shape()?;
    if !links.is_empty() && !links_apply(action, &options) {
        return Err(command_line_error(
            DiagnosticKind::OptionRequiresBuild,
            links.requires_build_message(),
        ));
    }
    if links.has_macos_inputs() && !options.platform().mach_o() {
        return Err(command_line_error(
            DiagnosticKind::OptionUnsupportedPlatform,
            "--framework, -F and --rpath apply only to macOS targets; build for aarch64-apple-darwin or on a Mac, or remove them",
        ));
    }
    Ok(Arguments {
        action,
        input,
        output,
        options,
        links,
        profile,
        bolt_use,
        json,
        deny_warnings,
        warn_implicit_copy,
        warn_untrusted_extern,
        warn_unwrap,
        report,
        format_check,
        test_filter,
        test_list,
        test_indices,
        coverage,
        bench_samples,
        bench_allocs,
        test_seed,
        contracts,
        prove,
        no_server,
        kg,
        affected,
        allow_overflow,
        test_doc,
    })
}

impl Arguments {
    /// The contract mode of the command (A21): `--contracts`, or `off` for `build` and `bench`
    /// and `check` for the others (`check` and `doc` emit nothing, so contracts are only checked).
    fn contract_mode(&self) -> ContractMode {
        self.contracts.unwrap_or(match self.action {
            Action::Build | Action::Bench => ContractMode::Off,
            Action::Lsp
            | Action::Check
            | Action::Doc
            | Action::Run
            | Action::Fmt
            | Action::Test => ContractMode::Check,
        })
    }

    /// Exhaustive destructuring of `Arguments` (PB17 D2 — no `..` wildcard allowed) so adding any
    /// new CLI flag forces an explicit decision on whether `input_build_key` depends on it.
    fn input_frontend_settings(&self, is_script: bool) -> tsuzuri::cache::InputFrontendSettings {
        let Arguments {
            action: _,
            input: _,
            output: _,
            options: _,
            links: _,
            profile: _,
            bolt_use: _,
            json: _,
            deny_warnings: _,
            warn_implicit_copy,
            warn_untrusted_extern,
            warn_unwrap,
            report: _,
            format_check: _,
            test_filter: _,
            test_list: _,
            test_indices: _,
            coverage: _,
            bench_samples: _,
            bench_allocs: _,
            test_seed: _,
            contracts: _,
            prove: _,
            no_server: _,
            kg: _,
            affected: _,
            allow_overflow: _,
            test_doc: _,
        } = self;
        tsuzuri::cache::InputFrontendSettings {
            contract_mode: self.contract_mode(),
            warn_implicit_copy: *warn_implicit_copy,
            warn_untrusted_extern: *warn_untrusted_extern,
            warn_unwrap: *warn_unwrap,
            is_script,
        }
    }
}

/// The value of `--profile-generate` or `--profile-use`: a path that is not empty.
fn profile_path(value: &OsStr, option: &str) -> Result<PathBuf, Diagnostic> {
    if value.is_empty() {
        return Err(command_line_error(
            DiagnosticKind::OptionMissingValue,
            format!("{option} needs a value"),
        ));
    }
    Ok(PathBuf::from(value))
}

/// Whether the root manifest's `[windows]` settings apply to `action` (W09): `build` and `run` only,
/// never `test` or `bench` runners (which report results on standard output).
fn windows_apply(action: Action) -> bool {
    matches!(action, Action::Build | Action::Run)
}

/// Whether the action links a native executable, the only output that takes host link inputs.
fn links_apply(action: Action, options: &BuildOptions) -> bool {
    match action {
        Action::Run => true,
        Action::Build => {
            options.target == Target::Native
                && matches!(options.emit, Emit::Executable | Emit::Shared | Emit::App)
        }
        Action::Test | Action::Bench => options.target == Target::Native,
        _ => false,
    }
}

fn next_value<'a>(
    arguments: &'a [OsString],
    position: &mut usize,
    option: &str,
) -> Result<&'a OsString, Diagnostic> {
    let value = arguments.get(*position).ok_or_else(|| {
        command_line_error(
            DiagnosticKind::OptionMissingValue,
            format!("{option} needs a value"),
        )
    })?;
    *position += 1;
    Ok(value)
}

/// Parses a byte count with an optional binary `KiB`, `MiB`, or `GiB` suffix.
fn parse_size(value: &OsStr, option: &str) -> Result<u64, Diagnostic> {
    value
        .to_str()
        .and_then(tsuzuri::package::parse_size)
        .ok_or_else(|| {
            let example = if option == "--wasm-stack-size" {
                "4194304 or 4MiB"
            } else {
                "67108864 or 64MiB"
            };
            command_line_error(
                DiagnosticKind::OptionInvalidValue,
                format!(
                    "{option} must be a byte count or a number followed by KiB, MiB, or GiB, such as {example}"
                ),
            )
        })
}

/// An invalid `TSUZURI_THREADS` is a command-line error, reported before the command reads a
/// source (exit code 2, like the other invalid settings).
fn invalid_thread_setting(err: &mut dyn Write, json: bool) -> Option<u8> {
    let error = tsuzuri::validate_thread_setting().err()?;
    write_diagnostic(err, &error, Path::new("<command line>"), "", json);
    Some(EXIT_USAGE)
}

fn print_diagnostic(error: &Diagnostic, input: &Path, source: &str, json: bool) {
    write_diagnostic(&mut io::stderr(), error, input, source, json);
}

fn print_diagnostics(errors: &tsuzuri::diagnostic::DiagnosticSet, project: &Project, json: bool) {
    write_diagnostics(&mut io::stderr(), errors, project, json);
}

/// A command's `SourceError` at the line and column of its span in the file it names.
fn print_source_error(error: &driver::SourceError, json: bool) {
    print_diagnostic(&error.diagnostic, &error.path, &error.located_text(), json);
}

/// `print_source_error` through the `err` of `cli`.
fn write_source_error(err: &mut dyn Write, error: &driver::SourceError, json: bool) {
    write_diagnostic(
        err,
        &error.diagnostic,
        &error.path,
        &error.located_text(),
        json,
    );
}

fn write_diagnostic(
    err: &mut dyn Write,
    error: &Diagnostic,
    input: &Path,
    source: &str,
    json: bool,
) {
    write_with_severity(err, error.severity.as_str(), error, input, source, json);
}

fn write_diagnostics(
    err: &mut dyn Write,
    errors: &tsuzuri::diagnostic::DiagnosticSet,
    project: &Project,
    json: bool,
) {
    // The related locations and the edits of a diagnostic may be in other sources of the
    // project; the numbers are those of `Project::source_for`.
    let files: Vec<(String, &str)> = project
        .sources
        .iter()
        .chain(&project.manifests)
        .chain(&project.inactive)
        .map(|file| (file.path.to_string_lossy().into_owned(), file.text.as_str()))
        .collect();
    let lookup = |index: usize| files.get(index).map(|(path, text)| (path.as_str(), *text));
    for (index, error) in errors.diagnostics.iter().enumerate() {
        if index != 0 && !json {
            errln!(err);
        }
        let source = project.source_for(error);
        let path = source.path.to_string_lossy();
        let severity = error.severity.as_str();
        errln!(
            err,
            "{}",
            if json {
                error.json_with(severity, &path, &source.text, &lookup)
            } else {
                error.render_with(severity, &path, &source.text, &lookup)
            }
        );
    }
    if let Some(note) = errors.omission_note() {
        if json {
            errln!(
                err,
                "{{\"severity\":\"note\",\"message\":{}}}",
                json_string(&note)
            );
        } else {
            let severity = if errors
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == tsuzuri::diagnostic::Severity::Error)
            {
                "error"
            } else {
                "warning"
            };
            errln!(err, "\n{severity}: {note}");
        }
    }
}

fn write_with_severity(
    err: &mut dyn Write,
    severity: &str,
    diagnostic: &Diagnostic,
    input: &Path,
    source: &str,
    json: bool,
) {
    let path = input.to_string_lossy();
    errln!(
        err,
        "{}",
        if json {
            diagnostic.json_with_severity(severity, &path, source)
        } else {
            diagnostic.render_with_severity(severity, &path, source)
        }
    );
}

/// A tool message of a build, of a test or bench runner, or of a script run as a JSON line: a
/// `W2001` warning without a position.
fn tool_notice_json(message: &str) -> String {
    let kind = DiagnosticKind::ToolNotice;
    format!(
        "{{\"severity\":\"warning\",\"code\":\"{}\",\"message\":{},\"kind\":\"{}\"}}",
        kind.code(),
        json_string(message.trim()),
        kind.id()
    )
}

/// The tool messages of a build (W2001 as JSON) that follow a successful command.
fn write_messages(err: &mut dyn Write, messages: &[String], json: bool) {
    for message in messages {
        if json {
            errln!(err, "{}", tool_notice_json(message));
        } else {
            errln!(err, "{}", message.trim());
        }
    }
}

fn run_action(
    arguments: &Arguments,
    project: &Project,
    module: &tsuzuri::check::CheckedModule,
    links: &driver::LinkInputs,
    program_arguments: &[OsString],
) -> Result<Vec<String>, Diagnostic> {
    match arguments.action {
        Action::Lsp => unreachable!("LSP runs without a build project"),
        Action::Check => Ok(Vec::new()),
        Action::Doc => driver::document(
            project,
            arguments.output.as_ref().expect("doc requires output"),
        ),
        Action::Fmt => unreachable!("formatting runs before compilation"),
        Action::Test => unreachable!("tests use an isolated runner"),
        Action::Bench => unreachable!("benchmarks use an isolated runner"),
        Action::Build if arguments.options.emit == Emit::Tzlib => {
            driver::build_tzlib(project, arguments.output.as_deref()).map(|()| Vec::new())
        }
        Action::Build => driver::build_with_profiles(
            module,
            project,
            &arguments
                .output
                .clone()
                .unwrap_or_else(|| arguments.options.output_path(project.input())),
            arguments.options,
            links,
            &arguments.profile,
            &arguments.bolt_use,
        ),
        Action::Run => driver::run_with_profiles(
            module,
            project,
            arguments.options,
            links,
            arguments.json,
            program_arguments,
            &arguments.profile,
            &arguments.bolt_use,
        ),
    }
}

fn run_formatter(arguments: &Arguments) -> u8 {
    match driver::format_sources(&arguments.input, arguments.format_check) {
        Ok(changed) => {
            if arguments.format_check {
                for path in &changed {
                    if arguments.json {
                        let kind = DiagnosticKind::FileNotFormatted;
                        eprintln!(
                            "{{\"severity\":\"error\",\"code\":\"{}\",\"message\":\"file is not formatted\",\"path\":{},\"kind\":\"{}\"}}",
                            kind.code(),
                            json_string(&path.to_string_lossy()),
                            kind.id()
                        );
                    } else {
                        eprintln!("{}: not formatted", path.display());
                    }
                }
                if !changed.is_empty() {
                    return EXIT_FAILURE;
                }
            }
            EXIT_SUCCESS
        }
        Err(error) => {
            print_source_error(&error, arguments.json);
            EXIT_FAILURE
        }
    }
}

/// The `-O0` to `-O3` number of a `test` or `bench` build; `parse` rejects `-Os` and `-Oz` for both.
fn speed_level(optimization: OptLevel) -> u8 {
    optimization
        .speed_level()
        .unwrap_or_else(|| unreachable!("parse rejects -Os and -Oz for test and bench"))
}

fn run_test_action(
    arguments: &Arguments,
    project: &Project,
    module: &tsuzuri::check::CheckedModule,
    links: &driver::LinkInputs,
    affected_base: Option<Result<tsuzuri::kg::store::KgData, Diagnostic>>,
    publish_head: bool,
) -> u8 {
    let mut options = driver::TestOptions {
        target: arguments.options.target,
        optimization: speed_level(arguments.options.optimization),
        filter: arguments.test_filter.clone(),
        indices: arguments.test_indices.clone(),
        wasm_max_memory: arguments.options.wasm_max_memory,
        wasm_stack_size: arguments.options.wasm_stack_size,
        coverage: arguments.coverage.is_some(),
        seed: arguments.test_seed,
        triple: arguments.options.triple,
        backend: arguments.options.backend,
        allocator: arguments.options.allocator,
        // A21: the runner reports the contract line that a test broke.
        trap_sources: if module
            .functions
            .iter()
            .any(|function| !function.contracts.is_empty())
        {
            project
                .sources
                .iter()
                .map(|source| {
                    (
                        source.path.to_string_lossy().into_owned(),
                        source.text.clone(),
                    )
                })
                .collect()
        } else {
            Vec::new()
        },
        // A23: the CLI reports the arithmetic that wraps and fails its tests, unless
        // `--allow-overflow`; a debug runner only builds, and is not instrumented.
        overflow: (!arguments.options.debug_info).then(|| driver::OverflowTests {
            fail: !arguments.allow_overflow,
            sources: project.overflow_sources(),
        }),
        macos_min_version: arguments.options.macos_min_version,
        cet_compat: arguments.options.cet_compat,
        cf_guard: arguments.options.cf_guard,
    };
    if let Some(base) = &arguments.affected {
        match select_affected(arguments, project, base, affected_base, publish_head) {
            Ok(Some(indices)) if indices.is_empty() => return EXIT_SUCCESS,
            Ok(Some(indices)) => options.indices = indices,
            Ok(None) => {}
            Err(error) => {
                print_diagnostic(&error, Path::new("<command line>"), "", arguments.json);
                return kg_command::exit_of(&error);
            }
        }
    }
    if options
        .indices
        .iter()
        .any(|index| *index >= module.tests.len())
    {
        print_diagnostic(
            &Diagnostic::of(
                DiagnosticKind::IndexOutOfRange,
                "test index is out of range; refresh the test list",
                Span::default(),
            ),
            project.input(),
            "",
            arguments.json,
        );
        return EXIT_FAILURE;
    }
    if arguments.options.debug_info {
        return debug_test(arguments, project, module, &options, links);
    }
    if arguments.test_list {
        for case in module.tests.iter().filter(|case| options.includes(case)) {
            if arguments.json {
                let source = project.source_for_span(case.span);
                let mapper = tsuzuri::lsp::PositionMapper::new(
                    &source.text,
                    tsuzuri::lsp::PositionEncoding::Utf16,
                );
                println!(
                    "{}",
                    serde_json::json!({
                        "type": "test", "index": case.index, "module": case.module,
                        "name": case.name, "path": source.path,
                        "range": mapper.range(&source.text, case.span),
                    })
                );
            } else {
                println!(
                    "{} {}.{}",
                    case.index,
                    case.module,
                    case.name.escape_debug()
                );
            }
        }
        return EXIT_SUCCESS;
    }
    if let Some(output) = &arguments.coverage
        && let Err(error) = driver::check_coverage_output(project, output)
    {
        print_diagnostic(&error, output, "", arguments.json);
        return EXIT_FAILURE;
    }
    let report = match driver::run_tests_linked(module, &options, links) {
        Ok(report) => report,
        Err(error) => {
            let source = project.source_for(&error);
            print_diagnostic(&error, &source.path, &source.text, arguments.json);
            return EXIT_FAILURE;
        }
    };
    for message in &report.messages {
        if arguments.json {
            eprintln!("{}", tool_notice_json(message));
        } else {
            eprintln!("{}", message.trim());
        }
    }
    for result in &report.results {
        let case = &result.case;
        if arguments.json {
            let mut failure = result.failure.as_ref().map_or_else(String::new, |failure| {
                format!(
                    ",\"failure\":{}{}",
                    json_string(failure),
                    output_field(&result.output)
                )
            });
            // A23: the overflow reports of the test, after `failure` and `output`.
            if !result.overflow.is_empty() {
                let reports: Vec<_> = result
                    .overflow
                    .iter()
                    .map(|report| json_string(report))
                    .collect();
                failure.push_str(&format!(",\"overflow\":[{}]", reports.join(",")));
            }
            println!(
                "{{\"type\":\"test\",\"index\":{},\"module\":{},\"name\":{},\"status\":\"{}\"{},\"duration_ms\":{}}}",
                case.index,
                json_string(&case.module),
                json_string(&case.name),
                if result.failure.is_some() {
                    "failed"
                } else {
                    "passed"
                },
                failure,
                result.duration_ms
            );
        } else {
            println!(
                "{} {} - {} {}",
                if result.failure.is_some() {
                    "not ok"
                } else {
                    "ok"
                },
                case.index + 1,
                case.module,
                case.name.escape_debug()
            );
            if let Some(failure) = &result.failure {
                println!("  failure: {failure}");
                print_output(&result.output);
            } else {
                // A23: `--allow-overflow` keeps the test passing and shows what wrapped.
                for report in &result.overflow {
                    println!("  warning: {report}");
                }
            }
        }
    }
    let failed = report
        .results
        .iter()
        .filter(|result| result.failure.is_some())
        .count();
    let passed = report.results.len() - failed;
    if arguments.json {
        println!(
            "{{\"type\":\"summary\",\"passed\":{passed},\"failed\":{failed},\"ignored\":{},\"duration_ms\":{}}}",
            report.ignored, report.duration_ms
        );
    } else {
        println!(
            "\n{passed} passed; {failed} failed; {} ignored",
            report.ignored
        );
    }
    let mut coverage_failed = false;
    if let (Some(output), Some(coverage)) = (&arguments.coverage, &report.coverage) {
        match driver::write_coverage(project, coverage, output) {
            Ok(files) => print_coverage(&files, coverage.excluded_failed, arguments.json),
            Err(error) => {
                print_diagnostic(&error, output, "", arguments.json);
                coverage_failed = true;
            }
        }
    }
    if let Some(first) = report
        .results
        .iter()
        .find(|result| result.failure.is_some())
    {
        let diagnostic = Diagnostic::of(
            DiagnosticKind::TestsFailed,
            format!("{failed} test{} failed", if failed == 1 { "" } else { "s" }),
            first.case.span,
        );
        let source = project.source_for(&diagnostic);
        print_diagnostic(&diagnostic, &source.path, &source.text, arguments.json);
        EXIT_FAILURE
    } else if coverage_failed {
        EXIT_FAILURE
    } else {
        EXIT_SUCCESS
    }
}

/// `tsuzuri test --doc` (G34): collects the examples of the doc comments of the package (or of
/// `std`), lists or checks them, and reports them like tests.
fn run_doctest_action(arguments: &Arguments, project: &Project) -> u8 {
    use tsuzuri::doctest;
    let json = arguments.json;
    let examples = match doctest::collect(project) {
        Ok(examples) => examples,
        Err(errors) => {
            print_diagnostics(&errors, project, json);
            return EXIT_FAILURE;
        }
    };
    if arguments
        .test_indices
        .iter()
        .any(|index| *index >= examples.len())
    {
        print_diagnostic(
            &Diagnostic::of(
                DiagnosticKind::IndexOutOfRange,
                "doc example index is out of range; refresh the list",
                Span::default(),
            ),
            project.input(),
            "",
            json,
        );
        return EXIT_FAILURE;
    }
    let options = doctest::Options {
        build: arguments.options,
        level: speed_level(arguments.options.optimization),
        filter: arguments.test_filter.clone(),
        indices: arguments.test_indices.clone(),
        warnings: doctest::Warnings {
            deny: arguments.deny_warnings,
            implicit_copy: arguments.warn_implicit_copy,
            untrusted_extern: arguments.warn_untrusted_extern,
            unwrap: arguments.warn_unwrap,
        },
        allow_overflow: arguments.allow_overflow,
    };
    let path_of = |example: &doctest::Example| {
        project.sources[example.source]
            .path
            .to_string_lossy()
            .into_owned()
    };
    if arguments.test_list {
        for example in examples.iter().filter(|example| options.includes(example)) {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "type": "doctest", "index": example.index,
                        "kind": example.expectation.kind(), "line": example.line,
                        "module": example.module, "name": example.name(),
                        "path": path_of(example),
                    })
                );
            } else {
                println!(
                    "{} {} [{}]",
                    example.index,
                    example.label(),
                    example.expectation.kind()
                );
            }
        }
        return EXIT_SUCCESS;
    }
    let report = doctest::run(project, &arguments.input, &examples, &options);
    for message in &report.messages {
        if json {
            eprintln!("{}", tool_notice_json(message));
        } else {
            eprintln!("{}", message.trim());
        }
    }
    for result in &report.results {
        let example = &result.example;
        if json {
            let mut failure = result.failure.as_ref().map_or_else(String::new, |failure| {
                format!(
                    ",\"failure\":{}{}",
                    json_string(failure),
                    output_field(&result.output)
                )
            });
            // A23: the overflow reports of a `test` example that passed with `--allow-overflow`.
            if !result.overflow.is_empty() {
                let reports: Vec<_> = result
                    .overflow
                    .iter()
                    .map(|report| json_string(report))
                    .collect();
                failure.push_str(&format!(",\"overflow\":[{}]", reports.join(",")));
            }
            println!(
                "{{\"type\":\"doctest\",\"index\":{},\"module\":{},\"name\":{},\"status\":\"{}\"{},\"path\":{},\"line\":{},\"duration_ms\":{}}}",
                example.index,
                json_string(&example.module),
                json_string(&example.name()),
                if result.failure.is_some() {
                    "failed"
                } else {
                    "passed"
                },
                failure,
                json_string(&path_of(example)),
                example.line,
                result.duration_ms
            );
        } else {
            println!(
                "{} {} - {} {}",
                if result.failure.is_some() {
                    "not ok"
                } else {
                    "ok"
                },
                example.index + 1,
                example.module,
                example.name()
            );
            if let Some(failure) = &result.failure {
                println!("  failure: {failure}");
                print_output(&result.output);
                println!("  at: {}:{}", path_of(example), example.line);
            } else {
                // A23: `--allow-overflow` keeps the example passing and shows what wrapped.
                for report in &result.overflow {
                    println!("  warning: {report}");
                }
            }
        }
    }
    let failed = report
        .results
        .iter()
        .filter(|result| result.failure.is_some())
        .count();
    let passed = report.results.len() - failed;
    if json {
        println!(
            "{{\"type\":\"summary\",\"passed\":{passed},\"failed\":{failed},\"ignored\":{},\"duration_ms\":{}}}",
            report.ignored, report.duration_ms
        );
    } else {
        println!(
            "\n{passed} passed; {failed} failed; {} ignored",
            report.ignored
        );
    }
    let Some(first) = report
        .results
        .iter()
        .find(|result| result.failure.is_some())
    else {
        return EXIT_SUCCESS;
    };
    let diagnostic = Diagnostic::of(
        DiagnosticKind::DocTestFailed,
        format!(
            "{failed} doc test{} failed",
            if failed == 1 { "" } else { "s" }
        ),
        first.example.span,
    );
    let source = project.source_for(&diagnostic);
    print_diagnostic(&diagnostic, &source.path, &source.text, json);
    EXIT_FAILURE
}

/// Builds the runner of one test for a debugger and prints how to start it (G16 Phase 2).
fn debug_test(
    arguments: &Arguments,
    project: &Project,
    module: &tsuzuri::check::CheckedModule,
    options: &driver::TestOptions,
    links: &driver::LinkInputs,
) -> u8 {
    let output = arguments
        .output
        .as_ref()
        .expect("debugging a test requires output");
    let runner = match driver::build_debug_runner(
        module,
        project,
        options,
        links,
        output,
        arguments.options.debug_map,
    ) {
        Ok(runner) => runner,
        Err(error) => {
            let source = project.source_for(&error);
            print_diagnostic(&error, &source.path, &source.text, arguments.json);
            return EXIT_FAILURE;
        }
    };
    for message in &runner.messages {
        if arguments.json {
            eprintln!("{}", tool_notice_json(message));
        } else {
            eprintln!("{}", message.trim());
        }
    }
    let case = &runner.case;
    if arguments.json {
        println!(
            "{}",
            serde_json::json!({
                "type": "debug", "index": case.index, "module": case.module, "name": case.name,
                "program": runner.program.to_string_lossy(), "arguments": runner.arguments,
            })
        );
    } else {
        println!(
            "{} {}.{}: {} {}",
            case.index,
            case.module,
            case.name.escape_debug(),
            runner.program.display(),
            runner.arguments.join(" ")
        );
    }
    EXIT_SUCCESS
}

/// `tsuzuri bench`: measures each selected bench in its own process, one at a time, and prints
/// the median, minimum, and maximum time per iteration. No result fails on speed.
fn run_bench_action(
    arguments: &Arguments,
    project: &Project,
    module: &tsuzuri::check::CheckedModule,
    links: &driver::LinkInputs,
) -> u8 {
    let options = driver::BenchOptions {
        target: arguments.options.target,
        optimization: speed_level(arguments.options.optimization),
        filter: arguments.test_filter.clone(),
        indices: arguments.test_indices.clone(),
        samples: arguments
            .bench_samples
            .unwrap_or(driver::DEFAULT_BENCH_SAMPLES),
        allocs: arguments.bench_allocs,
        triple: arguments.options.triple,
        macos_min_version: arguments.options.macos_min_version,
        cet_compat: arguments.options.cet_compat,
        cf_guard: arguments.options.cf_guard,
    };
    if options
        .indices
        .iter()
        .any(|index| *index >= module.benches.len())
    {
        print_diagnostic(
            &Diagnostic::of(
                DiagnosticKind::IndexOutOfRange,
                "bench index is out of range; refresh the bench list",
                Span::default(),
            ),
            project.input(),
            "",
            arguments.json,
        );
        return EXIT_FAILURE;
    }
    if arguments.test_list {
        for case in module.benches.iter().filter(|case| options.includes(case)) {
            if arguments.json {
                let source = project.source_for_span(case.span);
                let mapper = tsuzuri::lsp::PositionMapper::new(
                    &source.text,
                    tsuzuri::lsp::PositionEncoding::Utf16,
                );
                println!(
                    "{}",
                    serde_json::json!({
                        "type": "bench", "index": case.index, "module": case.module,
                        "name": case.name, "path": source.path,
                        "range": mapper.range(&source.text, case.span),
                    })
                );
            } else {
                println!(
                    "{} {}.{}",
                    case.index,
                    case.module,
                    case.name.escape_debug()
                );
            }
        }
        return EXIT_SUCCESS;
    }
    let report = match driver::run_benches_linked(module, &options, links) {
        Ok(report) => report,
        Err(error) => {
            let source = project.source_for(&error);
            print_diagnostic(&error, &source.path, &source.text, arguments.json);
            return EXIT_FAILURE;
        }
    };
    for message in &report.messages {
        if arguments.json {
            eprintln!("{}", tool_notice_json(message));
        } else {
            eprintln!("{}", message.trim());
        }
    }
    let number = |value: f64| serde_json::to_string(&value).unwrap_or_else(|_| "null".into());
    for result in &report.results {
        let case = &result.case;
        let qualified = format!("{}.{}", case.module, case.name);
        match (result.statistics(), &result.failure) {
            (Some((median, min, max)), None) => {
                let counts = result.alloc_calls.zip(result.alloc_bytes);
                if arguments.json {
                    let allocations = counts.map_or_else(String::new, |(calls, bytes)| {
                        format!(",\"alloc_calls\":{calls},\"alloc_bytes\":{bytes}")
                    });
                    let samples = result
                        .samples_ms
                        .iter()
                        .map(|sample| number(*sample))
                        .collect::<Vec<_>>()
                        .join(",");
                    println!(
                        "{{\"type\":\"bench\",\"index\":{},\"module\":{},\"name\":{},\"status\":\"passed\",\"workload\":{},\"target\":\"native\",\"opt\":\"O{}\",\"cpu_mode\":\"generic\",\"metric\":\"wall_time\",\"unit\":\"ms\",\"iterations\":{},\"samples\":[{samples}],\"median\":{},\"min\":{},\"max\":{}{allocations}}}",
                        case.index,
                        json_string(&case.module),
                        json_string(&case.name),
                        json_string(&qualified),
                        options.optimization,
                        result.iterations,
                        number(median),
                        number(min),
                        number(max)
                    );
                } else {
                    let allocations = counts.map_or_else(String::new, |(calls, bytes)| {
                        format!(", alloc_calls {calls}, alloc_bytes {bytes} per iteration")
                    });
                    let (scale, unit) = bench_unit(median);
                    println!(
                        "bench {} {}: median {:.3} {unit} (min {:.3} {unit}, max {:.3} {unit}; {} samples of {} iterations){allocations}",
                        case.index,
                        qualified.escape_debug(),
                        median * scale,
                        min * scale,
                        max * scale,
                        result.samples_ms.len(),
                        result.iterations
                    );
                }
            }
            _ => {
                let failure = result.failure.as_deref().unwrap_or("produced no samples");
                if arguments.json {
                    println!(
                        "{{\"type\":\"bench\",\"index\":{},\"module\":{},\"name\":{},\"status\":\"failed\",\"failure\":{}{}}}",
                        case.index,
                        json_string(&case.module),
                        json_string(&case.name),
                        json_string(failure),
                        output_field(&result.output)
                    );
                } else {
                    println!(
                        "bench {} {}: failed ({failure})",
                        case.index,
                        qualified.escape_debug()
                    );
                    print_output(&result.output);
                }
            }
        }
    }
    let failed: Vec<_> = report
        .results
        .iter()
        .filter(|result| result.failure.is_some())
        .collect();
    if arguments.json {
        println!(
            "{{\"type\":\"summary\",\"benchmarks\":{},\"failed\":{},\"ignored\":{}}}",
            report.results.len(),
            failed.len(),
            report.ignored
        );
    } else {
        println!(
            "\n{} benchmark{}; {} failed; {} ignored",
            report.results.len(),
            if report.results.len() == 1 { "" } else { "s" },
            failed.len(),
            report.ignored
        );
    }
    for result in &failed {
        let diagnostic = Diagnostic::of(
            DiagnosticKind::BenchmarkFailed,
            format!(
                "benchmark '{}.{}' {}",
                result.case.module,
                result.case.name,
                result.failure.as_deref().unwrap_or_default()
            ),
            result.case.span,
        );
        let source = project.source_for(&diagnostic);
        print_diagnostic(&diagnostic, &source.path, &source.text, arguments.json);
    }
    if failed.is_empty() {
        EXIT_SUCCESS
    } else {
        EXIT_FAILURE
    }
}

/// The unit for a time per iteration of `median` milliseconds, and its factor from milliseconds.
fn bench_unit(median: f64) -> (f64, &'static str) {
    if median < 1e-3 {
        (1e6, "ns")
    } else if median < 1.0 {
        (1e3, "us")
    } else if median < 1e3 {
        (1.0, "ms")
    } else {
        (1e-3, "s")
    }
}

/// The `"output"` field of a failed test or bench in JSON, if it wrote to stderr.
fn output_field(output: &str) -> String {
    if output.is_empty() {
        String::new()
    } else {
        format!(",\"output\":{}", json_string(output))
    }
}

/// The standard error of a failed test or bench, indented under its failure line.
fn print_output(output: &str) {
    for line in output.lines() {
        println!("  {line}");
    }
}

/// Prints the `--coverage` summary after the test summary: one text line or one JSON line.
fn print_coverage(files: &[tsuzuri::coverage::FileCoverage], excluded_failed: usize, json: bool) {
    let totals = tsuzuri::coverage::totals(files);
    if !json {
        println!(
            "{}",
            tsuzuri::coverage::render_summary(totals, excluded_failed)
        );
        return;
    }
    let files = files
        .iter()
        .map(|file| {
            format!(
                "{{\"path\":{},\"lines\":{{\"hit\":{},\"total\":{}}},\"functions\":{{\"hit\":{},\"total\":{}}}}}",
                json_string(&file.path),
                file.lines_hit(),
                file.lines.len(),
                file.functions_hit(),
                file.functions.len()
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    println!(
        "{{\"type\":\"coverage\",\"lines\":{{\"hit\":{},\"total\":{}}},\"functions\":{{\"hit\":{},\"total\":{}}},\"excluded_failed\":{excluded_failed},\"files\":[{files}]}}",
        totals.lines_hit, totals.lines, totals.functions_hit, totals.functions
    );
}

fn toolchain_info() -> String {
    let mut info = format!("tsuzuri {}\n", env!("CARGO_PKG_VERSION"));
    match driver::distribution_root() {
        Some(root) => {
            let id = std::fs::read_to_string(root.join("manifest.json"))
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .and_then(|manifest| manifest["id"].as_str()?.get(..12).map(str::to_owned));
            info += &format!(
                "distribution: {} (id {})\n",
                root.display(),
                id.as_deref().unwrap_or("unavailable")
            );
        }
        None => info += "distribution: none\n",
    }
    for (variable, fallback) in [
        ("TSUZURI_CLANG", "clang"),
        ("TSUZURI_WASM_LD", "wasm-ld"),
        ("TSUZURI_LLVM_LINK", "llvm-link"),
        ("TSUZURI_DSYMUTIL", "dsymutil"),
        ("TSUZURI_WASM_OPT", "wasm-opt"),
    ] {
        let (source, tool) = driver::resolve_tool(variable, fallback);
        info += &tool_line(variable, source, &tool);
    }
    info + &tool_line("node", driver::ToolSource::Path, "node".as_ref())
}

fn tool_line(name: &str, source: driver::ToolSource, tool: &std::ffi::OsStr) -> String {
    let source = match source {
        driver::ToolSource::Env => "env",
        driver::ToolSource::Bundled => "bundled",
        driver::ToolSource::Path => "path",
    };
    match tsuzuri::cache::executable_path(tool) {
        Ok(path) => format!(
            "{name}: {source} {} ({})\n",
            path.display(),
            version_line(&path)
        ),
        Err(_) => format!("{name}: {source} {} (not found)\n", tool.to_string_lossy()),
    }
}

/// The first `--version` line naming a version, or else its first nonempty line.
fn version_line(tool: &Path) -> String {
    // Some Clang drivers write files into the working directory, so probe from a scratch one.
    let scratch = env::temp_dir().join(format!("tsuzuri-version-{}", std::process::id()));
    let output = std::fs::create_dir_all(&scratch).and_then(|()| {
        std::process::Command::new(tool)
            .arg("--version")
            .current_dir(&scratch)
            .stdin(std::process::Stdio::null())
            .output()
    });
    let _ = std::fs::remove_dir_all(&scratch);
    let output = match output {
        Ok(output) if output.status.success() => output,
        _ => return "unavailable".into(),
    };
    let bytes = if output.stdout.iter().all(u8::is_ascii_whitespace) {
        output.stderr
    } else {
        output.stdout
    };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines
        .iter()
        .find(|line| line.to_ascii_lowercase().contains("version"))
        .or(lines.first())
        .map_or_else(|| "unavailable".into(), |line| (*line).to_owned())
}

/// `tsuzuri new directory [--namespace NAME] [--no-agent-files]`: creates a package whose
/// manifest and Main.tz declare its namespace.
fn new_project(arguments: &[OsString]) -> ExitCode {
    let mut directory = None;
    let mut namespace = None;
    let mut agent_files = true;
    let mut rest = arguments.iter();
    let mut valid = true;
    while let Some(argument) = rest.next() {
        if argument == "--no-agent-files" && agent_files {
            agent_files = false;
        } else if argument == "--namespace" && namespace.is_none() {
            namespace = rest
                .next()
                .and_then(|value| value.to_str())
                .map(str::to_owned);
            valid &= namespace.is_some();
        } else if directory.is_none() && !argument.to_string_lossy().starts_with('-') {
            directory = Some(PathBuf::from(argument));
        } else {
            valid = false;
        }
    }
    let Some(directory) = directory.filter(|_| valid) else {
        print_diagnostic(
            &Diagnostic::of(
                DiagnosticKind::UsageError,
                "usage: tsuzuri new directory [--namespace NAME] [--no-agent-files]",
                Span::default(),
            ),
            Path::new("<command line>"),
            "",
            false,
        );
        return ExitCode::from(2);
    };
    match tsuzuri::package::create_project(&directory, namespace.as_deref(), agent_files) {
        Ok(files) => {
            for file in files {
                println!("Created {}", file.display());
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            print_diagnostic(&error, &directory, "", false);
            ExitCode::FAILURE
        }
    }
}

/// `tsuzuri fetch directory [--json]`: downloads the git dependencies with git
/// and writes Tsuzuri.lock. It prints nothing on success.
fn fetch_dependencies(arguments: &[OsString]) -> ExitCode {
    let json = arguments.iter().any(|argument| argument == "--json");
    let paths: Vec<_> = arguments
        .iter()
        .filter(|argument| *argument != "--json")
        .collect();
    let usage = |kind: DiagnosticKind, message: &str| {
        print_diagnostic(
            &command_line_error(kind, message),
            Path::new("<command line>"),
            "",
            json,
        );
        ExitCode::from(2)
    };
    if paths.len() != 1
        || paths[0].to_string_lossy().starts_with('-')
        || arguments.len() - paths.len() > 1
    {
        return usage(
            DiagnosticKind::UsageError,
            "fetch takes one project directory and optionally --json",
        );
    }
    let directory = Path::new(paths[0]);
    if !tsuzuri::tzlib::is_archive(directory) && !directory.join("Tsuzuri.toml").is_file() {
        return usage(
            DiagnosticKind::ProjectManifestMissing,
            "fetch requires a Tsuzuri.toml in the project directory",
        );
    }
    match tsuzuri::fetch::fetch(directory) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let code = if error.diagnostic.code == "E2000" {
                2
            } else {
                1
            };
            print_source_error(&error, json);
            ExitCode::from(code)
        }
    }
}

/// `tsuzuri publish directory --git URL --rev COMMIT [--json]`, or
/// `tsuzuri publish directory|package.tzlib --tzlib-url URL [--tzlib FILE] [--json]` (E29):
/// checks the package and prints the registry index entry of that commit, or of the `.tzlib`
/// of the package at that url. It changes no registry.
fn publish_package(arguments: &[OsString]) -> ExitCode {
    let json = arguments.iter().any(|argument| argument == "--json");
    let usage = |kind: DiagnosticKind, message: &str| {
        print_diagnostic(
            &command_line_error(kind, message),
            Path::new("<command line>"),
            "",
            json,
        );
        ExitCode::from(2)
    };
    let (mut input, mut url, mut rev, mut tzlib_url, mut built) = (None, None, None, None, None);
    let mut valid = true;
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        match argument.to_str() {
            Some("--json") => {}
            Some(option @ ("--git" | "--rev" | "--tzlib-url" | "--tzlib")) => {
                let slot = match option {
                    "--git" => &mut url,
                    "--rev" => &mut rev,
                    "--tzlib-url" => &mut tzlib_url,
                    _ => &mut built,
                };
                valid &= slot.is_none();
                *slot = rest
                    .next()
                    .and_then(|value| value.to_str())
                    .map(str::to_owned);
                valid &= slot.is_some();
            }
            _ if input.is_none() && !argument.to_string_lossy().starts_with('-') => {
                input = Some(PathBuf::from(argument));
            }
            _ => valid = false,
        }
    }
    if valid && tzlib_url.is_some() && (url.is_some() || rev.is_some()) {
        return usage(
            DiagnosticKind::OptionConflict,
            "--tzlib-url cannot be combined with --git and --rev: an index entry names a commit or a .tzlib",
        );
    }
    /// What the index entry names.
    enum Published {
        Commit { url: String, rev: String },
        Tzlib { url: String, built: Option<PathBuf> },
    }
    let published = match (url, rev, tzlib_url, built) {
        (Some(url), Some(rev), None, None) => Some(Published::Commit { url, rev }),
        (None, None, Some(url), built) => Some(Published::Tzlib {
            url,
            built: built.map(PathBuf::from),
        }),
        _ => None,
    };
    let (Some(input), Some(published), true) = (input, published, valid) else {
        return usage(
            DiagnosticKind::UsageError,
            "publish takes one package directory, --git URL, --rev COMMIT, and optionally --json, or one package directory or .tzlib, --tzlib-url URL, and optionally --tzlib FILE and --json",
        );
    };
    match &published {
        Published::Commit { url, rev } => {
            if !tsuzuri::package::valid_git_url(url) {
                return usage(
                    DiagnosticKind::InvalidPublishGitUrl,
                    tsuzuri::package::GIT_URL_RULE,
                );
            }
            if !tsuzuri::package::valid_rev(rev) {
                return usage(
                    DiagnosticKind::InvalidPublishGitRev,
                    tsuzuri::package::GIT_REV_RULE,
                );
            }
        }
        Published::Tzlib { url, .. } => {
            if !tsuzuri::package::valid_tzlib_url(url) {
                return usage(
                    DiagnosticKind::InvalidPublishTzlibUrl,
                    tsuzuri::package::TZLIB_URL_RULE,
                );
            }
        }
    }
    // Only the `.tzlib` form takes the package as a `.tzlib`, whose manifest is inside it.
    let archive =
        matches!(published, Published::Tzlib { .. }) && tsuzuri::tzlib::is_archive(&input);
    if !archive && !input.join("Tsuzuri.toml").is_file() {
        return usage(
            DiagnosticKind::ProjectManifestMissing,
            "publish requires a Tsuzuri.toml in the package directory",
        );
    }
    // A published package must check like any library first, including the dependency orphan rule (E35).
    let mut project = match Project::load_for_tests_with_parallelism(
        &input,
        tsuzuri::parallel::Parallelism::command_line(),
    ) {
        Ok(project) => project,
        Err(error) => {
            print_source_error(&error, json);
            return ExitCode::FAILURE;
        }
    };
    project.orphan_as_dependency = true;
    if let Err(errors) = project.analyze_all() {
        print_diagnostics(&errors, &project, json);
        return ExitCode::FAILURE;
    }
    // E31: so must the sources for other targets parse, which both forms publish.
    if let Err(error) = project.parse_inactive_sources() {
        let source = project.source_for(&error);
        print_diagnostic(&error, &source.path, &source.text, json);
        return ExitCode::FAILURE;
    }
    let entry = match &published {
        Published::Commit { url, rev } => tsuzuri::fetch::publish(&input, url, rev),
        Published::Tzlib { url, built } => {
            tsuzuri::fetch::publish_tzlib(&input, &project, built.as_deref(), url)
        }
    };
    match entry {
        Ok(entry) => {
            print!("{entry}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            print_source_error(&error, json);
            ExitCode::FAILURE
        }
    }
}

/// `tsuzuri api-diff old new [--effective] [--json]`: how the public API of the package or project `new`
/// differs from `old`, one line per change on standard output. The exit status is 1 when a
/// change is breaking, and 2 for a usage error.
/// The value of `--prove-timeout`: whole seconds from 1 to 3600.
fn prove_timeout(value: &OsStr) -> Result<u64, Diagnostic> {
    value
        .to_str()
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|seconds| (1..=3600).contains(seconds))
        .ok_or_else(|| {
            command_line_error(
                DiagnosticKind::OptionInvalidValue,
                "prove timeout must be a whole number of seconds between 1 and 3600",
            )
        })
}

/// Runs the proof of A21 Phase 5 on an analyzed module and writes its lines to `out` and its
/// diagnostics to `err`. Returns whether every selected function is proved.
fn run_prove(
    project: &Project,
    module: &tsuzuri::check::CheckedModule,
    options: &tsuzuri::prove::ProveOptions,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> bool {
    let programs: Vec<(String, tsuzuri::syntax::Program)> = project
        .sources
        .iter()
        .filter(|source| source.origin == tsuzuri::check::ModuleOrigin::User)
        .filter_map(|source| {
            let mut program = tsuzuri::parser::parse(&source.text).ok()?;
            // E32: the `@ensures` lines of the declarations that the target analyzed.
            program.filter_cfg(project.target);
            Some((source.name.clone(), program))
        })
        .collect();
    let clauses = tsuzuri::prove::ensures_lines(
        programs
            .iter()
            .map(|(module, program)| (module.as_str(), program)),
    );
    let outcome = tsuzuri::prove::run_with_root(module, options, &clauses, |span| {
        project.source_for_span(span).package == project.root_package
    });
    if let Some(error) = &outcome.error {
        write_diagnostic(err, error, project.input(), "", json);
        return false;
    }
    let lines = if json { outcome.json() } else { outcome.text() };
    let _ = out.write_all(lines.as_bytes());
    for report in &outcome.reports {
        for diagnostic in &report.diagnostics {
            let source = project.source_for(diagnostic);
            write_diagnostic(err, diagnostic, &source.path, &source.text, json);
        }
    }
    outcome.proved()
}

/// `tsuzuri prove [PATH] [--function NAME]... [--prove-timeout SECONDS] [--json]` (A21).
fn prove_command(arguments: &[OsString]) -> ExitCode {
    let json = arguments.iter().any(|argument| argument == "--json");
    let usage = |message: &str| {
        print_diagnostic(
            &command_line_error(DiagnosticKind::UsageError, message),
            Path::new("<command line>"),
            "",
            json,
        );
        ExitCode::from(2)
    };
    let mut options = tsuzuri::prove::ProveOptions::default();
    let mut timeout = None;
    let mut path = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].to_str() {
            Some("--json") => {}
            Some("--function") => {
                let Some(name) = arguments.get(index + 1).and_then(|value| value.to_str()) else {
                    return usage("--function needs a function name such as Main.clamp");
                };
                options.functions.push(name.to_owned());
                index += 1;
            }
            Some("--prove-timeout") => {
                if timeout.is_some() {
                    return usage("prove timeout specified more than once");
                }
                let Some(value) = arguments.get(index + 1) else {
                    return usage("--prove-timeout needs a number of seconds");
                };
                match prove_timeout(value) {
                    Ok(seconds) => timeout = Some(seconds),
                    Err(error) => {
                        print_diagnostic(&error, Path::new("<command line>"), "", json);
                        return ExitCode::from(2);
                    }
                }
                index += 1;
            }
            _ if arguments[index].to_string_lossy().starts_with('-') => {
                return usage(
                    "usage: tsuzuri prove [PATH] [--function NAME]... [--prove-timeout SECONDS] [--json]",
                );
            }
            _ if path.is_none() => path = Some(PathBuf::from(&arguments[index])),
            _ => {
                return usage(
                    "usage: tsuzuri prove [PATH] [--function NAME]... [--prove-timeout SECONDS] [--json]",
                );
            }
        }
        index += 1;
    }
    if let Some(seconds) = timeout {
        options.timeout_seconds = seconds;
    }
    let path = path.unwrap_or_else(|| PathBuf::from("."));
    let mut project =
        match Project::load_with_parallelism(&path, tsuzuri::parallel::Parallelism::command_line())
        {
            Ok(project) => project,
            Err(error) => {
                print_source_error(&error, json);
                return ExitCode::FAILURE;
            }
        };
    let module = match project.analyze_cached_with_contracts(
        false,
        driver::AnalysisKind::Program,
        ContractMode::Prove,
    ) {
        Ok(module) => module,
        Err(errors) => {
            print_diagnostics(&errors, &project, json);
            return ExitCode::FAILURE;
        }
    };
    if run_prove(
        &project,
        &module,
        &options,
        json,
        &mut io::stdout(),
        &mut io::stderr(),
    ) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The arguments of `tsuzuri audit` (E15).
#[derive(Debug, PartialEq, Eq)]
struct AuditArguments {
    path: PathBuf,
    json: bool,
    deny_warnings: bool,
    /// What `--target` names (E31): the target whose sources are checked.
    target: Option<(Target, Option<Triple>)>,
}

/// The names that `--warn` takes, in the fixed order of D-55: `implicit-copy`,
/// `untrusted-extern` (E15), `unwrap` (NS05).
const WARNINGS: [&str; 3] = ["implicit-copy", "untrusted-extern", "unwrap"];

const AUDIT_USAGE: &str =
    "usage: tsuzuri audit [PATH] [--json] [--deny-warnings] [--target native|wasm32|wasm64|TRIPLE]";

const NOTARIZE_USAGE: &str = "usage: tsuzuri notarize Name.app --keychain-profile NAME";

/// What `tsuzuri notarize` was given (M16).
#[derive(Debug, PartialEq, Eq)]
struct NotarizeArguments {
    app: PathBuf,
    profile: String,
}

/// `tsuzuri notarize Name.app --keychain-profile NAME`: one `.app` directory and one profile name. The
/// error is a command-line diagnostic (exit status 2).
fn parse_notarize_arguments(arguments: &[OsString]) -> Result<NotarizeArguments, Diagnostic> {
    let usage = |message: String| command_line_error(DiagnosticKind::UsageError, message);
    let (mut app, mut profile) = (None, None);
    let mut paths_only = false;
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        match argument.to_str() {
            Some("--") if !paths_only => paths_only = true,
            Some("--keychain-profile") if !paths_only => {
                if profile.is_some() {
                    return Err(command_line_error(
                        DiagnosticKind::DuplicateOption,
                        "--keychain-profile may be given once",
                    ));
                }
                match rest.next().and_then(|value| value.to_str()) {
                    Some(value) if !value.is_empty() && !value.starts_with('-') => {
                        profile = Some(value.to_owned());
                    }
                    _ => {
                        return Err(command_line_error(
                            DiagnosticKind::OptionMissingValue,
                            "--keychain-profile needs the name of a keychain profile",
                        ));
                    }
                }
            }
            _ if !paths_only && argument.to_string_lossy().starts_with('-') => {
                return Err(usage(format!(
                    "unknown notarize option '{}'; {NOTARIZE_USAGE}",
                    argument.to_string_lossy()
                )));
            }
            _ => {
                if app.replace(PathBuf::from(argument)).is_some() {
                    return Err(usage(format!(
                        "notarize takes one .app bundle; {NOTARIZE_USAGE}"
                    )));
                }
            }
        }
    }
    let Some(app) = app else {
        return Err(usage(format!(
            "notarize takes one .app bundle; {NOTARIZE_USAGE}"
        )));
    };
    let Some(profile) = profile else {
        return Err(usage(
            "notarize needs --keychain-profile NAME; create the profile once with xcrun notarytool store-credentials".to_owned(),
        ));
    };
    if app.extension() != Some(std::ffi::OsStr::new("app")) || !app.is_dir() {
        return Err(usage(format!(
            "'{}' is not an .app directory; notarize takes the bundle that build --emit app wrote",
            app.display()
        )));
    }
    Ok(NotarizeArguments { app, profile })
}

/// `tsuzuri notarize` (M16): checks, submits and staples a bundle; see `tsuzuri::notarize`. The exit
/// status is 2 for a usage error or a host that is not macOS, and 1 for a bundle that is not ready, a
/// rejected submission or a failing tool.
fn notarize_command(arguments: &[OsString]) -> ExitCode {
    let report = |error: &Diagnostic, code: u8| {
        print_diagnostic(error, Path::new("<command line>"), "", false);
        ExitCode::from(code)
    };
    if !cfg!(target_os = "macos") {
        return report(
            &command_line_error(
                DiagnosticKind::OptionUnsupportedPlatform,
                "notarize needs a macOS host with the Xcode Command Line Tools",
            ),
            EXIT_USAGE,
        );
    }
    let arguments = match parse_notarize_arguments(arguments) {
        Ok(arguments) => arguments,
        Err(error) => return report(&error, EXIT_USAGE),
    };
    match tsuzuri::notarize::notarize(&arguments.app, &arguments.profile) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(error) => report(&error, 1),
    }
}

/// `tsuzuri audit [PATH] [--json] [--deny-warnings] [--target TARGET]`: the arguments, or the
/// usage error, which reports an unknown target as `check` does (E31).
fn parse_audit_arguments(arguments: &[OsString]) -> Result<AuditArguments, Diagnostic> {
    let usage = || command_line_error(DiagnosticKind::AuditUsage, AUDIT_USAGE);
    let mut parsed = AuditArguments {
        path: PathBuf::from("."),
        json: false,
        deny_warnings: false,
        target: None,
    };
    let mut path = None;
    let mut paths_only = false;
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--") if !paths_only => paths_only = true,
            Some("--target") if !paths_only => {
                let name = arguments
                    .next()
                    .and_then(|name| name.to_str())
                    .ok_or_else(usage)?;
                let target = tsuzuri::target::parse_target(name).map_err(|message| {
                    command_line_error(DiagnosticKind::UnknownTarget, message)
                })?;
                if parsed.target.replace(target).is_some() {
                    return Err(usage());
                }
            }
            Some("--json") if !paths_only => {
                if std::mem::replace(&mut parsed.json, true) {
                    return Err(usage());
                }
            }
            Some("--deny-warnings") if !paths_only => {
                if std::mem::replace(&mut parsed.deny_warnings, true) {
                    return Err(usage());
                }
            }
            _ if !paths_only && argument.to_string_lossy().starts_with('-') => return Err(usage()),
            _ => {
                if path.replace(PathBuf::from(argument)).is_some() {
                    return Err(usage());
                }
            }
        }
    }
    if let Some(path) = path {
        parsed.path = path;
    }
    Ok(parsed)
}

/// `tsuzuri audit` (E15): the capabilities and extern functions of each package of the project,
/// on standard output; `E1036` and `W1010` on standard error. The exit status is 1 for a denied
/// use, an untrusted extern function under `--deny-warnings` or a project that does not compile,
/// and 2 for a usage error.
fn audit_command(arguments: &[OsString]) -> ExitCode {
    let arguments = match parse_audit_arguments(arguments) {
        Ok(parsed) => parsed,
        Err(error) => {
            let json = arguments.iter().any(|argument| argument == "--json");
            print_diagnostic(&error, Path::new("<command line>"), "", json);
            return ExitCode::from(2);
        }
    };
    let json = arguments.json;
    let cli_par = tsuzuri::parallel::Parallelism::command_line();
    // E28, GA37: a `.tzlib` and a package directory without `Main.tz` have no entry.
    let is_archive = tsuzuri::tzlib::is_archive(&arguments.path);
    let kind = Project::analysis_kind_for_check(&arguments.path, false);
    // E31: the sources of the named target are checked, and the others are read for their
    // extern declarations.
    let target = arguments
        .target
        .map_or_else(TargetProfile::host, |(target, triple)| {
            TargetProfile::from_target(target, triple)
        });
    let loaded = Project::load_for_target(&arguments.path, kind, target, cli_par);
    let mut project = match loaded {
        Ok(project) => project,
        Err(error) => {
            print_source_error(&error, json);
            return ExitCode::FAILURE;
        }
    };
    project.orphan_as_dependency = is_archive;
    let module = match project.analyze_cached(true, kind) {
        Ok(module) => module,
        Err(errors) => {
            print_diagnostics(&errors, &project, json);
            return ExitCode::FAILURE;
        }
    };
    // Without a manifest the root package is named after its directory, or after the file.
    let name = if arguments.path.is_dir() {
        std::fs::canonicalize(&arguments.path)
            .ok()
            .and_then(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_default()
    } else {
        arguments
            .path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let (report, diagnostics) = match project.audit(&module, &name) {
        Ok(audit) => audit,
        Err(error) => {
            let source = project.source_for(&error);
            print_diagnostic(&error, &source.path, &source.text, json);
            return ExitCode::FAILURE;
        }
    };
    print!(
        "{}",
        if json {
            report.render_json(arguments.deny_warnings)
        } else {
            report.render_text()
        }
    );
    let set = tsuzuri::diagnostic::DiagnosticSet::from_diagnostics(diagnostics, 0);
    print_diagnostics(&set, &project, json);
    ExitCode::from(report.exit_code(arguments.deny_warnings) as u8)
}

fn api_diff_command(arguments: &[OsString]) -> ExitCode {
    let json_flag = arguments
        .iter()
        .take_while(|argument| *argument != "--")
        .any(|argument| *argument == "--json");
    let mut json = false;
    let mut effective = false;
    let mut target = None;
    let mut paths = Vec::new();
    let mut paths_only = false;
    let mut valid = true;
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--") if !paths_only => paths_only = true,
            Some("--json") if !paths_only => {
                valid &= !json;
                json = true;
            }
            Some("--effective") if !paths_only => {
                valid &= !effective;
                effective = true;
            }
            Some("--target") if !paths_only => {
                let Some(name) = arguments.next().and_then(|name| name.to_str()) else {
                    return api_diff_usage(json_flag);
                };
                match tsuzuri::target::parse_target(name) {
                    Ok(parsed) => {
                        valid &= target.replace(parsed).is_none();
                    }
                    Err(message) => {
                        print_diagnostic(
                            &command_line_error(DiagnosticKind::UnknownTarget, message),
                            Path::new("<command line>"),
                            "",
                            json_flag,
                        );
                        return ExitCode::from(2);
                    }
                }
            }
            _ if !paths_only && argument.to_string_lossy().starts_with('-') => valid = false,
            _ => paths.push(PathBuf::from(argument)),
        }
    }
    let [old, new] = paths.as_slice() else {
        return api_diff_usage(json);
    };
    if !valid {
        return api_diff_usage(json);
    }
    if effective && let Some(code) = invalid_thread_setting(&mut io::stderr(), json) {
        return ExitCode::from(code);
    }
    let load_project = |input: &Path, profile: TargetProfile| {
        let cli_par = tsuzuri::parallel::Parallelism::command_line();
        if effective {
            Project::load_for_docs_for_target(input, profile, cli_par)
        } else {
            Project::load_for_api_for_target(input, profile, cli_par)
        }
    };
    let compute_api = |project: &Project| {
        if effective {
            tsuzuri::api_diff::effective_api(project)
        } else {
            tsuzuri::api_diff::api(project)
        }
    };
    let report = if let Some((kind, triple)) = target {
        let profile = TargetProfile::from_target(kind, triple);
        let mut apis = Vec::new();
        for input in [old, new] {
            let project = match load_project(input, profile) {
                Ok(project) => project,
                Err(error) => {
                    print_source_error(&error, json);
                    return ExitCode::FAILURE;
                }
            };
            match compute_api(&project) {
                Ok(api) => apis.push(api),
                Err(error) => {
                    let source = project.source_for(&error);
                    print_diagnostic(&error, &source.path, &source.text, json);
                    return ExitCode::FAILURE;
                }
            }
        }
        tsuzuri::api_diff::compare(&apis[0], &apis[1])
    } else {
        let host = TargetProfile::host();
        let old_host = match load_project(old, host) {
            Ok(project) => project,
            Err(error) => {
                print_source_error(&error, json);
                return ExitCode::FAILURE;
            }
        };
        let new_host = match load_project(new, host) {
            Ok(project) => project,
            Err(error) => {
                print_source_error(&error, json);
                return ExitCode::FAILURE;
            }
        };
        if old_host.cache_target.is_none() && new_host.cache_target.is_none() {
            let old_api = match compute_api(&old_host) {
                Ok(api) => api,
                Err(error) => {
                    let source = old_host.source_for(&error);
                    print_diagnostic(&error, &source.path, &source.text, json);
                    return ExitCode::FAILURE;
                }
            };
            let new_api = match compute_api(&new_host) {
                Ok(api) => api,
                Err(error) => {
                    let source = new_host.source_for(&error);
                    print_diagnostic(&error, &source.path, &source.text, json);
                    return ExitCode::FAILURE;
                }
            };
            tsuzuri::api_diff::compare(&old_api, &new_api)
        } else {
            let mut old_apis = std::collections::BTreeMap::new();
            let mut new_apis = std::collections::BTreeMap::new();
            let mut per_profile = Vec::new();
            let mut old_host = Some(old_host);
            let mut new_host = Some(new_host);
            for profile in TargetProfile::ALL {
                let old_project = if profile == host
                    && let Some(project) = old_host.take()
                {
                    project
                } else {
                    match load_project(old, profile) {
                        Ok(project) => project,
                        Err(error) => {
                            print_source_error(&error, json);
                            return ExitCode::FAILURE;
                        }
                    }
                };
                let new_project = if profile == host
                    && let Some(project) = new_host.take()
                {
                    project
                } else {
                    match load_project(new, profile) {
                        Ok(project) => project,
                        Err(error) => {
                            print_source_error(&error, json);
                            return ExitCode::FAILURE;
                        }
                    }
                };
                let old_sig = match tsuzuri::api_diff::target_signature(&old_project, effective) {
                    Ok(sig) => sig,
                    Err(error) => {
                        let source = old_project.source_for(&error);
                        print_diagnostic(&error, &source.path, &source.text, json);
                        return ExitCode::FAILURE;
                    }
                };
                let new_sig = match tsuzuri::api_diff::target_signature(&new_project, effective) {
                    Ok(sig) => sig,
                    Err(error) => {
                        let source = new_project.source_for(&error);
                        print_diagnostic(&error, &source.path, &source.text, json);
                        return ExitCode::FAILURE;
                    }
                };
                if let std::collections::btree_map::Entry::Vacant(slot) =
                    old_apis.entry(old_sig.clone())
                {
                    match compute_api(&old_project) {
                        Ok(api) => {
                            slot.insert(api);
                        }
                        Err(error) => {
                            let source = old_project.source_for(&error);
                            print_diagnostic(&error, &source.path, &source.text, json);
                            return ExitCode::FAILURE;
                        }
                    }
                }
                if let std::collections::btree_map::Entry::Vacant(slot) =
                    new_apis.entry(new_sig.clone())
                {
                    match compute_api(&new_project) {
                        Ok(api) => {
                            slot.insert(api);
                        }
                        Err(error) => {
                            let source = new_project.source_for(&error);
                            print_diagnostic(&error, &source.path, &source.text, json);
                            return ExitCode::FAILURE;
                        }
                    }
                }
                per_profile.push((
                    profile,
                    tsuzuri::api_diff::compare(&old_apis[&old_sig], &new_apis[&new_sig]),
                ));
            }
            tsuzuri::api_diff::merge_reports(per_profile)
        }
    };
    print!(
        "{}",
        if json {
            report.render_json()
        } else {
            report.render_text()
        }
    );
    if report.breaking() > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn api_diff_usage(json: bool) -> ExitCode {
    print_diagnostic(
        &Diagnostic::of(
            DiagnosticKind::UsageError,
            "usage: tsuzuri api-diff old new [--target native|wasm32|wasm64|TRIPLE] [--effective] [--json]; old and new are two directories or files",
            Span::default(),
        ),
        Path::new("<command line>"),
        "",
        json,
    );
    ExitCode::from(2)
}

/// `tsuzuri guide`: the guide for AI agents (G21), on standard output. The exit status is 2 for a
/// usage error and 1 when `--agents` or `--llms-txt` finds no readable manifest.
fn guide_command(arguments: &[OsString]) -> ExitCode {
    use tsuzuri::guide::{self, Action, Values};
    let words: Vec<String> = arguments
        .iter()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let json = words.iter().any(|word| word == "--json");
    let error = |diagnostic: &Diagnostic, code: u8| {
        print_diagnostic(diagnostic, Path::new("<command line>"), "", json);
        ExitCode::from(code)
    };
    let invocation = match guide::parse_arguments(&words) {
        Ok(invocation) => invocation,
        Err(diagnostic) => return error(&diagnostic, 2),
    };
    let text = match &invocation.action {
        Action::List if json => guide::list_json(),
        Action::List => guide::list_text(),
        Action::Agents(directory) | Action::LlmsTxt(directory) => {
            let (name, namespace) = match guide::project_values(Path::new(directory)) {
                Ok(values) => values,
                Err(diagnostic) => return error(&diagnostic, 1),
            };
            let values = Values {
                name: &name,
                namespace: &namespace,
                version: env!("CARGO_PKG_VERSION"),
            };
            if matches!(invocation.action, Action::Agents(_)) {
                guide::agents_md(&values)
            } else {
                guide::llms_txt(&values)
            }
        }
        action => match guide::render(action) {
            Ok(rendered) if json => guide::json_text(&rendered),
            Ok(rendered) => rendered.text,
            Err(diagnostic) => return error(&diagnostic, 2),
        },
    };
    print!("{text}");
    ExitCode::SUCCESS
}

/// `tsuzuri explain TARGET [--json]` and `tsuzuri explain --catalog [--json]`: the explanation of a
/// diagnostic kind or code, or the list of every kind, on standard output. The exit status is 2
/// for a usage error and for a target that is neither a kind nor a code.
fn explain_command(arguments: &[OsString]) -> ExitCode {
    use tsuzuri::explain::{self, Target};
    let mut json = false;
    let mut catalog = false;
    let mut unknown = None;
    let mut targets = Vec::new();
    for argument in arguments {
        let text = argument.to_string_lossy();
        match text.as_ref() {
            "--json" => json = true,
            "--catalog" => catalog = true,
            option if option.starts_with('-') => {
                unknown.get_or_insert_with(|| option.to_string());
            }
            _ => targets.push(text.into_owned()),
        }
    }
    let error = |kind: DiagnosticKind, message: String| {
        print_diagnostic(
            &Diagnostic::of(kind, message, Span::default()),
            Path::new("<command line>"),
            "",
            json,
        );
        ExitCode::from(2)
    };
    if let Some(option) = unknown {
        return error(
            DiagnosticKind::UnknownOption,
            format!("unknown option '{option}'; use --help"),
        );
    }
    if catalog {
        if !targets.is_empty() {
            return error(
                DiagnosticKind::OptionConflict,
                "--catalog cannot be combined with a target; list the kinds, or explain one"
                    .to_string(),
            );
        }
        print!("{}", explain::render_catalog(json));
        return ExitCode::SUCCESS;
    }
    let [target] = targets.as_slice() else {
        return error(
            DiagnosticKind::UsageError,
            "usage: tsuzuri explain TARGET [--json] | tsuzuri explain --catalog [--json]"
                .to_string(),
        );
    };
    match explain::resolve(target) {
        Ok(Target::Kind(kind)) => print!("{}", explain::render_kind(kind, json)),
        Ok(Target::Code(code)) => print!("{}", explain::render_code(code, json)),
        Err(candidates) => {
            return error(
                DiagnosticKind::UnknownExplainTarget,
                explain::unknown_target_message(target, &candidates),
            );
        }
    }
    ExitCode::SUCCESS
}

/// `tsuzuri fix [--applicability certain|likely|maybe] [--dry-run] [--json] PATH` applies the fixes
/// of the diagnostics (G24). The exit status is 2 for a usage error.
fn fix_command(arguments: &[OsString]) -> ExitCode {
    let json = arguments
        .iter()
        .take_while(|argument| *argument != "--")
        .any(|argument| argument == "--json");
    let arguments = match tsuzuri::fix::parse_arguments(arguments) {
        Ok(arguments) => arguments,
        Err(error) => {
            print_diagnostic(&error, Path::new("<command line>"), "", json);
            return ExitCode::from(2);
        }
    };
    if let Some(code) = invalid_thread_setting(&mut io::stderr(), json) {
        return ExitCode::from(code);
    }
    let mut project = match Project::load_for_target(
        &arguments.input,
        Project::analysis_kind_for_check(&arguments.input, false),
        TargetProfile::host(),
        tsuzuri::parallel::Parallelism::command_line(),
    ) {
        Ok(project) => project,
        Err(error) => {
            print_source_error(&error, json);
            return ExitCode::FAILURE;
        }
    };
    match tsuzuri::fix::execute(&mut project, &arguments) {
        Ok(done) => {
            print!("{}", done.stdout);
            if let Some(remaining) = done.remaining {
                print_diagnostics(&remaining.errors, &project, json);
                let warnings =
                    tsuzuri::diagnostic::DiagnosticSet::from_diagnostics(remaining.warnings, 0);
                print_diagnostics(&warnings, &project, json);
            }
            ExitCode::from(done.exit)
        }
        Err(error) => {
            print_source_error(&error, json);
            ExitCode::from(if error.diagnostic.code == "E2000" {
                2
            } else {
                1
            })
        }
    }
}

/// `tsuzuri bindgen header.h -o Module.tz` or `tsuzuri bindgen --winmd FILE --api LIST -o DIR`:
/// writes generated module(s) and reports each skipped declaration as a W2002 warning.
fn bindgen_command(arguments: &[OsString]) -> ExitCode {
    let json = arguments
        .iter()
        .take_while(|argument| *argument != "--")
        .any(|argument| argument == "--json");
    let command = match tsuzuri::bindgen::parse_command(arguments) {
        Ok(command) => command,
        Err(message) => {
            print_diagnostic(
                &command_line_error(DiagnosticKind::BindgenArgumentError, message),
                Path::new("<command line>"),
                "",
                json,
            );
            return ExitCode::from(2);
        }
    };
    let (warning_path, result) = match &command {
        tsuzuri::bindgen::BindgenCommand::Header(args) => (&args.header, driver::bindgen(args)),
        tsuzuri::bindgen::BindgenCommand::Winmd(args) => (&args.api, driver::bindgen_winmd(args)),
        // `--objc` (M07): each `W2002` is shown at its own header.
        tsuzuri::bindgen::BindgenCommand::Objc(args) => {
            let warnings = match driver::bindgen_objc(args) {
                Ok(warnings) => warnings,
                Err(error) => {
                    print_source_error(&error, json);
                    return ExitCode::FAILURE;
                }
            };
            let limit = tsuzuri::diagnostic::MAX_REPORTED_ERRORS;
            for (index, warning) in warnings.iter().take(limit).enumerate() {
                if index != 0 && !json {
                    eprintln!();
                }
                print_diagnostic(&warning.diagnostic, &warning.path, &warning.source, json);
            }
            if warnings.len() > limit {
                let note = format!("{} more warnings not shown", warnings.len() - limit);
                if json {
                    eprintln!(
                        "{{\"severity\":\"note\",\"message\":{}}}",
                        json_string(&note)
                    );
                } else {
                    eprintln!("\nwarning: {note}");
                }
            }
            return ExitCode::SUCCESS;
        }
    };
    match result {
        Ok((source, warnings)) => {
            let warnings = tsuzuri::diagnostic::DiagnosticSet::from_diagnostics(warnings, 0);
            for (index, warning) in warnings.diagnostics.iter().enumerate() {
                if index != 0 && !json {
                    eprintln!();
                }
                print_diagnostic(warning, warning_path, &source, json);
            }
            if let Some(note) = warnings.omission_note() {
                if json {
                    eprintln!(
                        "{{\"severity\":\"note\",\"message\":{}}}",
                        json_string(&note)
                    );
                } else {
                    eprintln!("\nwarning: {note}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            print_source_error(&error, json);
            ExitCode::FAILURE
        }
    }
}

const REPL_USAGE: &str =
    "repl takes no paths; supported options are -O0 to -O3, --cpu, --no-cache, and --timeout";
const REPL_TIMEOUT: &str = "--timeout requires whole seconds from 0 to 3600";

/// `tsuzuri repl [-O0|-O1|-O2|-O3] [--cpu generic|native] [--no-cache] [--timeout SECONDS]`.
fn parse_repl_arguments(arguments: &[OsString]) -> Result<tsuzuri::repl::ReplOptions, Diagnostic> {
    let mut options = tsuzuri::repl::ReplOptions::default();
    let mut seen = BTreeSet::new();
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let option = match argument.to_str() {
            Some("--target") => {
                return Err(command_line_error(
                    DiagnosticKind::OptionRequiresBuild,
                    "repl supports only the native target; build WebAssembly with 'tsuzuri build --target wasm32'",
                ));
            }
            Some(level @ ("-O0" | "-O1" | "-O2" | "-O3")) => {
                if let Some(level) = OptLevel::from_flag(level) {
                    options.build.optimization = level;
                }
                "optimization"
            }
            Some("--cpu") => {
                options.build.cpu = match rest.next().and_then(|value| value.to_str()) {
                    Some("generic") => Cpu::Generic,
                    Some("native") => Cpu::Native,
                    _ => {
                        return Err(command_line_error(
                            DiagnosticKind::OptionInvalidValue,
                            "CPU tuning must be 'generic' or 'native'",
                        ));
                    }
                };
                "CPU tuning"
            }
            Some("--no-cache") => {
                options.build.cache = false;
                "no-cache"
            }
            Some("--timeout") => {
                let seconds = rest
                    .next()
                    .and_then(|value| value.to_str())
                    .filter(|value| {
                        !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
                    })
                    .and_then(|value| value.parse::<u64>().ok())
                    .filter(|seconds| *seconds <= 3600)
                    .ok_or_else(|| {
                        command_line_error(DiagnosticKind::OptionInvalidValue, REPL_TIMEOUT)
                    })?;
                options.timeout = (seconds != 0).then(|| std::time::Duration::from_secs(seconds));
                "timeout"
            }
            _ => return Err(command_line_error(DiagnosticKind::UsageError, REPL_USAGE)),
        };
        if !seen.insert(option) {
            return Err(command_line_error(
                DiagnosticKind::DuplicateOption,
                format!("{option} specified more than once"),
            ));
        }
    }
    Ok(options)
}

/// `tsuzuri repl`: evaluates the inputs on stdin until `:quit` or its end (G13).
fn repl_command(arguments: &[OsString]) -> ExitCode {
    let options = match parse_repl_arguments(arguments) {
        Ok(options) => options,
        Err(error) => {
            print_diagnostic(&error, Path::new("<command line>"), "", false);
            return ExitCode::from(2);
        }
    };
    let input = std::io::stdin();
    let interactive = std::io::IsTerminal::is_terminal(&input);
    match tsuzuri::repl::run(
        options,
        input.lock(),
        std::io::stdout().lock(),
        std::io::stderr(),
        interactive,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            print_diagnostic(
                &Diagnostic::of(
                    DiagnosticKind::ReplStreamFailure,
                    format!("cannot read or write the REPL's standard streams: {error}"),
                    Span::default(),
                ),
                Path::new("<repl>"),
                "",
                false,
            );
            ExitCode::FAILURE
        }
    }
}

const SCRIPT_FILE: &str =
    "script needs a source file: tsuzuri script [options] FILE [arguments...]";
const SCRIPT_OPTIONS: &str = "script accepts -O0 to -O3, --cpu, --no-cache, --json, --deny-warnings, --warn, --contracts, --link, -l, -L, --framework, -F, and --rpath before the file";

/// Splits `tsuzuri script [options] FILE [arguments...]` into the arguments of
/// `tsuzuri run [options] -- FILE` and the program's arguments: everything after FILE,
/// unchanged, so that a script's own options never reach the compiler.
fn script_arguments(arguments: &[OsString]) -> Result<(Vec<OsString>, Vec<OsString>), Diagnostic> {
    let mut run = vec![OsString::from("run")];
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let file = match argument.to_str() {
            Some("--") => match rest.next() {
                Some(file) => file,
                None => break,
            },
            Some("-h" | "--help" | "-O0" | "-O1" | "-O2" | "-O3" | "--no-cache" | "--json")
            | Some("--deny-warnings") => {
                run.push(argument.clone());
                continue;
            }
            Some(
                option @ ("--cpu" | "--warn" | "--link" | "-l" | "-L" | "--framework" | "-F"
                | "--rpath" | "--contracts"),
            ) => {
                run.push(argument.clone());
                run.push(
                    rest.next()
                        .ok_or_else(|| {
                            command_line_error(
                                DiagnosticKind::OptionMissingValue,
                                format!("{option} needs a value"),
                            )
                        })?
                        .clone(),
                );
                continue;
            }
            Some(option) if option.starts_with('-') => {
                return Err(command_line_error(
                    DiagnosticKind::UsageError,
                    SCRIPT_OPTIONS,
                ));
            }
            _ => argument,
        };
        run.extend([OsString::from("--"), file.clone()]);
        return Ok((run, rest.cloned().collect()));
    }
    if run
        .iter()
        .any(|argument| argument == "-h" || argument == "--help")
    {
        return Ok((run, Vec::new()));
    }
    Err(command_line_error(DiagnosticKind::UsageError, SCRIPT_FILE))
}

/// Whether the options before a script's file ask for JSON diagnostics. Option values and the
/// program's own arguments after the file do not count, so `--cpu native --json` does.
fn script_json(arguments: &[OsString]) -> bool {
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        match argument.to_str() {
            Some("--json") => return true,
            Some(
                "--cpu" | "--warn" | "--link" | "-l" | "-L" | "--framework" | "-F" | "--rpath"
                | "--contracts",
            ) => {
                rest.next();
            }
            Some(option) if option.starts_with('-') && option != "--" => {}
            _ => return false,
        }
    }
    false
}

/// The help text, ending with the targets of `--target TRIPLE` as the compiler's table has them.
fn help() -> String {
    format!(
        "{HELP}\n\nTRIPLE (64-bit native targets only; 32-bit ones are not supported):\n  {}",
        Triple::names().replace(", ", "\n  ")
    )
}

fn main() -> ExitCode {
    let mut time_passes = tsuzuri::timings::Report::start();
    let raw: Vec<_> = env::args_os().skip(1).collect();
    if raw.is_empty() {
        eprintln!("{}", help());
        return ExitCode::from(2);
    }
    // `tsuzuri script` is `tsuzuri run` of one file; the program's arguments are set aside first.
    let (raw, program_arguments) = if raw.first().is_some_and(|command| *command == "script") {
        match script_arguments(&raw[1..]) {
            Ok((run, program)) => (run, Some(program)),
            Err(error) => {
                print_diagnostic(
                    &error,
                    Path::new("<command line>"),
                    "",
                    script_json(&raw[1..]),
                );
                return ExitCode::from(2);
            }
        }
    } else {
        (raw, None)
    };
    let flags: Vec<_> = raw
        .iter()
        .take_while(|argument| *argument != "--")
        .collect();
    if flags
        .iter()
        .any(|argument| *argument == "--help" || *argument == "-h")
    {
        println!("{}", help());
        return ExitCode::SUCCESS;
    }
    if raw.len() == 1 && raw[0] == "--version" {
        println!("tsuzuri {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if raw.len() == 2 && raw[0] == "toolchain" && raw[1] == "info" {
        print!("{}", toolchain_info());
        return ExitCode::SUCCESS;
    }
    if raw.first().is_some_and(|command| *command == "new") {
        return new_project(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "fetch") {
        return fetch_dependencies(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "publish") {
        return publish_package(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "api-diff") {
        return api_diff_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "find") {
        return find_command::find_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "prove") {
        return prove_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "audit") {
        return audit_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "notarize") {
        return notarize_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "mcp") {
        return mcp_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "kg") {
        return kg_command::kg_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "explain") {
        return explain_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "guide") {
        return guide_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "fix") {
        return fix_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "bindgen") {
        return bindgen_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "repl") {
        if let Some(code) = invalid_thread_setting(&mut io::stderr(), false) {
            return ExitCode::from(code);
        }
        return repl_command(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "watch") {
        time_passes.disarm();
        return watch_main(&raw[1..]);
    }
    if raw.first().is_some_and(|command| *command == "serve") {
        time_passes.disarm();
        return serve_main(&raw[1..]);
    }
    let fast_exit = if raw.first().is_some_and(|command| *command == "lsp") {
        None
    } else {
        Some(tsuzuri::resident::FastExitScope::enter())
    };
    let code = cli(
        &raw,
        program_arguments.as_deref(),
        &mut io::stdout(),
        &mut io::stderr(),
    );
    drop(time_passes);
    let _ = io::stdout().flush();
    let _ = io::stderr().flush();
    if let Some(scope) = fast_exit {
        scope.finish_and_forget();
    }
    ExitCode::from(code)
}

/// Runs the command line `raw` that is a project command: everything after the commands that need
/// no project (`--help`, `new`, `repl`, ...), from `parse_arguments` on. Its diagnostics and
/// warnings go to `err`. `out` is the stream of the result that a command prints: `check` prints
/// only its `--report`, `build` prints none, and `test`, `bench`, `fmt`, and `run` write to the
/// process's own standard output, so a caller that captures `out` serves `check` and `build` only.
fn cli(
    raw: &[OsString],
    program_arguments: Option<&[OsString]>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let json = raw
        .iter()
        .take_while(|argument| *argument != "--")
        .any(|argument| argument == "--json");
    let arguments = match parse_arguments(raw) {
        Ok(arguments) => arguments,
        Err(error) => {
            write_diagnostic(err, &error, Path::new("<command line>"), "", json);
            return EXIT_USAGE;
        }
    };
    if arguments.action != Action::Fmt
        && let Some(code) = invalid_thread_setting(err, json)
    {
        return code;
    }
    let _cli_parallel = tsuzuri::parallel::CommandLineScope::enter();
    // G27: the knowledge graph of check, build, run and test (not of a script). The settings are
    // checked before any source is read.
    // `test --doc` analyzes the package to run its doc examples; it writes no knowledge graph.
    let default_kg_enabled =
        arguments.action == Action::Check || arguments.options.optimization == OptLevel::O0;
    let kg_settings = if matches!(
        arguments.action,
        Action::Check | Action::Build | Action::Run | Action::Test
    ) && program_arguments.is_none()
        && !arguments.test_doc
    {
        match tsuzuri::kg::settings::resolve(
            &arguments.kg,
            env::var_os("TSUZURI_KG").as_deref(),
            env::var_os("TSUZURI_KG_DIR").as_deref(),
        ) {
            Ok(settings) => Some(settings.with_default_enabled(default_kg_enabled)),
            Err(error) => {
                write_diagnostic(err, &error, Path::new("<command line>"), "", json);
                return EXIT_USAGE;
            }
        }
    } else {
        None
    };
    if arguments.affected.is_some()
        && kg_settings
            .as_ref()
            .is_some_and(|settings| settings.mode == tsuzuri::kg::settings::KgMode::Off)
    {
        write_diagnostic(
            err,
            &command_line_error(
                DiagnosticKind::OptionInvalidForCommand,
                "--affected needs the KG; remove --no-kg or TSUZURI_KG=0",
            ),
            Path::new("<command line>"),
            "",
            json,
        );
        return EXIT_USAGE;
    }
    if arguments.action == Action::Lsp {
        return tsuzuri::lsp::serve(io::stdin(), out, err) as u8;
    }
    if arguments.action == Action::Fmt {
        return run_formatter(&arguments);
    }
    // A build server that runs this project takes the command, and gives back what it printed.
    // A process that is one itself (`watch`, `serve`) never asks.
    if !arguments.no_server
        && matches!(arguments.action, Action::Check | Action::Build)
        && !tsuzuri::resident::is_active()
        && let Some(response) = tsuzuri::server::request(&arguments.input, raw)
    {
        tsuzuri::timings::silence_report();
        let _ = out.write_all(response.stdout.as_bytes());
        let _ = err.write_all(response.stderr.as_bytes());
        return response.exit;
    }
    // E28: `check` and `doc` take a `.tzlib` (as `api-diff` and `audit` do); the commands that
    // make a program take the sources of an application, which names the file in [dependencies].
    let archive = tsuzuri::tzlib::is_archive(&arguments.input);
    if archive && !matches!(arguments.action, Action::Check | Action::Doc) {
        write_diagnostic(
            err,
            &command_line_error(
                DiagnosticKind::InputExtensionInvalid,
                "a .tzlib is an input of check, doc, api-diff, audit, and publish only; to build with it, name it in [dependencies] as { path = \"...\" }",
            ),
            &arguments.input,
            "",
            json,
        );
        return EXIT_FAILURE;
    }
    // A package is read whole, without an entry: `--emit tzlib` writes one, and a `.tzlib` is one.
    let package =
        archive || (arguments.action == Action::Build && arguments.options.emit == Emit::Tzlib);
    // E28: `--no-cache` keeps the `.tzlib` dependencies out of the package store.
    let _in_memory = tsuzuri::tzlib::InMemoryScope::enter(!arguments.options.cache);
    let load_time = tsuzuri::timings::Phase::start("load");
    let cli_par = tsuzuri::parallel::Parallelism::command_line();
    // E31: the `[sources]` of each package give the sources of the command's target.
    let target = TargetProfile::from_target(arguments.options.target, arguments.options.triple);
    let load = |kind| Project::load_for_target(&arguments.input, kind, target, cli_par);
    let loaded = if arguments.test_doc {
        load(driver::AnalysisKind::Docs)
    } else if matches!(arguments.action, Action::Test | Action::Bench)
        || (package && arguments.action != Action::Doc)
    {
        load(driver::AnalysisKind::Tests)
    } else if arguments.action == Action::Doc {
        load(driver::AnalysisKind::Docs)
    } else if program_arguments.is_some() {
        Project::load_script(&arguments.input)
    } else if arguments.action == Action::Check {
        load(Project::analysis_kind_for_check(&arguments.input, false))
    } else {
        load(driver::AnalysisKind::Program)
    };
    drop(load_time);
    let mut project = match loaded {
        Ok(project) => project,
        Err(error) => {
            write_source_error(err, &error, arguments.json);
            return EXIT_FAILURE;
        }
    };
    // E35: enforce the dependency orphan-instance rule when packaging (`--emit tzlib`) or
    // checking a `.tzlib` archive (not `doc`, and not directory `check`/`build`/`run`/`test`).
    project.orphan_as_dependency = package && arguments.action != Action::Doc;
    let mut project = tsuzuri::resident::DeferDrop::new(project);
    // E31, GA43: a `check`, `build`, `run`, or `test` for another target than the machine's own
    // writes no knowledge graph by default when `[sources]` or `@cfg` makes sources depend on the
    // target, so that the graph keeps describing the machine's own target (`--kg` overrides this).
    let publish_head = kg_settings
        .as_ref()
        .is_some_and(|settings| settings.mode == tsuzuri::kg::settings::KgMode::On)
        || project.cache_target.is_none()
        || project.target == TargetProfile::host();
    let kg_settings = kg_settings.filter(|_| publish_head);
    let mut arguments = arguments;
    arguments.options = arguments
        .options
        .with_manifest_wasm(project.wasm)
        .with_manifest_macos(&project.macos);
    if windows_apply(arguments.action) {
        arguments.options = arguments.options.with_manifest_windows(&project.windows);
    }
    // Command-line values were validated during parsing, so only manifest values can fail here.
    if let Err(mut error) = arguments.options.validate() {
        // The diagnostic keeps its code and kind; the message names where the setting came from.
        error.message = format!(
            "{} (after applying the root package's [wasm])",
            error.message
        );
        error.span = Span::default();
        write_diagnostic(err, &error, Path::new("Tsuzuri.toml"), "", arguments.json);
        return EXIT_FAILURE;
    }
    let kind = match arguments.action {
        Action::Test if arguments.test_doc => driver::AnalysisKind::Docs,
        // bench loads the same sources as test (`Project::load_for_tests`).
        Action::Test | Action::Bench => driver::AnalysisKind::Tests,
        Action::Doc => driver::AnalysisKind::Docs,
        Action::Check => Project::analysis_kind_for_check(&arguments.input, false),
        // As does a package (E28).
        _ if package => driver::AnalysisKind::Tests,
        _ => driver::AnalysisKind::Program,
    };
    // G28: a BASE of `test --affected` that is a graph directory is read whole before this command
    // publishes its own graph, which can replace it (`--affected target/tz/kg`).
    let affected_base = arguments
        .affected
        .as_deref()
        .filter(|_| arguments.action == Action::Test)
        .and_then(base_graph);
    // The manifest's [native] inputs come first and apply only where the command line's would;
    // macOS framework/rpath keys in Tsuzuri.toml are dropped on non-Mach-O targets (M20 D7).
    let links = if links_apply(arguments.action, &arguments.options) {
        let manifest_native = if arguments.options.platform().mach_o() {
            project.native.clone()
        } else {
            project.native.clone().without_macos_inputs()
        };
        manifest_native.followed_by(&arguments.links)
    } else {
        driver::LinkInputs::default()
    };
    // PB17 / PB38: first-stage input-key cache short-circuit before `analyze`, `emit`, and full
    // KG manifest parsing when the KG marker/manifest stat fingerprints already confirm freshness.
    let frontend_settings = arguments.input_frontend_settings(program_arguments.is_some());
    let mut pending_input_key: Option<String> = None;
    let mut deferred_failed_run: Option<Box<driver::FailedCachedRun>> = None;
    let mut kg_notice = None;
    let mut plan: Option<tsuzuri::kg::build::Plan> = None;
    let can_use_input_cache = matches!(arguments.action, Action::Build | Action::Run)
        && arguments.options.cache
        && matches!(arguments.profile, driver::Profile::None)
        && matches!(arguments.bolt_use, driver::BoltProfile::None)
        && arguments.contract_mode() != ContractMode::Prove
        && arguments.report.is_none()
        && !(arguments.action == Action::Run
            && (arguments.options.overflow_report
                || arguments.options.target != Target::Native
                || arguments.options.emit != Emit::Executable
                || (arguments.options.platform().mach_o() && arguments.options.debug_info)));
    if can_use_input_cache {
        let (lookup_action, lookup_options, resolved_out) = if arguments.action == Action::Build {
            let out_path = arguments
                .output
                .clone()
                .unwrap_or_else(|| arguments.options.output_path(project.input()));
            ("build", arguments.options, out_path)
        } else {
            (
                "run",
                BuildOptions {
                    trap_info: true,
                    ..arguments.options
                },
                PathBuf::from(if arguments.options.platform().windows() {
                    "program.exe"
                } else {
                    "program"
                }),
            )
        };
        match driver::lookup_pre_analysis_cache(
            &project,
            &resolved_out,
            lookup_options,
            frontend_settings,
            lookup_action,
            &links,
        ) {
            driver::PreAnalysisLookup::Hit(hit) => {
                let hit_input_key = hit.input_key().to_owned();
                let kg_plan = match &kg_settings {
                    Some(settings) if settings.wants(&project) => {
                        let kg_dir = settings.directory(&project);
                        match tsuzuri::kg::build::protect(&kg_dir, &project) {
                            Err(error) => {
                                kg_notice = Some(tsuzuri::kg::build::notice(&error));
                                tsuzuri::kg::build::Plan::Off
                            }
                            Ok(()) if hit.kg_matches_fresh(&kg_dir) => {
                                tsuzuri::kg::build::Plan::Fresh
                            }
                            Ok(()) => {
                                match tsuzuri::kg::build::target_for(&kg_dir, &project, false) {
                                    Ok(p) => p,
                                    Err(error) => {
                                        kg_notice = Some(tsuzuri::kg::build::notice(&error));
                                        tsuzuri::kg::build::Plan::Off
                                    }
                                }
                            }
                        }
                    }
                    _ => tsuzuri::kg::build::Plan::Off,
                };
                if kg_notice.is_none()
                    && matches!(
                        kg_plan,
                        tsuzuri::kg::build::Plan::Off | tsuzuri::kg::build::Plan::Fresh
                    )
                {
                    let rendered_warnings = if arguments.json {
                        &hit.warnings_json
                    } else {
                        &hit.warnings_text
                    };
                    if !rendered_warnings.is_empty() {
                        let _ = err.write_all(rendered_warnings.as_bytes());
                    }
                    if arguments.deny_warnings && hit.has_warnings {
                        return EXIT_FAILURE;
                    }
                    if arguments.action == Action::Build {
                        return match driver::finish_pre_analysis_build(
                            *hit,
                            &project,
                            &resolved_out,
                            arguments.options,
                            &links,
                        ) {
                            Ok(messages) => {
                                write_messages(err, &messages, arguments.json);
                                EXIT_SUCCESS
                            }
                            Err(error) => {
                                let source = project.source_for(&error);
                                write_diagnostic(
                                    err,
                                    &error,
                                    &source.path,
                                    &source.text,
                                    arguments.json,
                                );
                                EXIT_FAILURE
                            }
                        };
                    }
                    match driver::execute_pre_analysis_run(
                        *hit,
                        arguments.options,
                        arguments.json,
                        program_arguments.unwrap_or_default(),
                    ) {
                        Ok(driver::CachedRunResult::Succeeded(messages)) => {
                            write_messages(err, &messages, arguments.json);
                            return EXIT_SUCCESS;
                        }
                        Ok(driver::CachedRunResult::FailedExecution(failed)) => {
                            deferred_failed_run = Some(failed);
                        }
                        Err(error) => {
                            let source = project.source_for(&error);
                            write_diagnostic(
                                err,
                                &error,
                                &source.path,
                                &source.text,
                                arguments.json,
                            );
                            return EXIT_FAILURE;
                        }
                    }
                }
                if matches!(kg_plan, tsuzuri::kg::build::Plan::Build(_)) {
                    pending_input_key = Some(hit_input_key);
                }
                plan = Some(kg_plan);
            }
            driver::PreAnalysisLookup::Miss { input_key } => {
                pending_input_key = input_key;
            }
        }
    }
    let plan = plan.unwrap_or_else(|| {
        match kg_settings
            .as_ref()
            .map(|settings| tsuzuri::kg::build::plan(settings, &project, false))
        {
            None => tsuzuri::kg::build::Plan::Off,
            Some(Ok(plan)) => plan,
            Some(Err(error)) => {
                kg_notice = Some(tsuzuri::kg::build::notice(&error));
                tsuzuri::kg::build::Plan::Off
            }
        }
    });
    // check, test and doc do not take --no-cache; TSUZURI_CACHE_DIR= disables every cache.
    // A `check` that reads nothing of the module but its diagnostics keeps no bodies when no graph
    // is built (PB21). Root-pruned codegen commands (`build` executable/standalone WASM, `run`,
    // `test` without coverage) also use the dependency summary (PB28).
    let plain_analysis = matches!(
        arguments.contract_mode(),
        ContractMode::Check | ContractMode::Off
    ) && !arguments.warn_implicit_copy
        && !arguments.warn_untrusted_extern
        && !arguments.warn_unwrap
        && arguments.report.is_none()
        && !project.has_enforced_capabilities();
    let diagnostics_only = arguments.action == Action::Check
        && arguments.contract_mode() == ContractMode::Check
        && plain_analysis;
    let check_only = diagnostics_only
        && matches!(
            plan,
            tsuzuri::kg::build::Plan::Off | tsuzuri::kg::build::Plan::Fresh
        );
    let reduction = if diagnostics_only {
        tsuzuri::AnalysisReduction::Check
    } else if plain_analysis
        && match arguments.action {
            Action::Build => {
                matches!(
                    arguments.options.emit,
                    driver::Emit::Executable | driver::Emit::Wasm
                ) && !arguments.options.trap_return
            }
            Action::Run => !arguments.options.trap_return,
            Action::Test => !arguments.test_doc && arguments.coverage.is_none(),
            _ => false,
        }
    {
        tsuzuri::AnalysisReduction::Build
    } else {
        tsuzuri::AnalysisReduction::None
    };
    let _check_only = tsuzuri::resident::CheckOnlyScope::enter(check_only);
    let (analysis, pending) = tsuzuri::kg::build::analyze(
        &mut project,
        arguments.options.cache,
        kind,
        plan,
        arguments.contract_mode(),
        reduction,
    );
    drop(_check_only);
    let module = match analysis {
        Ok(module) => tsuzuri::resident::DeferDrop::new(module),
        Err(errors) => {
            write_diagnostics(err, &errors, &project, arguments.json);
            if let Some(pending) = pending {
                kg_notice = tsuzuri::kg::build::complete(pending, &project, Err(&errors));
            }
            write_messages(err, kg_notice.as_slice(), arguments.json);
            tsuzuri::resident::park_for_fast_exit(errors);
            return EXIT_FAILURE;
        }
    };
    if let Some(failed) = deferred_failed_run {
        let error = driver::diagnose_failed_cached_run(
            &module,
            &project,
            arguments.options,
            arguments.json,
            *failed,
        );
        let source = project.source_for(&error);
        write_diagnostic(err, &error, &source.path, &source.text, arguments.json);
        return EXIT_FAILURE;
    }
    // E15: an enforced `[capabilities]` policy stops the command before code generation.
    if arguments.action != Action::Doc {
        let denied = match project.check_capabilities(&module) {
            Ok(denied) => denied,
            Err(error) => vec![error],
        };
        if !denied.is_empty() {
            let set = tsuzuri::diagnostic::DiagnosticSet::from_diagnostics(denied, 0);
            write_diagnostics(err, &set, &project, arguments.json);
            if let Some(pending) = pending {
                kg_notice = tsuzuri::kg::build::complete(pending, &project, Ok(&module));
            }
            write_messages(err, kg_notice.as_slice(), arguments.json);
            return EXIT_FAILURE;
        }
    }
    // A21: `--contracts prove` proves the contracts first, then goes on as `check`.
    if arguments.contract_mode() == ContractMode::Prove
        && !run_prove(
            &project,
            &module,
            &arguments.prove,
            arguments.json,
            out,
            err,
        )
    {
        return EXIT_FAILURE;
    }
    let copies = if arguments.warn_implicit_copy {
        tsuzuri::copies::warnings(&module)
    } else {
        Vec::new()
    };
    let untrusted = if arguments.warn_untrusted_extern {
        match project.untrusted_extern_warnings(&module) {
            Ok(warnings) => warnings,
            Err(error) => {
                let set = tsuzuri::diagnostic::DiagnosticSet::from_diagnostics([error], 0);
                write_diagnostics(err, &set, &project, arguments.json);
                return EXIT_FAILURE;
            }
        }
    } else {
        Vec::new()
    };
    let unwraps = if arguments.warn_unwrap {
        module.unwrap_warnings()
    } else {
        Vec::new()
    };
    let mut all_warnings: Vec<_> = module.warnings.clone();
    all_warnings.sort_by_key(|warning| (warning.span.source, warning.span.start));
    let warnings = tsuzuri::diagnostic::DiagnosticSet::from_diagnostics(
        all_warnings
            .into_iter()
            .chain(copies)
            .chain(untrusted)
            .chain(unwraps),
        0,
    );
    write_diagnostics(err, &warnings, &project, arguments.json);
    if arguments.deny_warnings && !warnings.is_empty() {
        if let Some(pending) = pending {
            kg_notice = tsuzuri::kg::build::complete(pending, &project, Ok(&module));
        }
        write_messages(err, kg_notice.as_slice(), arguments.json);
        return EXIT_FAILURE;
    }
    let can_overlap_kg = arguments.action == Action::Build
        && cli_par.workers(2, 1) >= 2
        && kg_settings.as_ref().is_some_and(|settings| {
            let out_path = arguments
                .output
                .clone()
                .unwrap_or_else(|| arguments.options.output_path(project.input()));
            !tsuzuri::kg::settings::paths_may_overlap(&out_path, &settings.directory(&project))
        });
    let deferred_pending = if can_overlap_kg {
        pending
    } else {
        if let Some(pending) = pending {
            kg_notice = tsuzuri::kg::build::complete(pending, &project, Ok(&module));
        }
        write_messages(err, kg_notice.as_slice(), arguments.json);
        None
    };
    // F15 / PR73: the report of a check that passed goes to stdout; diagnostics stay on stderr.
    if let Some(report) = arguments.report {
        let text = match report {
            Report::Parallel => {
                let report = tsuzuri::parallel_report::build(&module, &*project);
                if arguments.json {
                    tsuzuri::parallel_report::render_json(&report, &*project)
                } else {
                    tsuzuri::parallel_report::render_text(&report, &*project)
                }
            }
            Report::Specialization => {
                let stats = match tsuzuri::llvm::specialization_report(&module) {
                    Ok(stats) => stats,
                    Err(error) => {
                        let errors =
                            tsuzuri::diagnostic::DiagnosticSet::from_diagnostics(vec![error], 0);
                        write_diagnostics(err, &errors, &project, arguments.json);
                        return EXIT_FAILURE;
                    }
                };
                let report = tsuzuri::specialization_report::build(
                    &module,
                    &stats,
                    tsuzuri::llvm::Limits::default(),
                );
                if arguments.json {
                    tsuzuri::specialization_report::render_json(&report, &*project)
                } else {
                    tsuzuri::specialization_report::render_text(&report, &*project)
                }
            }
        };
        let _ = out.write_all(text.as_bytes());
    }
    if arguments.action == Action::Test && arguments.test_doc {
        return run_doctest_action(&arguments, &project);
    }
    if arguments.action == Action::Test {
        return run_test_action(
            &arguments,
            &project,
            &module,
            &links,
            affected_base,
            publish_head,
        );
    }
    if arguments.action == Action::Bench {
        return run_bench_action(&arguments, &project, &module, &links);
    }
    let result = if let Some(pending) = deferred_pending {
        let project_ref = &*project;
        let module_ref = &*module;
        let program_args = program_arguments.unwrap_or_default();
        let pending_slot = std::sync::Mutex::new(Some(pending));
        let (build_result, notice) = std::thread::scope(|scope| {
            let slot_ref = &pending_slot;
            let spawned = std::thread::Builder::new()
                .name("tsuzuri-kg".into())
                .stack_size(tsuzuri::parallel::WORKER_STACK_BYTES)
                .spawn_scoped(scope, move || {
                    let _cli_scope = tsuzuri::parallel::CommandLineScope::enter();
                    let pending = slot_ref
                        .lock()
                        .expect("kg pending mutex poisoned")
                        .take()
                        .expect("kg pending taken once");
                    tsuzuri::timings::without_timings(|| {
                        tsuzuri::kg::build::complete(pending, project_ref, Ok(module_ref))
                    })
                });
            match spawned {
                Ok(handle) => {
                    let build_result =
                        run_action(&arguments, &project, &module, &links, program_args);
                    let notice = match handle.join() {
                        Ok(notice) => notice,
                        Err(payload) => std::panic::resume_unwind(payload),
                    };
                    (build_result, notice)
                }
                Err(_) => {
                    let notice = pending_slot
                        .lock()
                        .expect("kg pending mutex poisoned")
                        .take()
                        .and_then(|pending| {
                            tsuzuri::kg::build::complete(pending, project_ref, Ok(module_ref))
                        });
                    let build_result =
                        run_action(&arguments, &project, &module, &links, program_args);
                    (build_result, notice)
                }
            }
        });
        kg_notice = notice;
        write_messages(err, kg_notice.as_slice(), arguments.json);
        build_result
    } else {
        run_action(
            &arguments,
            &project,
            &module,
            &links,
            program_arguments.unwrap_or_default(),
        )
    };
    match result {
        Ok(messages) => {
            if let (Some(input_key), Some(artifact_key)) =
                (&pending_input_key, driver::take_last_artifact_key())
            {
                let mut text_buf = Vec::new();
                write_diagnostics(&mut text_buf, &warnings, &project, false);
                let mut json_buf = Vec::new();
                write_diagnostics(&mut json_buf, &warnings, &project, true);
                let published_output = (arguments.action == Action::Build).then(|| {
                    arguments
                        .output
                        .clone()
                        .unwrap_or_else(|| arguments.options.output_path(project.input()))
                });
                let kg_fresh_expected = kg_settings
                    .as_ref()
                    .filter(|settings| kg_notice.is_none() && settings.wants(&project))
                    .map(|settings| {
                        (
                            settings.directory(&project),
                            tsuzuri::kg::input::hex(&tsuzuri::kg::input::source_hash(&project)),
                        )
                    });
                driver::record_pre_analysis_cache(
                    input_key,
                    &artifact_key,
                    String::from_utf8_lossy(&text_buf).into_owned(),
                    String::from_utf8_lossy(&json_buf).into_owned(),
                    !warnings.is_empty(),
                    published_output
                        .as_deref()
                        .map(|path| (path, arguments.options, messages.as_slice())),
                    kg_fresh_expected
                        .as_ref()
                        .map(|(dir, hash)| (dir.as_path(), hash.as_str())),
                );
            }
            write_messages(err, &messages, arguments.json);
            EXIT_SUCCESS
        }
        Err(error) => {
            let source = project.source_for(&error);
            write_diagnostic(err, &error, &source.path, &source.text, arguments.json);
            EXIT_FAILURE
        }
    }
}

/// The graph that `test --affected VALUE` compares with, read whole, when VALUE is a graph
/// directory; `None` for a project directory or a git revision.
fn base_graph(value: &str) -> Option<Result<tsuzuri::kg::store::KgData, Diagnostic>> {
    let given = Path::new(value);
    (given.is_dir() && tsuzuri::kg::write::has_marker(given)).then(|| {
        let data = tsuzuri::kg::open::read(given)?;
        data.read_all()?;
        Ok(data)
    })
}

/// G28 `test --affected VALUE`: the indices of the tests that the change from VALUE to the project
/// reaches, after printing the `affected:` line; `None` runs every test. `graph` is the base when
/// VALUE is a graph directory, read before the command wrote the project's graph.
fn select_affected(
    arguments: &Arguments,
    project: &Project,
    value: &str,
    graph: Option<Result<tsuzuri::kg::store::KgData, Diagnostic>>,
    publish_head: bool,
) -> Result<Option<Vec<usize>>, Diagnostic> {
    use tsuzuri::kg::open::{self, Refresh};
    let given = Path::new(value);
    let report = |set: &tsuzuri::diagnostic::DiagnosticSet, project: &Project| {
        print_diagnostics(set, project, arguments.json)
    };
    let temp = (!publish_head)
        .then(|| driver::TemporaryDirectory::new(&std::env::temp_dir()))
        .transpose()?;
    // The checkout lives until the diff has read the base graph's files.
    let mut checkout = None;
    let base = if let Some(graph) = graph {
        graph?
    } else if given.is_dir() {
        let base = Project::load_for_target(
            given,
            driver::AnalysisKind::Tests,
            project.target,
            tsuzuri::parallel::Parallelism::command_line(),
        )
        .map_err(|error| error.diagnostic)?;
        let dir = temp
            .as_ref()
            .map_or_else(|| open::own_directory(&base), |temp| temp.path.join("base"));
        open::open_project(&base, &dir, Refresh::Auto, &mut |set, project| {
            report(set, project)
        })?
    } else {
        let root = project
            .project_directory()
            .unwrap_or_else(|| PathBuf::from("."));
        let made = tsuzuri::kg::git::Checkout::create(&root, value)?;
        let base = Project::load_for_target(
            made.project_root(),
            driver::AnalysisKind::Tests,
            project.target,
            tsuzuri::parallel::Parallelism::command_line(),
        )
        .map_err(|error| error.diagnostic)?;
        let dir = open::own_directory(&base);
        let data = open::open_project(&base, &dir, Refresh::Auto, &mut |set, project| {
            report(set, project)
        })?;
        checkout = Some(made);
        data
    };
    // Reject cross-target comparisons before writing the head knowledge graph (GA43).
    tsuzuri::kg::impact::check_target_names(
        base.meta.target.as_deref(),
        project.cache_target.map(|target| target.cache_key()),
    )?;
    let dir = temp.as_ref().map_or_else(
        || open::directory(project, arguments.kg.dir.as_deref()),
        |temp| temp.path.join("head"),
    );
    if base
        .directory()
        .is_some_and(|base| open::same_directory(base, &dir))
    {
        base.read_all()?;
    }
    let head = open::open_project(project, &dir, Refresh::Auto, &mut |set, project| {
        report(set, project)
    })?;
    tsuzuri::kg::impact::check_targets(&base, &head)?;
    let impact = tsuzuri::kg::impact::diff(&base, &head, value, "working tree");
    base.intact()?;
    head.intact()?;
    drop(checkout);
    let total = impact.total_tests;
    let all = |reason: &str| {
        if arguments.json {
            println!(
                "{{\"type\":\"affected\",\"mode\":\"all\",\"affected\":{total},\"total\":{total},\"base\":{},\"reason\":{}}}",
                json_string(value),
                json_string(reason)
            );
        } else {
            println!("affected: all {total} tests ({reason})");
        }
        Ok(None)
    };
    match &impact.tests {
        tsuzuri::kg::impact::Tests::All(reason) => all(reason),
        tsuzuri::kg::impact::Tests::Some(tests) => {
            // A selected test that the graph's test table does not number cannot be run alone,
            // and must not be dropped: every test runs instead.
            let Some(mut indices) = tests
                .iter()
                .map(|id| head.test_index(id))
                .collect::<Option<Vec<usize>>>()
            else {
                return all("the KG does not number every affected test");
            };
            indices.sort_unstable();
            indices.dedup();
            if arguments.json {
                println!(
                    "{{\"type\":\"affected\",\"mode\":\"some\",\"affected\":{},\"total\":{total},\"base\":{},\"reason\":null}}",
                    indices.len(),
                    json_string(value)
                );
            } else {
                println!("affected: {} of {total} tests ({value})", indices.len());
            }
            Ok(Some(indices))
        }
    }
}

/// The arguments of `tsuzuri mcp` (G29).
#[derive(Debug, Default, PartialEq, Eq)]
struct McpArguments {
    root: Option<PathBuf>,
    kg_dir: Option<PathBuf>,
}

fn parse_mcp_arguments(arguments: &[OsString]) -> Result<McpArguments, String> {
    let mut parsed = McpArguments::default();
    let mut position = 0;
    while position < arguments.len() {
        let option = arguments[position].to_string_lossy().into_owned();
        position += 1;
        let slot = match option.as_str() {
            "--root" => &mut parsed.root,
            "--kg-dir" => &mut parsed.kg_dir,
            _ => {
                return Err(
                    "mcp takes no paths; supported options are --root and --kg-dir".to_owned(),
                );
            }
        };
        if slot.is_some() {
            return Err(format!("{option} specified more than once"));
        }
        match arguments.get(position).filter(|value| !value.is_empty()) {
            Some(value) => *slot = Some(PathBuf::from(value)),
            None => return Err(format!("{option} needs a directory")),
        }
        position += 1;
    }
    Ok(parsed)
}

/// `tsuzuri mcp [--root DIR] [--kg-dir DIR]`: the MCP server on standard input and output.
fn mcp_command(arguments: &[OsString]) -> ExitCode {
    let fail = |kind: DiagnosticKind, message: String, code: u8| {
        print_diagnostic(
            &Diagnostic::of(kind, message, Span::default()),
            Path::new("<command line>"),
            "",
            false,
        );
        ExitCode::from(code)
    };
    let parsed = match parse_mcp_arguments(arguments) {
        Ok(parsed) => parsed,
        Err(message) => return fail(DiagnosticKind::McpBadArguments, message, EXIT_USAGE),
    };
    if let Some(code) = invalid_thread_setting(&mut io::stderr(), false) {
        return ExitCode::from(code);
    }
    let current = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let given = parsed.root.unwrap_or_else(|| current.clone());
    let root = match tsuzuri::mcp::project_root(&given) {
        Some(root) => root,
        None => {
            return fail(
                DiagnosticKind::McpRootUnusable,
                format!("project root '{}' is not a directory", given.display()),
                EXIT_FAILURE,
            );
        }
    };
    let options = tsuzuri::mcp::Options {
        root,
        kg_dir: parsed.kg_dir.map(|dir| current.join(dir)),
    };
    match tsuzuri::mcp::serve(options, io::stdin(), io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(tsuzuri::mcp::Fatal(message)) => {
            let kind = if message.starts_with("cannot start the worker") {
                DiagnosticKind::McpWorkerFailed
            } else {
                DiagnosticKind::McpIoFailed
            };
            fail(kind, message, EXIT_FAILURE)
        }
    }
}

/// The arguments of `tsuzuri watch ARGS`, `ARGS` being those of `check`, `build` or `test`. The
/// command is named, so that `watch app` is not read as a build of `app`.
fn parse_watch_arguments(arguments: &[OsString]) -> Result<Arguments, Diagnostic> {
    match arguments.first().and_then(|command| command.to_str()) {
        Some("check" | "build" | "test") => parse_arguments(arguments),
        _ => Err(command_line_error(
            DiagnosticKind::UsageError,
            "watch runs check, build, or test; use tsuzuri watch check <path>",
        )),
    }
}

/// `tsuzuri watch ARGS`: runs `ARGS` (a `check`, `build` or `test` command) and again each time
/// that a file it reads changes. After each run it writes a status line to standard error. It
/// ends only when it is stopped.
fn watch_main(arguments: &[OsString]) -> ExitCode {
    let json = arguments
        .iter()
        .take_while(|argument| *argument != "--")
        .any(|argument| argument == "--json");
    let parsed = match parse_watch_arguments(arguments) {
        Ok(parsed) => parsed,
        Err(error) => {
            print_diagnostic(&error, Path::new("<command line>"), "", json);
            return ExitCode::from(EXIT_USAGE);
        }
    };
    // Every run would report the same invalid setting.
    if let Some(code) = invalid_thread_setting(&mut io::stderr(), json) {
        return ExitCode::from(code);
    }
    // E28: the snapshots load the project as the runs do, also under `--no-cache`.
    let _in_memory = tsuzuri::tzlib::InMemoryScope::enter(!parsed.options.cache);
    // The snapshot comes before the run: a save during the run starts another run. The state
    // remembers the sources that the runs and the snapshots read, so that a run opens only the
    // files that changed, and pins the compiler that started the watch.
    let mut resident = tsuzuri::resident::ResidentState::new();
    let mut watcher = {
        let _scope = tsuzuri::resident::Scope::enter(&mut resident);
        tsuzuri::watch::Watcher::for_target(
            &parsed.input,
            // E28: `--emit tzlib` reads the package without an entry, as `test` does.
            parsed.action == Action::Test
                || (parsed.action == Action::Build && parsed.options.emit == Emit::Tzlib),
            TargetProfile::from_target(parsed.options.target, parsed.options.triple),
        )
    };
    let mut run = 0_u64;
    loop {
        // A rebuilt compiler is not the one that this process runs. Nothing starts with the old one
        // once the file was replaced: its run would show the result of the old compiler to somebody
        // who waits for the new one's. The wait below ends at once for the same reason.
        if resident.compiler_changed() {
            if json {
                errln!(
                    io::stderr(),
                    "{{\"type\":\"watch\",\"stopped\":\"compiler-changed\"}}"
                );
            } else {
                errln!(
                    io::stderr(),
                    "watch: the compiler binary changed; stopping (start tsuzuri watch again)"
                );
            }
            return ExitCode::from(EXIT_FAILURE);
        }
        run += 1;
        let code = {
            let _scope = tsuzuri::resident::Scope::enter(&mut resident);
            let _report = tsuzuri::timings::Report::start();
            cli(arguments, None, &mut io::stdout(), &mut io::stderr())
        };
        // The files written during the run are compared with what the run consumed now, before the
        // status line is printed: a change that a client makes once it has read the status line (a
        // touch) comes later, and the polls of the next wait judge it by its content.
        watcher.after_run(&resident);
        if json {
            errln!(
                io::stderr(),
                "{{\"type\":\"watch\",\"run\":{run},\"exit\":{code}}}"
            );
        } else {
            errln!(
                io::stderr(),
                "watch: run {run} finished with exit code {code}"
            );
        }
        resident.trim();
        let _scope = tsuzuri::resident::Scope::enter(&mut resident);
        watcher.wait_for_change();
    }
}

const SERVE_USAGE: &str = "serve takes one project directory: tsuzuri serve DIR [--idle-timeout SECONDS], tsuzuri serve --status DIR, or tsuzuri serve --stop DIR";

/// What `tsuzuri serve` was asked to do.
#[derive(Debug, PartialEq, Eq)]
enum ServeMode {
    Run { input: PathBuf, idle: u64 },
    Status(PathBuf),
    Stop(PathBuf),
}

fn parse_serve_arguments(arguments: &[OsString]) -> Result<ServeMode, Diagnostic> {
    let mut input = None;
    let mut idle = None;
    let (mut status, mut stop) = (false, false);
    let mut position = 0;
    while position < arguments.len() {
        let argument = &arguments[position];
        position += 1;
        match argument.to_str() {
            Some("--idle-timeout") => {
                if idle.is_some() {
                    return Err(command_line_error(
                        DiagnosticKind::DuplicateOption,
                        "idle-timeout specified more than once",
                    ));
                }
                let value = arguments
                    .get(position)
                    .and_then(|value| value.to_str())
                    .ok_or_else(|| {
                        command_line_error(
                            DiagnosticKind::OptionMissingValue,
                            "--idle-timeout requires a number of seconds",
                        )
                    })?;
                position += 1;
                let invalid = || {
                    command_line_error(
                        DiagnosticKind::OptionInvalidValue,
                        format!(
                            "--idle-timeout must be an integer from 1 to {}, not '{value}'",
                            server::MAX_IDLE_SECONDS
                        ),
                    )
                };
                let seconds: u64 = value.parse().map_err(|_| invalid())?;
                if !(1..=server::MAX_IDLE_SECONDS).contains(&seconds) {
                    return Err(invalid());
                }
                idle = Some(seconds);
            }
            Some("--status") => {
                if std::mem::replace(&mut status, true) {
                    return Err(command_line_error(
                        DiagnosticKind::DuplicateOption,
                        "status specified more than once",
                    ));
                }
            }
            Some("--stop") => {
                if std::mem::replace(&mut stop, true) {
                    return Err(command_line_error(
                        DiagnosticKind::DuplicateOption,
                        "stop specified more than once",
                    ));
                }
            }
            Some(value) if value.starts_with('-') => {
                return Err(command_line_error(
                    DiagnosticKind::UnknownOption,
                    format!("unknown option '{value}' for serve; {SERVE_USAGE}"),
                ));
            }
            _ => {
                if input.replace(PathBuf::from(argument)).is_some() {
                    return Err(command_line_error(DiagnosticKind::UsageError, SERVE_USAGE));
                }
            }
        }
    }
    let input = input.ok_or_else(|| command_line_error(DiagnosticKind::UsageError, SERVE_USAGE))?;
    match (status, stop, idle) {
        (false, false, idle) => Ok(ServeMode::Run {
            input,
            idle: idle.unwrap_or(server::DEFAULT_IDLE_SECONDS),
        }),
        (true, true, _) => Err(command_line_error(
            DiagnosticKind::OptionConflict,
            "--status and --stop cannot be used together",
        )),
        (_, _, Some(_)) => Err(command_line_error(
            DiagnosticKind::OptionInvalidForCommand,
            "--idle-timeout applies to starting a server",
        )),
        (true, false, None) => Ok(ServeMode::Status(input)),
        (false, true, None) => Ok(ServeMode::Stop(input)),
    }
}

/// The server's commands: `check` and `build` of the project at `root`, through [`cli`] with the
/// state that a process that stays keeps between them.
struct CommandServer {
    state: tsuzuri::resident::ResidentState,
    root: PathBuf,
}

impl CommandServer {
    /// Runs `command` with the state of the process, what it writes to `out` and to the standard
    /// error that a server collects (with the report of `TSUZURI_TIME_PASSES`). `None` when it
    /// panicked: what it left in the state cannot be trusted, so the state forgets what it read
    /// and keeps the compiler that it pinned (a new state would pin whichever file is there now).
    fn guarded(
        &mut self,
        command: impl FnOnce(&mut Vec<u8>, &mut tsuzuri::resident::Captured) -> u8,
    ) -> Option<(u8, Vec<u8>, Vec<u8>)> {
        let state = &mut self.state;
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut out = Vec::new();
            let started = tsuzuri::timings::begin_command();
            let (code, mut err) = {
                let _scope = tsuzuri::resident::Scope::enter(state);
                // What the command writes and what its drops warn are one text, in order.
                tsuzuri::resident::capture(|err| command(&mut out, err))
            };
            if let Some(report) = tsuzuri::timings::take_report(started) {
                errln!(&mut err, "{report}");
            }
            (code, out, err)
        }));
        if outcome.is_err() {
            self.state.reset();
        }
        outcome.ok()
    }
}

impl server::Handler for CommandServer {
    fn run(
        &mut self,
        request: &server::Request,
        log: &mut dyn Write,
    ) -> Result<server::Response, server::Refused> {
        use server::{Refusal, Refused};
        let raw: Vec<OsString> = request.args.iter().map(OsString::from).collect();
        let arguments = parse_arguments(&raw).map_err(|error| {
            Refused::new(
                Refusal::Unsupported,
                format!("the command line is not valid ({})", error.message),
            )
        })?;
        if !matches!(arguments.action, Action::Check | Action::Build) || arguments.no_server {
            return Err(Refused::new(
                Refusal::Unsupported,
                "a server runs check and build, without --no-server",
            ));
        }
        if server::project_root(&arguments.input).as_deref() != Some(self.root.as_path()) {
            return Err(Refused::new(
                Refusal::Root,
                format!(
                    "{} is not in the project that this server runs ({})",
                    arguments.input.display(),
                    self.root.display()
                ),
            ));
        }
        let Some((code, out, err)) = self.guarded(|out, err| cli(&raw, None, out, err)) else {
            let _ = writeln!(log, "serve: the command panicked; resident state dropped");
            return Err(Refused::new(
                Refusal::Internal,
                "the command panicked; see the server's standard error",
            ));
        };
        if self.state.trim() {
            let _ = writeln!(
                log,
                "serve: resident state dropped (over {} bytes)",
                tsuzuri::resident::MAX_RESIDENT_BYTES
            );
        }
        match (String::from_utf8(out), String::from_utf8(err)) {
            (Ok(stdout), Ok(stderr)) => Ok(server::Response {
                exit: code,
                stdout,
                stderr,
            }),
            _ => Err(Refused::new(
                Refusal::Internal,
                "the output of the command is not valid UTF-8",
            )),
        }
    }

    fn compiler_changed(&self) -> bool {
        self.state.compiler_changed()
    }

    fn status(&self) -> Vec<(&'static str, serde_json::Value)> {
        use serde_json::json;
        vec![
            ("resident_bytes", json!(self.state.bytes())),
            (
                "resident_limit_bytes",
                json!(tsuzuri::resident::MAX_RESIDENT_BYTES),
            ),
            ("source_hits", json!(self.state.source_hits)),
            ("source_reads", json!(self.state.source_reads)),
            ("digest_hits", json!(self.state.digest_hits)),
            ("digest_reads", json!(self.state.digest_reads)),
        ]
    }
}

fn serve_failure(kind: DiagnosticKind, message: impl Into<String>, exit: u8) -> ExitCode {
    print_diagnostic(
        &command_line_error(kind, message),
        Path::new("<command line>"),
        "",
        false,
    );
    ExitCode::from(exit)
}

/// `tsuzuri serve DIR [--idle-timeout SECONDS]`, `serve --status DIR`, and `serve --stop DIR`.
fn serve_main(arguments: &[OsString]) -> ExitCode {
    let mode = match parse_serve_arguments(arguments) {
        Ok(mode) => mode,
        Err(error) => {
            print_diagnostic(&error, Path::new("<command line>"), "", false);
            return ExitCode::from(EXIT_USAGE);
        }
    };
    if !cfg!(any(unix, windows)) {
        return serve_failure(
            DiagnosticKind::OptionUnsupportedPlatform,
            "the build server needs Unix domain sockets; use tsuzuri watch, or run check and build without a server",
            EXIT_USAGE,
        );
    }
    match mode {
        ServeMode::Status(input) => match server::control(&input, &server::Operation::Status) {
            Ok(reply) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&reply).expect("a status is serializable")
                );
                ExitCode::SUCCESS
            }
            Err(message) => serve_failure(
                DiagnosticKind::BuildServerControlFailed,
                message,
                EXIT_FAILURE,
            ),
        },
        ServeMode::Stop(input) => match server::control(&input, &server::Operation::Shutdown) {
            Ok(_) => {
                let root = server::project_root(&input).unwrap_or(input);
                println!("stopped the build server for {}", root.display());
                ExitCode::SUCCESS
            }
            Err(message) => serve_failure(
                DiagnosticKind::BuildServerControlFailed,
                message,
                EXIT_FAILURE,
            ),
        },
        ServeMode::Run { input, idle } => start_server(&input, idle),
    }
}

fn start_server(input: &Path, idle: u64) -> ExitCode {
    // Every request would find the same invalid setting.
    if let Some(code) = invalid_thread_setting(&mut io::stderr(), false) {
        return ExitCode::from(code);
    }
    let directory = match server::server_directory() {
        Ok(directory) => directory,
        Err(error) => {
            return serve_failure(
                DiagnosticKind::EnvironmentSettingInvalid,
                error.to_string(),
                EXIT_USAGE,
            );
        }
    };
    let Some(root) = server::project_root(input).filter(|root| root.to_str().is_some()) else {
        return serve_failure(
            DiagnosticKind::IoFailure,
            format!(
                "cannot find the project of {}: it must be an existing project directory or file with a UTF-8 path, not a symbolic link",
                input.display()
            ),
            EXIT_FAILURE,
        );
    };
    if let Err(error) = server::check_socket_path(&directory, &root) {
        let kind = if error.code == "E2000" {
            DiagnosticKind::EnvironmentSettingInvalid
        } else {
            DiagnosticKind::BuildServerStartFailed
        };
        let exit = if error.code == "E2000" {
            EXIT_USAGE
        } else {
            EXIT_FAILURE
        };
        return serve_failure(kind, error.message, exit);
    }
    if let Err(message) = server::ensure_private_directory(&directory) {
        return serve_failure(
            DiagnosticKind::BuildServerStartFailed,
            message,
            EXIT_FAILURE,
        );
    }
    let compiler = env::current_exe().and_then(|path| server::canonical_path(&path));
    let cwd = env::current_dir();
    let (Ok(compiler), Ok(cwd)) = (compiler, cwd) else {
        return serve_failure(
            DiagnosticKind::IoFailure,
            "cannot find the compiler file or the working directory",
            EXIT_FAILURE,
        );
    };
    let environment = match server::current_environment() {
        Ok(environment) => environment,
        Err(name) => {
            return serve_failure(
                DiagnosticKind::EnvironmentSettingInvalid,
                format!(
                    "the environment variable {} is not valid UTF-8; the build server compares it with its clients'",
                    name.to_string_lossy()
                ),
                EXIT_USAGE,
            );
        }
    };
    let config = server::Config::new(
        directory,
        root.clone(),
        std::time::Duration::from_secs(idle),
        compiler,
        cwd,
        environment,
    );
    let mut handler = CommandServer {
        state: tsuzuri::resident::ResidentState::new(),
        root,
    };
    match server::serve(&config, &mut handler, io::stderr()) {
        Ok(server::Stop::Idle | server::Stop::Shutdown) => ExitCode::SUCCESS,
        Ok(server::Stop::CompilerChanged) => ExitCode::from(EXIT_FAILURE),
        // `ServeError` names its code: `E2000` for a setting to change (the socket path that
        // `TSUZURI_SERVER_DIR` gives is too long), `E2001` for the file system and the threads.
        Err(error) => {
            let (kind, exit) = if error.code == "E2000" {
                (DiagnosticKind::EnvironmentSettingInvalid, EXIT_USAGE)
            } else {
                (DiagnosticKind::BuildServerStartFailed, EXIT_FAILURE)
            };
            debug_assert_eq!(kind.code(), error.code, "{}", error.message);
            serve_failure(kind, error.message, exit)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(values: &[&str]) -> Result<Arguments, String> {
        parse_arguments(&values.iter().map(OsString::from).collect::<Vec<_>>())
            .map_err(|error| error.message.clone())
    }

    fn parse_repl(values: &[&str]) -> Result<tsuzuri::repl::ReplOptions, String> {
        parse_repl_arguments(&values.iter().map(OsString::from).collect::<Vec<_>>())
            .map_err(|error| error.message.clone())
    }

    /// E28: `--emit tzlib` writes sources, so every option of code generation is `E2000`.
    #[test]
    fn emit_tzlib_takes_no_code_generation_option() {
        let plain = parse(&["build", "Lib", "--emit", "tzlib"]).unwrap();
        assert_eq!(plain.options.emit, Emit::Tzlib);
        assert_eq!(plain.output, None);
        for output in ["out/geometry-core-0.2.0.tzlib", "Geometry.TZLIB"] {
            let named = parse(&["build", "Lib", "--emit", "tzlib", "-o", output]).unwrap();
            assert_eq!(named.output.as_deref(), Some(Path::new(output)));
        }
        for extra in [
            &["--deny-warnings"][..],
            &["--json"],
            &["--no-cache"],
            &["--no-server"],
            &["--warn", "implicit-copy"],
        ] {
            let values = [&["build", "Lib", "--emit", "tzlib"], extra].concat();
            assert!(parse(&values).is_ok(), "{extra:?}");
        }
        for output in ["out/geometry.zip", "out/geometry", "out/geometry.tzlib.bak"] {
            assert_eq!(
                parse(&["build", "Lib", "--emit", "tzlib", "-o", output]).unwrap_err(),
                "tzlib output must end with '.tzlib'"
            );
        }
        for extra in [
            &["--target", "native"][..],
            &["--target", "wasm32"],
            &["--target", "x86_64-unknown-linux-gnu"],
            &["-O0"],
            &["-O3"],
            &["-Os"],
            &["-Oz"],
            &["--cpu", "generic"],
            &["--cpu", "native"],
            &["--backend", "llvm"],
            &["--backend", "fast"],
            &["--lto", "full"],
            &["--lto", "thin"],
            &["-g"],
            &["--debug-info"],
            &["--debug-output"],
            &["--strip"],
            &["--trap-info"],
            &["--trap-mode", "return"],
            &["--overflow-report"],
            &["--allocator", "system"],
            &["--freestanding"],
            &["--subsystem", "console"],
            &["--cet-compat", "on"],
            &["--cf-guard", "off"],
            &["--wasm-feature", "simd128"],
            &["--wasm-host", "wasi"],
            &["--wasm-max-memory", "1MiB"],
            &["--wasm-stack-size", "64KiB"],
            &["--wasm-opt"],
        ] {
            let values = [&["build", "Lib", "--emit", "tzlib"], extra].concat();
            assert_eq!(
                parse(&values).unwrap_err(),
                driver::TZLIB_OPTIONS,
                "{extra:?}"
            );
        }
        // These have their own message, which names `--emit exe` or the output they need.
        for extra in [
            &["--emit-relocs"][..],
            &["--debug-map"],
            &["--profile-generate", "profiles"],
            &["--profile-use", "app.profdata"],
            &["--bolt-use", "app.fdata"],
            &["--link", "host.o"],
            &["-l", "m"],
            &["-L", "lib"],
            &["--framework", "AppKit"],
            &["-F", "Frameworks"],
            &["--rpath", "@loader_path"],
        ] {
            let values = [&["build", "Lib", "--emit", "tzlib"], extra].concat();
            assert!(parse(&values).is_err(), "{extra:?}");
        }
        // The other commands take no `--emit`.
        for command in ["check", "run", "test", "doc"] {
            assert!(parse(&[command, "Lib", "--emit", "tzlib"]).is_err());
        }
    }

    #[test]
    fn script_errors_follow_json_in_the_options_only() {
        let json =
            |values: &[&str]| script_json(&values.iter().map(OsString::from).collect::<Vec<_>>());
        // An option value does not end the options: a missing file still reports in JSON.
        assert!(json(&["--cpu", "native", "--json"]));
        assert!(json(&["--link", "m", "-O3", "--json"]));
        assert!(json(&["--bogus", "--json"]));
        // `--json` after the file, or as a value, belongs to the program or the option.
        assert!(!json(&["greet.tz", "--json"]));
        assert!(!json(&["--", "--json"]));
        assert!(!json(&["--warn", "--json"]));
        assert!(!json(&["-O0"]));
    }

    #[test]
    fn splits_script_options_from_program_arguments() {
        let split = |values: &[&str]| {
            script_arguments(&values.iter().map(OsString::from).collect::<Vec<_>>())
        };
        let strings = |values: &[OsString]| {
            values
                .iter()
                .map(|value| value.to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let (run, program) = split(&[
            "-O3", "--cpu", "native", "greet.tz", "--help", "-O0", "--", "x",
        ])
        .unwrap();
        assert_eq!(
            strings(&run),
            ["run", "-O3", "--cpu", "native", "--", "greet.tz"]
        );
        assert_eq!(strings(&program), ["--help", "-O0", "--", "x"]);
        // `--` lets the file's name start with '-'.
        let (run, program) = split(&["--", "-odd.tz", "a"]).unwrap();
        assert_eq!(strings(&run), ["run", "--", "-odd.tz"]);
        assert_eq!(strings(&program), ["a"]);
        // The options are then those of `tsuzuri run`.
        let parsed = parse_arguments(
            &split(&["--no-cache", "--json", "-l", "m", "a.tz"])
                .unwrap()
                .0,
        )
        .unwrap();
        assert_eq!(parsed.action, Action::Run);
        assert_eq!(parsed.input, PathBuf::from("a.tz"));
        assert!(!parsed.options.cache && parsed.json && parsed.options.trap_info);
        assert_eq!(parsed.options.optimization, OptLevel::O3);
        assert_eq!(parsed.links.libraries, ["m"]);
        assert_eq!(
            parse_arguments(&split(&["-O0", "-O3", "a.tz"]).unwrap().0)
                .unwrap_err()
                .message,
            "optimization specified more than once"
        );
        for (values, message) in [
            (&[][..], SCRIPT_FILE),
            (&["-O0"], SCRIPT_FILE),
            (&["--"], SCRIPT_FILE),
            (&["--target", "wasm32", "a.tz"], SCRIPT_OPTIONS),
            (&["-o", "out", "a.tz"], SCRIPT_OPTIONS),
            (&["-g", "a.tz"], SCRIPT_OPTIONS),
            (&["--timeout", "1", "a.tz"], SCRIPT_OPTIONS),
            (&["--cpu"], "--cpu needs a value"),
        ] {
            assert_eq!(split(values).unwrap_err().message, message, "{values:?}");
        }
        // Help before the file needs no file.
        assert_eq!(strings(&split(&["--help"]).unwrap().0), ["run", "--help"]);
    }

    #[test]
    fn parses_repl_options() {
        let defaults = parse_repl(&[]).unwrap();
        assert_eq!(defaults.build.optimization, OptLevel::O0);
        assert_eq!(defaults.build.cpu, Cpu::Generic);
        assert!(defaults.build.cache);
        assert!(defaults.build.trap_info);
        assert_eq!(
            (defaults.build.target, defaults.build.emit),
            (Target::Native, Emit::Executable)
        );
        assert_eq!(defaults.timeout, Some(std::time::Duration::from_secs(10)));
        let custom =
            parse_repl(&["-O3", "--cpu", "native", "--no-cache", "--timeout", "0"]).unwrap();
        assert_eq!(custom.build.optimization, OptLevel::O3);
        assert_eq!(custom.build.cpu, Cpu::Native);
        assert!(!custom.build.cache);
        assert_eq!(custom.timeout, None);
        assert_eq!(
            parse_repl(&["--timeout", "3600"]).unwrap().timeout,
            Some(std::time::Duration::from_secs(3600))
        );
        // The REPL's -O0 default leaves build's and run's -O3 default alone.
        assert_eq!(
            parse(&["run", "Main.tz"]).unwrap().options.optimization,
            OptLevel::O3
        );
    }

    #[test]
    fn rejects_repl_paths_and_build_options() {
        let target = "repl supports only the native target; build WebAssembly with 'tsuzuri build --target wasm32'";
        for (values, message) in [
            (&["Main.tz"][..], REPL_USAGE),
            (&["--target", "wasm32"], target),
            (&["--target", "native"], target),
            (&["--json"], REPL_USAGE),
            (&["-o", "out"], REPL_USAGE),
            (&["-g"], REPL_USAGE),
            (&["-Os"], REPL_USAGE),
            (&["-Oz"], REPL_USAGE),
            (&["--emit", "llvm"], REPL_USAGE),
            (&["--timeout", "3601"], REPL_TIMEOUT),
            (&["--timeout", "x"], REPL_TIMEOUT),
            (&["--timeout", "-1"], REPL_TIMEOUT),
            (&["--timeout"], REPL_TIMEOUT),
            (
                &["--cpu", "fast"],
                "CPU tuning must be 'generic' or 'native'",
            ),
            (&["-O0", "-O3"], "optimization specified more than once"),
            (
                &["--no-cache", "--no-cache"],
                "no-cache specified more than once",
            ),
        ] {
            assert_eq!(parse_repl(values).unwrap_err(), message, "{values:?}");
        }
    }

    #[test]
    fn size_levels_apply_to_build_and_run_only() {
        for (flag, level) in [("-Os", OptLevel::Os), ("-Oz", OptLevel::Oz)] {
            for action in ["build", "run"] {
                let arguments = parse(&[action, "Main.tz", flag]).unwrap();
                assert_eq!(arguments.options.optimization, level, "{action} {flag}");
            }
            let wasm = parse(&["build", "Main.tz", "--target", "wasm32", flag]).unwrap();
            assert_eq!(wasm.options.optimization, level);
            // `-Os` and `-Oz` are accepted without an action name, like the other levels.
            assert_eq!(
                parse(&["Main.tz", flag]).unwrap().options.optimization,
                level
            );
            for action in ["test", "bench"] {
                assert_eq!(
                    parse(&[action, "Main.tz", flag]).unwrap_err(),
                    format!("{action} supports -O0 to -O3; use -Os or -Oz with build or run")
                );
            }
            assert_eq!(
                parse(&["check", "Main.tz", flag]).unwrap_err(),
                "check does not use an optimization level"
            );
            assert_eq!(
                parse(&["fmt", "Main.tz", flag]).unwrap_err(),
                "fmt does not use optimization, CPU tuning, or compiler warning options"
            );
            assert_eq!(
                parse(&["build", "Main.tz", "-O3", flag]).unwrap_err(),
                "optimization specified more than once"
            );
            assert_eq!(
                parse(&["build", "Main.tz", flag, "-O3"]).unwrap_err(),
                "optimization specified more than once"
            );
            assert!(script_arguments(&[OsString::from(flag), OsString::from("a.tz")]).is_err());
        }
        // The default level and the size levels do not leak into each other.
        for action in ["build", "run"] {
            let arguments = parse(&[action, "Main.tz"]).unwrap();
            assert_eq!(arguments.options.optimization, OptLevel::O3);
        }
        assert_eq!(
            parse(&["test", "Main.tz"]).unwrap().options.optimization,
            OptLevel::O0
        );
        assert!(parse(&["build", "Main.tz", "-Ot"]).is_err());
        assert!(parse(&["build", "Main.tz", "-OS"]).is_err());
        assert!(HELP.contains("-Os, -Oz"));
    }

    #[test]
    fn debug_map_is_a_build_option_of_macos_debug_executables() {
        let parsed = |extra: &[&str]| {
            let mut values = vec![
                "build",
                "Main.tz",
                "--debug-map",
                "--target",
                "aarch64-apple-darwin",
            ];
            values.extend_from_slice(extra);
            parse(&values)
        };
        // A `-g` executable for macOS is built on a Mac (dsymutil), so the option is accepted there. What keeps a
        // build from leaving its DWARF in the cache is not an error: it writes the `.dwarf`.
        if cfg!(target_os = "macos") {
            for extra in [&["-g", "-O0"][..], &["-g"], &["-g", "-O0", "--no-cache"]] {
                assert!(parsed(extra).unwrap().options.debug_map, "{extra:?}");
            }
        }
        assert!(
            !parse(&["build", "Main.tz", "-g"])
                .unwrap()
                .options
                .debug_map
        );
        let executable = "--debug-map requires a macOS executable (--emit exe); build for aarch64-apple-darwin or on a Mac, or remove it";
        for (extra, message) in [
            (
                &["-g", "--debug-map"][..],
                "debug map specified more than once",
            ),
            (&[], "--debug-map requires --debug-info (-g)"),
            (&["-g", "--emit", "object"], executable),
            (&["-g", "--emit", "shared"], executable),
            (&["-g", "--emit", "app"], executable),
        ] {
            assert_eq!(parsed(extra).unwrap_err(), message, "{extra:?}");
        }
        for target in ["wasm32", "x86_64-unknown-linux-gnu"] {
            assert_eq!(
                parse(&["build", "Main.tz", "-g", "--debug-map", "--target", target]).unwrap_err(),
                executable
            );
        }
        for action in ["run", "check", "bench"] {
            assert_eq!(
                parse(&[action, "Main.tz", "--debug-map"]).unwrap_err(),
                "--debug-map is only valid with build or test"
            );
        }
        // PB26: the runner of one test for a debugger (`test --index N -g -o PATH`) takes it as a build does.
        let runner = |extra: &[&str]| {
            let mut values = vec!["test", "Main.tz", "--debug-map"];
            values.extend_from_slice(extra);
            parse(&values)
        };
        if cfg!(target_os = "macos") {
            assert!(
                runner(&["--index", "0", "-g", "-o", "runner"])
                    .unwrap()
                    .options
                    .debug_map
            );
            assert_eq!(
                runner(&["-g"]).unwrap_err(),
                "debugging a test needs both -g and -o with the runner's path"
            );
        } else {
            assert_eq!(
                runner(&["--index", "0", "-g", "-o", "runner"]).unwrap_err(),
                executable
            );
        }
        assert_eq!(
            runner(&[]).unwrap_err(),
            if cfg!(target_os = "macos") {
                "--debug-map requires --debug-info (-g)"
            } else {
                executable
            }
        );
        assert!(HELP.contains("--debug-map"));
        // The extension takes the option for a test runner from the line of the option (vsc `debugMapSupport`).
        let line = HELP
            .lines()
            .find(|line| line.trim_start().starts_with("--debug-map"))
            .unwrap();
        assert!(line.contains("test"), "{line}");
        // The option is in the key of the build cache, and builds without it keep their keys.
        let options = BuildOptions {
            debug_map: true,
            ..BuildOptions::default()
        };
        assert!(format!("{options:?}").contains("debug_map: true"));
        assert!(!format!("{:?}", BuildOptions::default()).contains("debug_map"));
    }

    #[test]
    fn strip_is_a_build_option_for_native_executables() {
        assert!(
            parse(&["build", "Main.tz", "--strip"])
                .unwrap()
                .options
                .strip
        );
        assert!(!parse(&["build", "Main.tz"]).unwrap().options.strip);
        assert!(parse(&["Main.tz", "--strip", "-Oz"]).unwrap().options.strip);
        let wasm = "--strip requires a native executable; WASM output is already stripped unless --debug-info is used";
        for (values, message) in [
            (
                vec!["build", "Main.tz", "--strip", "--strip"],
                "strip specified more than once",
            ),
            (
                vec!["run", "Main.tz", "--strip"],
                "--strip is only valid with build",
            ),
            (
                vec!["test", "Main.tz", "--strip"],
                "--strip is only valid with build",
            ),
            (
                vec!["check", "Main.tz", "--strip"],
                "--strip is only valid with build",
            ),
            (
                vec!["build", "Main.tz", "--strip", "-g"],
                "--strip cannot be combined with --debug-info: a debugger needs the symbols",
            ),
            (
                vec!["build", "Main.tz", "--strip", "--emit", "object"],
                "--strip requires native executable output (--emit exe)",
            ),
            (
                vec!["build", "Main.tz", "--strip", "--emit", "llvm"],
                "--strip requires native executable output (--emit exe)",
            ),
            (
                vec!["build", "Main.tz", "--strip", "--target", "wasm32"],
                wasm,
            ),
            (
                vec![
                    "build", "Main.tz", "--strip", "--target", "wasm32", "--emit", "object",
                ],
                wasm,
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        assert!(HELP.contains("--strip"));
    }

    #[test]
    fn subsystem_is_a_build_and_run_option() {
        assert_eq!(
            parse(&[
                "build",
                "Main.tz",
                "--target",
                "x86_64-pc-windows-msvc",
                "--subsystem",
                "windows"
            ])
            .unwrap()
            .options
            .subsystem,
            Some(driver::Subsystem::Windows)
        );
        assert_eq!(
            parse(&[
                "run",
                "Main.tz",
                "--target",
                "x86_64-pc-windows-gnu",
                "--subsystem",
                "console"
            ])
            .unwrap()
            .options
            .subsystem,
            Some(driver::Subsystem::Console)
        );
        assert_eq!(
            parse(&["build", "Main.tz"]).unwrap().options.subsystem,
            None
        );
        for (values, message) in [
            (
                vec![
                    "build",
                    "Main.tz",
                    "--subsystem",
                    "windows",
                    "--subsystem",
                    "console",
                ],
                "subsystem specified more than once",
            ),
            (
                vec!["build", "Main.tz", "--subsystem", "efi"],
                "--subsystem must be console or windows",
            ),
            (
                vec!["test", "Main.tz", "--subsystem", "windows"],
                "--subsystem is only valid with build or run",
            ),
            (
                vec!["check", "Main.tz", "--subsystem", "windows"],
                "--subsystem is only valid with build or run",
            ),
            (
                vec!["bench", "Main.tz", "--subsystem", "windows"],
                "--subsystem is only valid with build or run",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--subsystem",
                    "windows",
                    "--emit",
                    "object",
                ],
                "--subsystem requires native executable output (--emit exe)",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--subsystem",
                    "windows",
                    "--target",
                    "wasm32",
                ],
                "--subsystem requires native executable output (--emit exe)",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--subsystem",
                    "windows",
                    "--target",
                    "x86_64-unknown-linux-gnu",
                ],
                "--subsystem applies only to Windows targets; build for *-pc-windows-msvc or *-pc-windows-gnu, or remove it",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        assert!(HELP.contains("--subsystem console|windows"));
    }

    #[test]
    fn windows_hardening_options_parse_and_validate() {
        assert_eq!(
            parse(&["build", "Main.tz"]).unwrap().options.cet_compat,
            None
        );
        assert_eq!(parse(&["build", "Main.tz"]).unwrap().options.cf_guard, None);
        for cmd in ["build", "run", "test", "bench"] {
            assert_eq!(
                parse(&[cmd, "Main.tz", "--cet-compat", "off"])
                    .unwrap()
                    .options
                    .cet_compat,
                Some(false),
            );
            assert_eq!(
                parse(&[cmd, "Main.tz", "--cf-guard", "off"])
                    .unwrap()
                    .options
                    .cf_guard,
                Some(driver::CfGuard::Off),
            );
        }
        assert_eq!(
            parse(&[
                "build",
                "Main.tz",
                "--target",
                "x86_64-pc-windows-msvc",
                "--emit",
                "llvm",
                "--cf-guard",
                "checks",
            ])
            .unwrap()
            .options
            .cf_guard,
            Some(driver::CfGuard::Checks),
        );
        for (values, message) in [
            (
                vec![
                    "build",
                    "Main.tz",
                    "--cet-compat",
                    "off",
                    "--cet-compat",
                    "off",
                ],
                "cet-compat specified more than once",
            ),
            (
                vec!["build", "Main.tz", "--cet-compat", "strict"],
                "--cet-compat must be on or off",
            ),
            (
                vec!["check", "Main.tz", "--cet-compat", "off"],
                "--cet-compat is only valid with build, run, test, or bench",
            ),
            (
                vec!["build", "Main.tz", "--cet-compat", "on", "--emit", "object"],
                "--cet-compat on requires native executable or shared library output (--emit exe or --emit shared)",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--cf-guard",
                    "off",
                    "--cf-guard",
                    "tables",
                ],
                "cf-guard specified more than once",
            ),
            (
                vec!["build", "Main.tz", "--cf-guard", "ehcont"],
                "--cf-guard must be off, tables, or checks",
            ),
            (
                vec!["check", "Main.tz", "--cf-guard", "off"],
                "--cf-guard is only valid with build, run, test, or bench",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "x86_64-unknown-linux-gnu",
                    "--emit",
                    "llvm",
                    "--cf-guard",
                    "tables",
                ],
                "--cf-guard tables applies only to Windows MSVC targets",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        assert!(HELP.contains("--cet-compat on|off"));
        assert!(HELP.contains("--cf-guard off|tables|checks"));
    }

    /// What `validate_fast` says last, to options that pass all of its own checks: a host that has no
    /// translator (checked first), then a `tsuzuri` built without it. None where the backend is there.
    fn fast_unavailable() -> Option<String> {
        if !cfg!(all(
            any(
                target_os = "macos",
                target_os = "linux",
                target_os = "windows"
            ),
            any(target_arch = "aarch64", target_arch = "x86_64")
        )) {
            Some(format!(
                "--backend fast is not available on {}-{}; use --backend llvm",
                env::consts::OS,
                env::consts::ARCH
            ))
        } else if !cfg!(feature = "fast-backend") {
            Some("this tsuzuri was built without the fast backend; rebuild with cargo build --release --features fast-backend or use --backend llvm".to_owned())
        } else {
            None
        }
    }

    #[test]
    fn rejects_fast_backend_combinations() {
        let level = |flag: &str| {
            format!("--backend fast supports only -O0; remove {flag} or use --backend llvm")
        };
        let native = |other: &str| {
            format!(
                "--backend fast supports only the native target and wasm32; use --backend llvm for {other}"
            )
        };
        let wasm_option = |name: &str| {
            format!(
                "--backend fast does not support {name} for wasm32; remove it or use --backend llvm"
            )
        };
        let wasm_output = |kind: &str| {
            format!(
                "--backend fast produces only wasm and object outputs for wasm32; use --backend llvm for --emit {kind}"
            )
        };
        let output = |kind: &str| {
            format!(
                "--backend fast produces only exe and object outputs; use --backend llvm for --emit {kind}"
            )
        };
        let option = |name: &str| {
            format!("--backend fast does not support {name} yet; remove it or use --backend llvm")
        };
        let emit_target = "'--emit exe' requires '--target native'; '--emit wasm' requires '--target wasm32' or '--target wasm64'".to_owned();
        // The message does not name which profile option was given. The profile options are checked
        // after the others, so a host without the fast backend and a build without it say that first.
        let profile = fast_unavailable().unwrap_or_else(|| {
            "--backend fast cannot instrument or optimize with a profile; use --backend llvm with --profile-generate and --profile-use".to_owned()
        });
        let fast = |extra: &[&'static str]| {
            let mut values = vec!["build", "Main.tz", "--backend", "fast"];
            values.extend_from_slice(extra);
            values
        };
        let mut cases = vec![
            (
                vec!["build", "Main.tz", "--backend", "gcc"],
                "backend must be 'llvm' or 'fast'".to_owned(),
            ),
            (
                vec!["build", "Main.tz", "--backend"],
                "--backend needs a value".to_owned(),
            ),
            (
                vec!["build", "Main.tz", "--backend", "fast", "--backend", "fast"],
                "backend specified more than once".to_owned(),
            ),
            (
                vec!["build", "Main.tz", "--backend", "fast", "--backend", "llvm"],
                "backend specified more than once".to_owned(),
            ),
        ];
        for action in ["check", "fmt", "doc", "bench"] {
            for backend in ["fast", "llvm"] {
                cases.push((
                    vec![action, "Main.tz", "--backend", backend],
                    "--backend applies only to build, run, and test".to_owned(),
                ));
            }
        }
        for flag in ["-O1", "-O2", "-O3", "-Os", "-Oz"] {
            cases.push((fast(&[flag]), level(flag)));
        }
        cases.extend([
            (fast(&["--target", "wasm64"]), native("wasm64")),
            (fast(&["--target", "wasm32", "-O3"]), level("-O3")),
            (
                fast(&["--target", "x86_64-unknown-linux-gnu"]),
                native("--target x86_64-unknown-linux-gnu"),
            ),
            (
                fast(&["--target", "wasm32", "--wasm-feature", "simd128"]),
                wasm_option("--wasm-feature simd128"),
            ),
            (
                fast(&["--target", "wasm32", "--wasm-host", "wasi"]),
                wasm_option("--wasm-host"),
            ),
            (
                fast(&["--target", "wasm32", "--wasm-feature", "threads"]),
                wasm_option("--wasm-feature threads"),
            ),
            (
                fast(&["--target", "wasm32", "--wasm-feature", "jspi"]),
                wasm_option("--wasm-feature jspi"),
            ),
            (
                fast(&["--target", "wasm32", "--wasm-feature", "webgpu"]),
                wasm_option("--wasm-feature webgpu"),
            ),
            (
                fast(&["--target", "wasm32", "--wasm-feature", "net"]),
                wasm_option("--wasm-feature net"),
            ),
            (
                fast(&["--target", "wasm32", "--wasm-feature", "tail-call"]),
                wasm_option("--wasm-feature tail-call"),
            ),
            (fast(&["--target", "wasm32", "-g"]), wasm_option("-g")),
            (
                fast(&["--target", "wasm32", "--wasm-opt"]),
                wasm_option("--wasm-opt"),
            ),
            (
                fast(&["--target", "wasm32", "--emit", "llvm"]),
                wasm_output("llvm"),
            ),
            (
                fast(&["--target", "wasm32", "--emit", "bindings-js"]),
                wasm_output("bindings-js"),
            ),
            (fast(&["--emit", "llvm"]), output("llvm")),
            (fast(&["--emit", "header"]), output("header")),
            (fast(&["--emit", "wgsl"]), output("wgsl")),
            (fast(&["--emit", "wgsl-relaxed"]), output("wgsl-relaxed")),
            (fast(&["--emit", "spirv"]), output("spirv")),
            (fast(&["--emit", "spirv-relaxed"]), output("spirv-relaxed")),
            (fast(&["--emit", "shared"]), output("shared")),
            (fast(&["--emit", "bitcode"]), output("bitcode")),
            (fast(&["--profile-generate", "prof"]), profile.clone()),
            (fast(&["--profile-use", "p.profdata"]), profile.clone()),
            (fast(&["--emit", "bindings-cs"]), output("bindings-cs")),
            (fast(&["--emit", "bindings-py"]), output("bindings-py")),
            (fast(&["--emit", "bindings-cpp"]), output("bindings-cpp")),
            (
                fast(&["--emit", "bindings-swift"]),
                output("bindings-swift"),
            ),
            (fast(&["--cpu", "native"]), option("--cpu native")),
            // An `--emit` that its `--target` cannot give is an error for every backend, on every
            // host, and it is reported as the LLVM backend does: `--backend llvm` is no way out.
            (fast(&["--emit", "wasm"]), emit_target.clone()),
            (
                fast(&["--target", "wasm32", "--emit", "exe"]),
                emit_target.clone(),
            ),
            (
                fast(&["--emit", "bindings-js"]),
                "'--emit bindings-js' requires '--target wasm32'".to_owned(),
            ),
            (
                fast(&["--target", "wasm32", "--emit", "shared"]),
                "'--emit shared' requires '--target native'".to_owned(),
            ),
        ]);
        for (values, message) in cases {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        // The default code generator keeps every option it had.
        for values in [
            vec!["build", "Main.tz", "--backend", "llvm", "-O2", "-g"],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "llvm",
                "--target",
                "wasm32",
            ],
            vec!["build", "Main.tz", "--backend", "llvm", "--cpu", "native"],
            vec!["run", "Main.tz", "--backend", "llvm", "-Oz"],
        ] {
            let options = parse(&values).unwrap().options;
            assert_eq!(options.backend, Backend::Llvm, "{values:?}");
        }
        assert!(HELP.contains("--backend llvm|fast"));
        // fast translates wasm32 too: the help says what it takes and what stays with llvm.
        assert!(HELP.contains("--emit wasm|object"));
        assert!(HELP.contains("--wasm-feature, --wasm-host, --wasm-opt, and -g"));
        assert!(!HELP.contains("WebAssembly stay with llvm"));
    }

    #[test]
    fn accepts_fast_backend_at_o0() {
        let unavailable = fast_unavailable();
        for values in [
            vec!["build", "Main.tz", "--backend", "fast"],
            vec!["run", "Main.tz", "--backend", "fast"],
            vec!["Main.tz", "--backend", "fast", "-O0"],
            vec!["build", "Main.tz", "--backend", "fast", "--emit", "object"],
            vec!["build", "Main.tz", "--backend", "fast", "--emit", "exe"],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "fast",
                "--target",
                "wasm32",
            ],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "fast",
                "--target",
                "wasm32",
                "--emit",
                "object",
            ],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "fast",
                "--target",
                "wasm32",
                "--wasm-max-memory",
                "64MiB",
                "--wasm-stack-size",
                "128KiB",
            ],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "fast",
                "--target",
                "wasm32",
                "--trap-info",
                "--allocator",
                "counting",
            ],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "fast",
                "--allocator",
                "small",
            ],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "fast",
                "--allocator",
                "counting",
                "--emit",
                "object",
            ],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "fast",
                "--freestanding",
                "--allocator",
                "host",
                "--emit",
                "object",
            ],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "fast",
                "--trap-info",
                "--strip",
                "--no-cache",
                "--debug-output",
            ],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "fast",
                "--allocator",
                "host",
                "--emit",
                "object",
            ],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "fast",
                "--allocator",
                "system",
                "-l",
                "m",
                "-L",
                ".",
            ],
        ] {
            match (parse(&values), &unavailable) {
                (Ok(arguments), None) => {
                    assert_eq!(arguments.options.backend, Backend::Fast, "{values:?}");
                    assert_eq!(arguments.options.optimization, OptLevel::O0, "{values:?}");
                }
                (Err(message), Some(expected)) => assert_eq!(&message, expected, "{values:?}"),
                (result, _) => panic!("{values:?}: {:?}", result.map(|_| ())),
            }
        }
        for values in [
            vec!["build", "Main.tz", "--backend", "fast", "-g"],
            vec![
                "build",
                "Main.tz",
                "--backend",
                "fast",
                "--debug-info",
                "--emit",
                "object",
            ],
            vec![
                "test",
                "Main.tz",
                "--index",
                "0",
                "-g",
                "-o",
                "tests",
                "--backend",
                "fast",
            ],
        ] {
            if cfg!(target_os = "windows") {
                assert_eq!(
                    parse(&values).unwrap_err(),
                    "--backend fast does not support -g on Windows; remove -g or use --backend llvm",
                    "{values:?}"
                );
            } else {
                match (parse(&values), &unavailable) {
                    (Ok(arguments), None) => {
                        assert_eq!(arguments.options.backend, Backend::Fast, "{values:?}");
                        assert_eq!(arguments.options.optimization, OptLevel::O0, "{values:?}");
                    }
                    (Err(message), Some(expected)) => {
                        assert_eq!(&message, expected, "{values:?}")
                    }
                    (result, _) => panic!("{values:?}: {:?}", result.map(|_| ())),
                }
            }
        }
        let win_trap_obj = vec![
            "build",
            "Main.tz",
            "--backend",
            "fast",
            "--trap-mode",
            "return",
            "--emit",
            "object",
        ];
        if cfg!(target_os = "windows") {
            assert_eq!(
                parse(&win_trap_obj).unwrap_err(),
                "--backend fast does not support --trap-mode return with --emit object on Windows; build an executable or use --backend llvm"
            );
        } else {
            match (parse(&win_trap_obj), &unavailable) {
                (Ok(arguments), None) => {
                    assert_eq!(arguments.options.backend, Backend::Fast);
                }
                (Err(message), Some(expected)) => assert_eq!(&message, expected),
                (result, _) => panic!("{win_trap_obj:?}: {:?}", result.map(|_| ())),
            }
        }
        // Without the option, the options are the ones of the default code generator.
        for action in ["build", "run"] {
            let options = parse(&[action, "Main.tz"]).unwrap().options;
            assert_eq!(options.backend, Backend::Llvm);
            assert_eq!(options.optimization, OptLevel::O3);
        }
        let llvm = parse(&["build", "Main.tz", "--backend", "llvm"])
            .unwrap()
            .options;
        assert_eq!(llvm.backend, Backend::Llvm);
        assert_eq!(llvm.optimization, OptLevel::O3);
    }

    #[test]
    fn wasm_opt_is_a_build_option_for_wasm32_output() {
        let wasm_opt = |values: &[&str]| parse(values).map(|arguments| arguments.options.wasm_opt);
        assert_eq!(
            wasm_opt(&[
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-opt",
                "-Oz"
            ]),
            Ok(true)
        );
        assert_eq!(
            wasm_opt(&[
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-feature",
                "simd128",
                "--wasm-opt"
            ]),
            Ok(true)
        );
        // Nothing asks for the tool unless the flag is there.
        assert_eq!(
            wasm_opt(&["build", "Main.tz", "--target", "wasm32"]),
            Ok(false)
        );
        let output = "--wasm-opt requires WASM output (--target wasm32, --emit wasm)";
        for (values, message) in [
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-opt",
                    "--wasm-opt",
                ],
                "wasm-opt specified more than once",
            ),
            (
                vec!["run", "Main.tz", "--wasm-opt"],
                "--wasm-opt is only valid with build",
            ),
            (
                vec!["test", "Main.tz", "--wasm-opt"],
                "--wasm-opt is only valid with build",
            ),
            (vec!["build", "Main.tz", "--wasm-opt"], output),
            (
                vec!["build", "Main.tz", "--target", "wasm64", "--wasm-opt"],
                output,
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--emit",
                    "object",
                    "--wasm-opt",
                ],
                output,
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "threads",
                    "--wasm-opt",
                ],
                "--wasm-opt cannot be combined with --wasm-feature threads",
            ),
            (
                vec!["build", "Main.tz", "--target", "wasm32", "-g", "--wasm-opt"],
                "--wasm-opt cannot be combined with --debug-info: the optimizer rewrites the code the names and debug information describe",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        assert!(HELP.contains("--wasm-opt") && HELP.contains("TSUZURI_WASM_OPT"));
    }

    #[test]
    fn test_discovery_and_index_arguments_are_scoped() {
        let arguments =
            parse(&["test", "Specs.tz", "--list", "--index", "0", "--index", "2"]).unwrap();
        assert!(arguments.test_list);
        assert_eq!(arguments.test_indices, vec![0, 2]);
        for values in [
            vec!["check", "Specs.tz", "--list"],
            vec!["run", "Main.tz", "--index", "0"],
            vec!["test", "Specs.tz", "--list", "--list"],
            vec!["test", "Specs.tz", "--index", "-1"],
            vec!["test", "Specs.tz", "--index", ""],
        ] {
            assert!(parse(&values).is_err(), "{values:?}");
        }
    }

    #[test]
    fn wasm_host_selects_wasi_for_wasm32_output_only() {
        let host = |extra: &[&str]| {
            let mut values = vec!["build", "Main.tz"];
            values.extend_from_slice(extra);
            parse(&values)
        };
        for emit in ["wasm", "object"] {
            let hosted =
                host(&["--target", "wasm32", "--emit", emit, "--wasm-host", "wasi"]).unwrap();
            assert_eq!(hosted.options.wasm_host, Some(WasmHost::Wasi), "{emit}");
        }
        assert_eq!(
            host(&["--target", "wasm32"]).unwrap().options.wasm_host,
            None
        );
        // LLVM IR is refused: the WASI runtime (src/runtime/os-wasi.c) is compiled in only for objects and WASM.
        let requires = "--wasm-host wasi requires wasm32 object or WASM output";
        for values in [
            vec!["--wasm-host", "wasi"],
            vec!["--target", "wasm64", "--wasm-host", "wasi"],
            vec![
                "--target",
                "wasm32",
                "--emit",
                "llvm",
                "--wasm-host",
                "wasi",
            ],
            vec![
                "--target",
                "wasm32",
                "--emit",
                "header",
                "--wasm-host",
                "wasi",
            ],
        ] {
            assert_eq!(host(&values).unwrap_err(), requires, "{values:?}");
        }
        assert_eq!(
            host(&["--target", "wasm32", "--wasm-host", "nope"]).unwrap_err(),
            "unknown wasm host 'nope'; the supported host is wasi"
        );
        assert_eq!(
            host(&[
                "--target",
                "wasm32",
                "--wasm-host",
                "wasi",
                "--wasm-host",
                "wasi"
            ])
            .unwrap_err(),
            "--wasm-host specified more than once"
        );
        assert_eq!(
            host(&[
                "--target",
                "wasm32",
                "--emit",
                "object",
                "--wasm-feature",
                "threads",
                "--wasm-host",
                "wasi"
            ])
            .unwrap_err(),
            "--wasm-host wasi cannot be combined with --wasm-feature threads"
        );
        for action in ["check", "run", "test"] {
            assert_eq!(
                parse(&[action, "Main.tz", "--wasm-host", "wasi"]).unwrap_err(),
                "--wasm-host is only valid with build",
                "{action}"
            );
        }
    }

    #[test]
    fn docs_requires_output_and_rejects_build_options() {
        let arguments = parse(&["doc", "Library.tz", "-o", "docs", "--json"]).unwrap();
        assert_eq!(arguments.action, Action::Doc);
        assert_eq!(arguments.output.as_deref(), Some(Path::new("docs")));
        assert!(arguments.json);
        assert!(parse(&["doc", "Library.tz"]).is_err());
        for option in [
            vec!["--emit", "llvm"],
            vec!["--cpu", "generic"],
            vec!["-O0"],
            vec!["-g"],
            vec!["--debug-output"],
            vec!["--trap-info"],
            vec!["--wasm-feature", "simd128"],
            vec!["--wasm-feature", "tail-call"],
        ] {
            let mut values = vec!["doc", "Library.tz", "-o", "docs"];
            values.extend(option);
            assert!(parse(&values).is_err(), "{values:?}");
        }
    }

    #[test]
    fn selects_target_defaults_and_honors_path_separator() {
        assert!(
            !parse(&["build", "Main.tz", "--no-cache"])
                .unwrap()
                .options
                .cache
        );
        assert!(
            !parse(&["run", "Main.tz", "--no-cache"])
                .unwrap()
                .options
                .cache
        );
        assert!(parse(&["check", "Main.tz", "--no-cache"]).is_err());
        assert!(parse(&["build", "Main.tz", "--no-cache", "--no-cache"]).is_err());
        assert_eq!(
            parse(&["build", "Kernel.tz", "--emit", "wgsl"])
                .unwrap()
                .options
                .emit,
            Emit::Wgsl
        );
        assert!(parse(&["build", "Kernel.tz", "--emit", "wgsl", "-O3"]).is_err());
        assert!(parse(&["build", "Kernel.tz", "--emit", "wgsl", "--target", "wasm32"]).is_err());
        assert_eq!(
            parse(&["build", "Kernel.tz", "--emit", "wgsl-relaxed"])
                .unwrap()
                .options
                .emit,
            Emit::WgslRelaxed
        );
        for extra in [
            vec!["-O3"],
            vec!["--target", "wasm32"],
            vec!["--cpu", "native"],
        ] {
            let mut values = vec!["build", "Kernel.tz", "--emit", "wgsl-relaxed"];
            values.extend(extra);
            assert!(parse(&values).is_err(), "{values:?}");
        }
        for (name, emit) in [
            ("spirv", Emit::Spirv),
            ("spirv-relaxed", Emit::SpirvRelaxed),
        ] {
            assert_eq!(
                parse(&["build", "Kernel.tz", "--emit", name])
                    .unwrap()
                    .options
                    .emit,
                emit
            );
            for extra in [
                vec!["-O3"],
                vec!["--target", "wasm32"],
                vec!["--cpu", "native"],
            ] {
                let mut values = vec!["build", "Kernel.tz", "--emit", name];
                values.extend(extra);
                let error = parse(&values).unwrap_err();
                assert_eq!(
                    error, "SPIR-V output does not use target, optimization, or CPU options",
                    "{values:?}"
                );
            }
        }
        let threads = parse(&[
            "build",
            "Main.tz",
            "--target",
            "wasm32",
            "--wasm-feature",
            "threads",
            "--wasm-feature",
            "simd128",
        ])
        .unwrap();
        assert!(threads.options.wasm_threads && threads.options.wasm_simd);
        for values in [
            vec!["build", "Main.tz", "--wasm-feature", "threads"],
            vec!["check", "Main.tz", "--wasm-feature", "threads"],
            vec!["run", "Main.tz", "--wasm-feature", "threads"],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--emit",
                "llvm",
                "--wasm-feature",
                "threads",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--emit",
                "header",
                "--wasm-feature",
                "threads",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-feature",
                "threads",
                "--wasm-feature",
                "threads",
            ],
        ] {
            assert!(parse(&values).is_err(), "{values:?}");
        }
        assert!(
            parse(&[
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-feature",
                "simd128"
            ])
            .unwrap()
            .options
            .wasm_simd
        );
        for values in [
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-feature",
                "jspi",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm64",
                "--emit",
                "llvm",
                "--wasm-feature",
                "jspi",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--emit",
                "bindings-js",
                "--wasm-feature",
                "jspi",
            ],
        ] {
            assert!(parse(&values).unwrap().options.wasm_jspi, "{values:?}");
        }
        let net = parse(&[
            "build",
            "Main.tz",
            "--target",
            "wasm32",
            "--wasm-feature",
            "jspi",
            "--wasm-feature",
            "net",
            "--emit",
            "bindings-js",
        ])
        .unwrap()
        .options;
        assert!(net.wasm_net && net.wasm_jspi);
        assert!(!parse(&["build", "Main.tz"]).unwrap().options.wasm_net);
        // `tail-call` (PM09) goes with the other features and with the three outputs that carry
        // WebAssembly instructions, for wasm32 and wasm64.
        assert!(!parse(&["build", "Main.tz"]).unwrap().options.wasm_tail_call);
        for values in [
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-feature",
                "tail-call",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--emit",
                "object",
                "--wasm-feature",
                "tail-call",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--emit",
                "llvm",
                "--wasm-feature",
                "tail-call",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm64",
                "--emit",
                "llvm",
                "--wasm-feature",
                "tail-call",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-feature",
                "threads",
                "--wasm-feature",
                "simd128",
                "--wasm-feature",
                "tail-call",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-feature",
                "tail-call",
                "--wasm-host",
                "wasi",
            ],
        ] {
            assert!(parse(&values).unwrap().options.wasm_tail_call, "{values:?}");
        }
        for (values, message) in [
            (
                vec!["build", "Main.tz", "--wasm-feature", "tail-call"],
                "--wasm-feature tail-call requires wasm32 or wasm64 object, LLVM IR, or WASM output",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--emit",
                    "header",
                    "--wasm-feature",
                    "tail-call",
                ],
                "--wasm-feature tail-call requires wasm32 or wasm64 object, LLVM IR, or WASM output",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--emit",
                    "bindings-js",
                    "--wasm-feature",
                    "tail-call",
                ],
                "--wasm-feature is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "tail-call",
                    "--wasm-feature",
                    "tail-call",
                ],
                "WASM feature specified more than once",
            ),
            (
                vec!["run", "Main.tz", "--wasm-feature", "tail-call"],
                "--wasm-feature is only valid with build",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--emit",
                    "wgsl",
                    "--wasm-feature",
                    "tail-call",
                ],
                "WGSL output does not use target, CPU, debug, or WASM feature options",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        for (values, message) in [
            (
                vec!["run", "Main.tz", "--wasm-feature", "jspi"],
                "--wasm-feature is only valid with build",
            ),
            (
                vec!["build", "Main.tz", "--wasm-feature", "jspi"],
                "--wasm-feature jspi requires wasm32 or wasm64 object, LLVM IR, WASM, or JavaScript bindings output",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--emit",
                    "header",
                    "--wasm-feature",
                    "jspi",
                ],
                "--wasm-feature jspi requires wasm32 or wasm64 object, LLVM IR, WASM, or JavaScript bindings output",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "jspi",
                    "--wasm-feature",
                    "threads",
                ],
                "--wasm-feature jspi cannot be combined with --wasm-feature threads or --wasm-host",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "jspi",
                    "--wasm-host",
                    "wasi",
                ],
                "--wasm-feature jspi cannot be combined with --wasm-feature threads or --wasm-host",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "jspi",
                    "--wasm-feature",
                    "jspi",
                ],
                "WASM feature specified more than once",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "asyncify",
                ],
                "supported WASM features are 'simd128', 'threads', 'jspi', 'webgpu', 'net', and 'tail-call'; relaxed SIMD is not supported",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm64",
                    "--wasm-feature",
                    "webgpu",
                ],
                "--wasm-feature webgpu requires wasm32 object, LLVM IR, or WASM output; the JavaScript bindings do not provide the WebGPU imports, so instantiate the module with createGpuImports of src/runtime/webgpu.mjs",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "webgpu",
                    "--wasm-feature",
                    "threads",
                ],
                "--wasm-feature webgpu cannot be combined with --wasm-feature threads or --wasm-host: its imports suspend the WebAssembly stack with JavaScript Promise Integration",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "net",
                ],
                "--wasm-feature net requires --wasm-feature jspi: a blocking socket call suspends the WebAssembly stack with JavaScript Promise Integration while the host works",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--emit",
                    "wgsl",
                    "--wasm-feature",
                    "webgpu",
                ],
                "WGSL output does not use target, CPU, debug, or WASM feature options",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm64",
                    "--emit",
                    "llvm",
                    "--wasm-feature",
                    "jspi",
                    "--wasm-feature",
                    "net",
                ],
                "--wasm-feature net requires wasm32 object, LLVM IR, WASM, or JavaScript bindings output",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "jspi",
                    "--wasm-feature",
                    "net",
                    "--wasm-feature",
                    "threads",
                ],
                "--wasm-feature jspi cannot be combined with --wasm-feature threads or --wasm-host",
            ),
            (
                vec!["run", "Main.tz", "--wasm-feature", "net"],
                "--wasm-feature is only valid with build",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        assert!(
            parse(&["build", "Main.tz", "-g"])
                .unwrap()
                .options
                .debug_info
        );
        assert!(
            parse(&["run", "Main.tz", "--debug-info"])
                .unwrap()
                .options
                .debug_info
        );
        for values in [
            ["check", "Main.tz", "-g"],
            ["fmt", "Main.tz", "-g"],
            ["test", "Main.tz", "-g"],
        ] {
            assert!(parse(&values).is_err());
        }
        // G16 Phase 2: `test --index N -g -o PATH` builds one test's runner for a debugger.
        let debug = parse(&["test", "Main.tz", "--index", "1", "-g", "-o", "runner"]).unwrap();
        assert!(debug.options.debug_info);
        assert_eq!(debug.output.as_deref(), Some(Path::new("runner")));
        assert_eq!(debug.test_indices, [1]);
        for values in [
            vec!["test", "Main.tz", "-g", "-o", "runner"],
            vec![
                "test", "Main.tz", "--index", "1", "--index", "2", "-g", "-o", "r",
            ],
            vec!["test", "Main.tz", "--index", "1", "-g"],
            vec!["test", "Main.tz", "--index", "1", "-o", "runner"],
            vec!["test", "Main.tz", "--index", "1", "--list", "-g", "-o", "r"],
            vec![
                "test", "Main.tz", "--index", "1", "--filter", "x", "-g", "-o", "r",
            ],
            vec![
                "test", "Main.tz", "--index", "1", "--target", "wasm32", "-g", "-o", "r",
            ],
        ] {
            assert!(parse(&values).is_err(), "{values:?}");
        }
        assert_eq!(parse(&["lsp"]).unwrap().action, Action::Lsp);
        for options in [["lsp", "-O0"], ["lsp", "--json"], ["lsp", "Main.tz"]] {
            assert!(parse(&options).is_err());
        }
        let tests = parse(&[
            "test", "Sources", "--filter", "name", "--target", "wasm32", "--json",
        ])
        .unwrap();
        assert_eq!(tests.action, Action::Test);
        assert_eq!(tests.options.optimization, OptLevel::O0);
        assert_eq!(tests.test_filter.as_deref(), Some("name"));
        let formatting = parse(&["fmt", "--check", "Sources", "--json"]).unwrap();
        assert_eq!(formatting.action, Action::Fmt);
        assert!(formatting.format_check);
        for action in ["check", "build", "run"] {
            assert!(
                parse(&[action, "Main.tz", "--deny-warnings", "--json"])
                    .unwrap()
                    .deny_warnings
            );
        }
        let arguments = parse(&["build", "A.tz", "--target", "wasm32", "-O0"]).unwrap();
        assert_eq!(arguments.options.emit, Emit::Wasm);
        assert_eq!(arguments.options.optimization, OptLevel::O0);
        for (kind, emit) in [
            ("shared", Emit::Shared),
            ("bindings-cs", Emit::BindingsCs),
            ("bindings-py", Emit::BindingsPy),
            ("bindings-cpp", Emit::BindingsCpp),
            ("bindings-swift", Emit::BindingsSwift),
        ] {
            if cfg!(windows) && emit == Emit::Shared {
                continue;
            }
            let parsed = parse(&["build", "A.tz", "--emit", kind]).unwrap();
            assert_eq!(parsed.options.emit, emit);
            // The trap table belongs to the library, not to its bindings.
            let trapping =
                parse(&["build", "A.tz", "--emit", kind, "--trap-mode", "return"]).unwrap();
            assert_eq!(trapping.options.trap_info, emit == Emit::Shared);
        }
        if !cfg!(windows) {
            // A shared library links like an executable, so it takes link inputs.
            let linked = parse(&["build", "A.tz", "--emit", "shared", "-l", "m"]).unwrap();
            assert_eq!(linked.links.libraries, ["m"]);
            assert!(links_apply(Action::Build, &linked.options));
        }
        let bindings = parse(&[
            "build",
            "A.tz",
            "--target",
            "wasm32",
            "--emit",
            "bindings-js",
            "-O3",
            "-o",
            "out/api.mjs",
        ])
        .unwrap();
        assert_eq!(bindings.options.emit, Emit::BindingsJs);
        assert_eq!(
            bindings.options.output_path(Path::new("dir/A.tz")),
            Path::new("dir/A.mjs")
        );
        for (values, message) in [
            (
                vec!["build", "A.tz", "--emit", "bindings-ts"],
                "emit kind must be exe, object, llvm, header, wasm, wgsl, wgsl-relaxed, spirv, spirv-relaxed, shared, bitcode, bindings-js, bindings-cs, bindings-py, bindings-cpp, bindings-swift, app, or tzlib",
            ),
            (
                vec!["build", "A.tz", "--emit", "bindings-js"],
                "'--emit bindings-js' requires '--target wasm32'",
            ),
            (
                vec![
                    "build",
                    "A.tz",
                    "--target",
                    "wasm64",
                    "--emit",
                    "bindings-js",
                ],
                "'--emit bindings-js' requires '--target wasm32'",
            ),
            (
                vec![
                    "build",
                    "A.tz",
                    "--target",
                    "wasm32",
                    "--emit",
                    "bindings-js",
                    "--trap-info",
                ],
                "--trap-info is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                vec![
                    "build",
                    "A.tz",
                    "--target",
                    "wasm32",
                    "--emit",
                    "bindings-js",
                    "--wasm-feature",
                    "simd128",
                ],
                "--wasm-feature is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                vec![
                    "build",
                    "A.tz",
                    "--target",
                    "wasm32",
                    "--emit",
                    "bindings-js",
                    "-o",
                    "api.js",
                ],
                "bindings output must end with '.mjs'; declarations are written next to it as '<name>.d.mts'",
            ),
            (
                vec![
                    "build",
                    "A.tz",
                    "--target",
                    "wasm32",
                    "--emit",
                    "bindings-js",
                    "--cpu",
                    "native",
                ],
                "'--cpu native' requires native executable or object output",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        let arguments = parse(&["--", "-project/Main.tz"]).unwrap();
        assert_eq!(arguments.input, Path::new("-project/Main.tz"));
        assert!(parse(&["run", "Main.tz", "--target", "wasm32"]).is_err());
        assert_eq!(parse(&["run", "app"]).unwrap().input, Path::new("app"));
        assert_eq!(
            parse(&["run", "app", "--cpu", "native"])
                .unwrap()
                .options
                .cpu,
            Cpu::Native
        );
        assert_eq!(
            parse(&["build", "Main.tz"]).unwrap().options.cpu,
            Cpu::Generic
        );
    }

    #[test]
    fn rejects_removed_edition_and_warn_canonical_flags() {
        for (values, message) in [
            (
                vec!["check", "Main.tz", "--edition", "2028"],
                "unknown option '--edition'; use --help",
            ),
            (
                vec!["check", "Main.tz", "--warn", "canonical"],
                "unknown warning 'canonical' for --warn; supported: implicit-copy, untrusted-extern, unwrap",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
    }

    #[test]
    fn parses_notarize_arguments() {
        let scratch = std::env::temp_dir().join(format!("tsuzuri-m16-args-{}", std::process::id()));
        let app = scratch.join("Probe.app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(scratch.join("File.app"), "").unwrap();
        let parse = |values: &[&OsStr]| {
            let values: Vec<OsString> = values.iter().map(|value| value.to_os_string()).collect();
            parse_notarize_arguments(&values)
        };
        let app_arg = app.as_os_str();
        let profile = OsStr::new("--keychain-profile");
        let name = OsStr::new("release profile");
        let expected = NotarizeArguments {
            app: app.clone(),
            profile: "release profile".to_owned(),
        };
        assert_eq!(parse(&[app_arg, profile, name]).unwrap(), expected);
        assert_eq!(parse(&[profile, name, app_arg]).unwrap(), expected);
        assert_eq!(
            parse(&[profile, name, OsStr::new("--"), app_arg]).unwrap(),
            expected
        );
        let file = scratch.join("File.app");
        let missing = scratch.join("Missing.app");
        let plain = scratch.join("Probe");
        std::fs::create_dir_all(&plain).unwrap();
        for (values, kind, message) in [
            (
                vec![app_arg],
                DiagnosticKind::UsageError,
                "notarize needs --keychain-profile NAME; create the profile once with xcrun notarytool store-credentials".to_owned(),
            ),
            (
                vec![app_arg, profile],
                DiagnosticKind::OptionMissingValue,
                "--keychain-profile needs the name of a keychain profile".to_owned(),
            ),
            (
                vec![app_arg, profile, OsStr::new("--json")],
                DiagnosticKind::OptionMissingValue,
                "--keychain-profile needs the name of a keychain profile".to_owned(),
            ),
            (
                vec![app_arg, profile, name, profile, name],
                DiagnosticKind::DuplicateOption,
                "--keychain-profile may be given once".to_owned(),
            ),
            (
                vec![profile, name],
                DiagnosticKind::UsageError,
                format!("notarize takes one .app bundle; {NOTARIZE_USAGE}"),
            ),
            (
                vec![app_arg, app_arg, profile, name],
                DiagnosticKind::UsageError,
                format!("notarize takes one .app bundle; {NOTARIZE_USAGE}"),
            ),
            (
                vec![app_arg, profile, name, OsStr::new("--json")],
                DiagnosticKind::UsageError,
                format!("unknown notarize option '--json'; {NOTARIZE_USAGE}"),
            ),
            (
                vec![file.as_os_str(), profile, name],
                DiagnosticKind::UsageError,
                format!(
                    "'{}' is not an .app directory; notarize takes the bundle that build --emit app wrote",
                    file.display()
                ),
            ),
            (
                vec![missing.as_os_str(), profile, name],
                DiagnosticKind::UsageError,
                format!(
                    "'{}' is not an .app directory; notarize takes the bundle that build --emit app wrote",
                    missing.display()
                ),
            ),
            (
                vec![plain.as_os_str(), profile, name],
                DiagnosticKind::UsageError,
                format!(
                    "'{}' is not an .app directory; notarize takes the bundle that build --emit app wrote",
                    plain.display()
                ),
            ),
        ] {
            let error = parse(&values).unwrap_err();
            assert_eq!(error.kind, Some(kind.id()), "{values:?}");
            assert_eq!(error.message, message, "{values:?}");
        }
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn parses_audit_arguments() {
        let parse = |values: &[&str]| {
            let values: Vec<OsString> = values.iter().map(OsString::from).collect();
            parse_audit_arguments(&values).ok()
        };
        assert_eq!(
            parse(&[]),
            Some(AuditArguments {
                path: PathBuf::from("."),
                json: false,
                deny_warnings: false,
                target: None,
            })
        );
        assert_eq!(
            parse(&["app", "--json", "--deny-warnings"]),
            Some(AuditArguments {
                path: PathBuf::from("app"),
                json: true,
                deny_warnings: true,
                target: None,
            })
        );
        // E31: `--target` names the target whose sources are checked.
        for (name, target) in [
            ("native", (Target::Native, None)),
            ("wasm32", (Target::Wasm32, None)),
            (
                "x86_64-pc-windows-msvc",
                (Target::Native, Some(Triple::X86_64WindowsMsvc)),
            ),
        ] {
            assert_eq!(
                parse(&["app", "--target", name]).map(|arguments| arguments.target),
                Some(Some(target)),
                "{name}"
            );
        }
        assert_eq!(
            parse(&["--", "--target"]).map(|arguments| (arguments.path, arguments.target)),
            Some((PathBuf::from("--target"), None))
        );
        assert_eq!(
            parse(&["--", "--json"]).map(|arguments| (arguments.path, arguments.json)),
            Some((PathBuf::from("--json"), false))
        );
        for invalid in [
            &["--frobnicate"][..],
            &["a", "b"],
            &["--json", "--json"],
            &["--deny-warnings", "--deny-warnings"],
            &["-o", "out"],
            &["--target"],
            &["--target", "x86_64-unknown-haiku"],
            &["--target", "native", "--target", "wasm32"],
        ] {
            assert_eq!(parse(invalid), None, "{invalid:?}");
        }
        // E31: an unknown target is reported as `check` reports it, the rest as a usage error.
        let error = |values: &[&str]| {
            let values: Vec<OsString> = values.iter().map(OsString::from).collect();
            let error = parse_audit_arguments(&values).unwrap_err();
            (error.code, error.kind, error.message.clone())
        };
        assert_eq!(
            error(&["app", "--target", "x86_64-unknown-haiku"]),
            (
                "E2000",
                Some("unknown_target"),
                tsuzuri::target::unknown_target_message("x86_64-unknown-haiku")
            )
        );
        assert_eq!(
            parse_arguments(&[
                OsString::from("check"),
                OsString::from("app"),
                OsString::from("--target"),
                OsString::from("x86_64-unknown-haiku"),
            ])
            .unwrap_err()
            .message,
            tsuzuri::target::unknown_target_message("x86_64-unknown-haiku")
        );
        assert_eq!(error(&["--target"]).2, AUDIT_USAGE);
    }

    #[test]
    fn parses_report_parallel() {
        let arguments = parse(&["check", "Main.tz", "--report", "parallel"]).unwrap();
        assert_eq!(arguments.report, Some(Report::Parallel));
        let specialization = parse(&["check", "Main.tz", "--report", "specialization"]).unwrap();
        assert_eq!(specialization.report, Some(Report::Specialization));
        assert_eq!(parse(&["check", "Main.tz"]).unwrap().report, None);
        for (values, message) in [
            (
                vec!["check", "Main.tz", "--report"],
                "--report requires a report name; supported: parallel, specialization",
            ),
            (
                vec!["check", "Main.tz", "--report", "copies"],
                "unknown report 'copies' for --report; supported: parallel, specialization",
            ),
            (
                vec![
                    "check", "Main.tz", "--report", "parallel", "--report", "parallel",
                ],
                "report parallel specified more than once",
            ),
            (
                vec![
                    "check",
                    "Main.tz",
                    "--report",
                    "specialization",
                    "--report",
                    "specialization",
                ],
                "report specialization specified more than once",
            ),
            (
                vec![
                    "check",
                    "Main.tz",
                    "--report",
                    "parallel",
                    "--report",
                    "specialization",
                ],
                "only one --report may be specified",
            ),
            (
                vec!["build", "Main.tz", "--report", "parallel"],
                "--report is only valid with check",
            ),
            (
                vec!["build", "Main.tz", "--report", "specialization"],
                "--report is only valid with check",
            ),
            (
                vec![
                    "check",
                    "Main.tz",
                    "--report",
                    "parallel",
                    "--contracts",
                    "prove",
                ],
                "--report parallel cannot be combined with --contracts prove; run them separately",
            ),
            (
                vec![
                    "check",
                    "Main.tz",
                    "--report",
                    "specialization",
                    "--contracts",
                    "prove",
                ],
                "--report specialization cannot be combined with --contracts prove; run them separately",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
    }

    #[test]
    fn parses_warn_implicit_copy() {
        for action in ["check", "build", "run", "test"] {
            let arguments = parse(&[action, "Main.tz", "--warn", "implicit-copy"]).unwrap();
            assert!(arguments.warn_implicit_copy, "{action}");
            assert!(!arguments.warn_untrusted_extern, "{action}");
            assert!(!parse(&[action, "Main.tz"]).unwrap().warn_implicit_copy);
            let arguments = parse(&[action, "Main.tz", "--warn", "untrusted-extern"]).unwrap();
            assert!(arguments.warn_untrusted_extern, "{action}");
            assert!(!arguments.warn_implicit_copy, "{action}");
            assert!(!parse(&[action, "Main.tz"]).unwrap().warn_untrusted_extern);
            let arguments = parse(&[action, "Main.tz", "--warn", "unwrap"]).unwrap();
            assert!(arguments.warn_unwrap, "{action}");
            assert!(!parse(&[action, "Main.tz"]).unwrap().warn_unwrap);
        }
        let both = parse(&[
            "check",
            "Main.tz",
            "--warn",
            "untrusted-extern",
            "--warn",
            "implicit-copy",
            "--warn",
            "unwrap",
        ])
        .unwrap();
        assert!(both.warn_implicit_copy && both.warn_untrusted_extern && both.warn_unwrap);
        for (values, message) in [
            (
                vec!["check", "Main.tz", "--warn"],
                "--warn requires a warning name; supported: implicit-copy, untrusted-extern, unwrap",
            ),
            (
                vec!["check", "Main.tz", "--warn", "shadowing"],
                "unknown warning 'shadowing' for --warn; supported: implicit-copy, untrusted-extern, unwrap",
            ),
            (
                vec![
                    "check",
                    "Main.tz",
                    "--warn",
                    "untrusted-extern",
                    "--warn",
                    "untrusted-extern",
                ],
                "warn untrusted-extern specified more than once",
            ),
            (
                vec!["fmt", "Main.tz", "--warn", "untrusted-extern"],
                "fmt does not use optimization, CPU tuning, or compiler warning options",
            ),
            (
                vec![
                    "check",
                    "Main.tz",
                    "--warn",
                    "implicit-copy",
                    "--warn",
                    "implicit-copy",
                ],
                "warn implicit-copy specified more than once",
            ),
            (
                vec!["fmt", "Main.tz", "--warn", "implicit-copy"],
                "fmt does not use optimization, CPU tuning, or compiler warning options",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
    }

    #[test]
    fn parses_bench_coverage_and_seed_options() {
        let bench = parse(&[
            "bench",
            "Speed.tz",
            "--samples",
            "5",
            "--allocs",
            "--list",
            "--index",
            "1",
            "--filter",
            "total",
        ])
        .unwrap();
        assert_eq!(bench.action, Action::Bench);
        assert_eq!(bench.bench_samples, Some(5));
        assert!(bench.bench_allocs);
        assert_eq!(bench.options.optimization, OptLevel::O3);
        assert!(bench.test_list && bench.test_filter.as_deref() == Some("total"));
        assert_eq!(bench.test_indices, vec![1]);
        assert!(links_apply(Action::Bench, &bench.options));
        assert_eq!(
            parse(&["bench", "Speed.tz", "-O0", "--target", "native"])
                .unwrap()
                .options
                .optimization,
            OptLevel::O0
        );
        let test = parse(&[
            "test",
            "Specs.tz",
            "--coverage",
            "c.info",
            "--seed",
            "18446744073709551615",
        ])
        .unwrap();
        assert_eq!(test.coverage, Some(PathBuf::from("c.info")));
        assert_eq!(test.test_seed, Some(u64::MAX));
        assert_eq!(test.bench_samples, None);
        assert!(!test.bench_allocs);
        let samples = "bench samples must be an integer between 1 and 1000";
        let seed = "property seed must be an integer between 0 and 18446744073709551615";
        for (values, message) in [
            (
                vec!["test", "Main.tz", "--allocs"],
                "--allocs is only valid with bench",
            ),
            (
                vec!["bench", "Main.tz", "--allocs", "--allocs"],
                "allocs specified more than once",
            ),
            (
                vec!["check", "Main.tz", "--coverage", "c.info"],
                "--coverage is only valid with test",
            ),
            (
                vec!["bench", "Main.tz", "--coverage", "c.info"],
                "--coverage is only valid with test",
            ),
            (
                vec!["test", "Main.tz", "--coverage"],
                "--coverage needs a value",
            ),
            (
                vec!["test", "Main.tz", "--coverage", "a", "--coverage", "b"],
                "coverage specified more than once",
            ),
            (
                vec!["test", "Main.tz", "--coverage", "a", "--list"],
                "coverage cannot be combined with --list",
            ),
            (
                vec!["test", "Main.tz", "--coverage", "a", "--target", "wasm64"],
                "test coverage supports only the native target",
            ),
            (
                vec!["test", "Main.tz", "--samples", "3"],
                "--samples is only valid with bench",
            ),
            (vec!["bench", "Main.tz", "--samples", "0"], samples),
            (vec!["bench", "Main.tz", "--samples", "1001"], samples),
            (vec!["bench", "Main.tz", "--samples", " 3"], samples),
            (
                vec!["bench", "Main.tz", "--samples", "3", "--samples", "4"],
                "samples specified more than once",
            ),
            (
                vec!["bench", "Main.tz", "--target", "wasm32"],
                "tsuzuri bench supports only the native target",
            ),
            (
                vec!["bench", "Main.tz", "--cpu", "native"],
                "bench does not use CPU tuning",
            ),
            (
                vec!["bench", "Main.tz", "--wasm-max-memory", "64MiB"],
                "--wasm-max-memory and --wasm-stack-size are only valid with build or test",
            ),
            (
                vec!["run", "Main.tz", "--index", "0"],
                "--filter, --list, and --index are only valid with test or bench",
            ),
            (
                vec!["build", "Main.tz", "--seed", "1"],
                "--seed is only valid with test",
            ),
            (
                vec!["bench", "Main.tz", "--seed", "1"],
                "--seed is only valid with test",
            ),
            (vec!["test", "Main.tz", "--seed", "0x10"], seed),
            (
                vec!["test", "Main.tz", "--seed", "18446744073709551616"],
                seed,
            ),
            (
                vec!["test", "Main.tz", "--seed", "1", "--seed", "2"],
                "seed specified more than once",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        for values in [
            vec!["bench", "Main.tz", "-o", "out"],
            vec!["bench", "Main.tz", "--emit", "llvm"],
            vec!["bench", "Main.tz", "--trap-info"],
        ] {
            assert!(parse(&values).is_err(), "{values:?}");
        }
    }

    #[test]
    fn accepts_named_targets_and_rejects_unknown_ones() {
        // The names are spelled out here, not read from the table that parses them.
        let names = [
            "aarch64-apple-darwin",
            "aarch64-unknown-linux-gnu",
            "x86_64-unknown-linux-gnu",
            "aarch64-pc-windows-msvc",
            "x86_64-pc-windows-msvc",
            "aarch64-unknown-linux-musl",
            "x86_64-unknown-linux-musl",
            "aarch64-pc-windows-gnu",
            "x86_64-pc-windows-gnu",
        ];
        assert_eq!(Triple::names().split(", ").count(), names.len());
        for name in names {
            let build = parse(&["build", "app", "--target", name]).unwrap();
            assert_eq!(build.options.target, Target::Native, "{name}");
            assert_eq!(build.options.triple.map(Triple::name), Some(name));
            assert_eq!(build.options.emit, Emit::Executable);
            let test = parse(&["test", "app", "--target", name]).unwrap();
            assert_eq!(test.options.triple.map(Triple::name), Some(name));
            let run = parse(&["run", "app", "--target", name]).unwrap();
            assert_eq!(run.options.triple.map(Triple::name), Some(name));
            assert!(run.options.trap_info);
            let bench = parse(&["bench", "app", "--target", name]).unwrap();
            assert_eq!(bench.options.triple.map(Triple::name), Some(name));
        }
        // The aliases of WebAssembly select the same code generators, and no triple.
        for (text, target) in [
            ("wasm32-unknown-unknown", Target::Wasm32),
            ("wasm64-unknown-unknown", Target::Wasm64),
        ] {
            let build = parse(&["build", "app", "--target", text]).unwrap();
            assert_eq!((build.options.target, build.options.triple), (target, None));
            assert_eq!(build.options.emit, Emit::Wasm);
        }
        let native = parse(&["build", "app", "--target", "native"]).unwrap();
        assert_eq!(native.options.triple, None);
        // Unknown names, aliases, and 32-bit targets get one message that lists the closed set.
        let list = Triple::names();
        for value in [
            "x86_64-unknown-haiku",
            "arm64-apple-darwin",
            "x86_64-linux-gnu",
            "AARCH64-apple-darwin",
            "",
            "x86_64-apple-darwin",
            "riscv64gc-unknown-linux-gnu",
            "riscv64gc-unknown-linux-musl",
            "aarch64-unknown-freebsd",
            "x86_64-unknown-freebsd",
            "aarch64-linux-android",
            "x86_64-linux-android",
            "aarch64-apple-ios",
            "aarch64-apple-ios-sim",
            "x86_64-apple-ios",
            "aarch64-unknown-none",
            "x86_64-unknown-none",
            "riscv64gc-unknown-none-elf",
        ] {
            assert_eq!(
                parse(&["build", "app", "--target", value]).unwrap_err(),
                format!("unknown target '{value}'; use native, wasm32, wasm64, or one of {list}")
            );
        }
        for value in [
            "i686-unknown-linux-gnu",
            "armv7-unknown-linux-gnueabihf",
            "riscv32imac-unknown-none-elf",
        ] {
            assert_eq!(
                parse(&["test", "app", "--target", value]).unwrap_err(),
                format!(
                    "unknown target '{value}'; 32-bit native targets are not supported because native code generation assumes 64-bit pointers; use native, wasm32, wasm64, or one of {list}"
                )
            );
        }
        // `run` takes a native target; `script` and `repl` take none, and a repeated one is an error.
        assert!(parse(&["run", "app", "--target", "native"]).is_ok());
        assert!(parse(&["run", "app", "--target", "wasm32"]).is_err());
        // E31: `check` takes a target, whose sources it checks.
        let check = parse(&["check", "app", "--target", "x86_64-unknown-linux-gnu"]).unwrap();
        assert_eq!(check.action, Action::Check);
        assert_eq!(
            (check.options.target, check.options.triple),
            (Target::Native, Some(Triple::X86_64LinuxGnu))
        );
        for (name, target) in [("wasm32", Target::Wasm32), ("wasm64", Target::Wasm64)] {
            let check = parse(&["check", "app", "--target", name]).unwrap();
            assert_eq!((check.options.target, check.options.triple), (target, None));
        }
        assert!(parse(&["check", "app", "--target", "x86_64-unknown-haiku"]).is_err());
        assert!(parse(&["doc", "app", "-o", "out", "--target", "native"]).is_ok());
        assert!(
            parse(&[
                "doc",
                "app",
                "-o",
                "out",
                "--target",
                "x86_64-unknown-haiku"
            ])
            .is_err()
        );
        assert!(
            parse(&[
                "build",
                "app",
                "--target",
                "x86_64-unknown-linux-gnu",
                "--target",
                "native"
            ])
            .is_err()
        );
        assert!(
            script_arguments(&[
                OsString::from("--target"),
                OsString::from("x86_64-unknown-linux-gnu"),
                OsString::from("a.tz")
            ])
            .is_err()
        );
        assert!(parse_repl(&["--target", "x86_64-unknown-linux-gnu"]).is_err());
        // WGSL, SPIR-V, and WebAssembly output name no native target.
        for emit in ["wgsl", "spirv"] {
            assert!(
                parse(&[
                    "build",
                    "app",
                    "--emit",
                    emit,
                    "--target",
                    "x86_64-unknown-linux-gnu"
                ])
                .is_err()
            );
        }
        assert!(
            parse(&[
                "build",
                "app",
                "--emit",
                "wasm",
                "--target",
                "x86_64-unknown-linux-gnu"
            ])
            .is_err()
        );
        // A named target is rejected with `--cpu native` only when it is not this machine's own.
        let host = Triple::host().map(Triple::name);
        for name in names {
            let parsed = parse(&["build", "app", "--target", name, "--cpu", "native"]);
            if Some(name) == host {
                assert!(parsed.is_ok() || parsed.unwrap_err().contains("is not supported on"));
            } else {
                assert_eq!(
                    parsed.unwrap_err(),
                    format!(
                        "'--cpu native' requires the host target; use '--cpu generic' when cross-compiling to {name}"
                    )
                );
            }
        }
    }

    #[test]
    fn the_help_lists_the_fix_command() {
        let help = help();
        assert!(help.contains(
            "tsuzuri fix [--applicability certain|likely|maybe] [--dry-run] [--json] source.tz|source.tt|source.tc|directory"
        ));
        assert!(!help.contains("tsuzuri fix --edition"));
        assert!(help.contains("`tsuzuri fix PATH` applies the fixes that diagnostics carry"));
    }

    #[test]
    fn the_help_lists_every_target_of_the_table() {
        let text = help();
        for triple in Triple::ALL {
            assert!(
                text.contains(&format!("\n  {}", triple.name())),
                "{}",
                triple.name()
            );
        }
        assert!(text.contains("TSUZURI_SYSROOT"));
        assert!(text.contains("TSUZURI_RUNNER"));
    }

    #[test]
    fn overflow_report_and_allow_overflow_arguments() {
        // A23: the report is for build, run and test; `--allow-overflow` only for test.
        for (values, message) in [
            (
                &["check", "Main.tz", "--overflow-report"][..],
                "--overflow-report is only valid with build, run, or test",
            ),
            (
                &["fmt", "Main.tz", "--overflow-report"],
                "--overflow-report is only valid with build, run, or test",
            ),
            (
                &["doc", "Main.tz", "-o", "docs", "--overflow-report"],
                "--overflow-report is only valid with build, run, or test",
            ),
            (
                &["bench", "Main.tz", "--overflow-report"],
                "--overflow-report is only valid with build, run, or test",
            ),
            (
                &["build", "Main.tz", "--overflow-report", "--overflow-report"],
                "overflow-report specified more than once",
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--overflow-report",
                    "--freestanding",
                    "--emit",
                    "object",
                ],
                "--overflow-report cannot be combined with --freestanding: the report is written through the C library",
            ),
            (
                &["build", "Main.tz", "--overflow-report", "--emit", "header"],
                "--overflow-report is not valid for header, kernel, or bindings output",
            ),
            (
                &["build", "Main.tz", "--overflow-report", "--emit", "wgsl"],
                "--overflow-report is not valid for header, kernel, or bindings output",
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--overflow-report",
                    "--emit",
                    "bindings-js",
                    "--target",
                    "wasm32",
                ],
                "--overflow-report is not valid for header, kernel, or bindings output",
            ),
            (
                &["build", "Main.tz", "--allow-overflow"],
                "--allow-overflow is only valid with test",
            ),
            (
                &["run", "Main.tz", "--allow-overflow"],
                "--allow-overflow is only valid with test",
            ),
            (
                &["test", "Main.tz", "--allow-overflow", "--allow-overflow"],
                "allow-overflow specified more than once",
            ),
            (
                &[
                    "test",
                    "Main.tz",
                    "--index",
                    "0",
                    "-g",
                    "-o",
                    "runner",
                    "--allow-overflow",
                ],
                "--allow-overflow cannot be combined with -g; a debug runner only builds",
            ),
        ] {
            let error = parse_arguments(&values.iter().map(OsString::from).collect::<Vec<_>>())
                .expect_err(&values.join(" "));
            assert_eq!(error.code, "E2000", "{values:?}");
            assert_eq!(error.message, message, "{values:?}");
        }
        for values in [
            &["build", "Main.tz", "--overflow-report"][..],
            &[
                "build",
                "Main.tz",
                "--overflow-report",
                "--target",
                "wasm32",
            ],
            &[
                "build",
                "Main.tz",
                "--overflow-report",
                "--emit",
                "llvm",
                "-O0",
            ],
            &["run", "Main.tz", "--overflow-report"],
            &["test", "Main.tz", "--overflow-report"],
            &["test", "Main.tz", "--allow-overflow"],
            &[
                "test",
                "Main.tz",
                "--allow-overflow",
                "--overflow-report",
                "--json",
            ],
        ] {
            let arguments = parse(values).unwrap_or_else(|error| panic!("{values:?}: {error:?}"));
            assert_eq!(
                arguments.options.overflow_report,
                values.contains(&"--overflow-report"),
                "{values:?}"
            );
            assert_eq!(
                arguments.allow_overflow,
                values.contains(&"--allow-overflow"),
                "{values:?}"
            );
        }
    }

    #[test]
    fn parses_test_doc_options() {
        let arguments = parse(&[
            "test", "Lib", "--doc", "--filter", "x", "--list", "--json", "-O3",
        ])
        .unwrap();
        assert!(arguments.test_doc && arguments.test_list && arguments.json);
        assert_eq!(arguments.test_filter.as_deref(), Some("x"));
        assert_eq!(speed_level(arguments.options.optimization), 3);
        assert!(!parse(&["test", "Lib"]).unwrap().test_doc);
    }

    #[test]
    fn rejects_ambiguous_or_unused_arguments() {
        for values in [
            vec!["check", "Lib", "--doc"],
            vec!["test", "Lib", "--doc", "--doc"],
            vec!["test", "Lib", "--doc", "--coverage", "x"],
            vec!["test", "Lib", "--doc", "--seed", "1"],
            vec!["test", "Lib", "--doc", "-g", "-o", "x"],
            vec!["test", "Lib", "--doc", "--target", "native"],
            vec!["test", "Lib", "--doc", "-l", "m"],
            vec!["test", "Lib", "--doc", "--contracts", "off"],
            vec!["build", "Main.tz", "--wasm-feature", "simd128"],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-feature",
                "relaxed-simd",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-feature",
                "simd128",
                "--wasm-feature",
                "simd128",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--emit",
                "header",
                "--wasm-feature",
                "simd128",
            ],
            vec!["check", "Main.tz", "--wasm-feature", "simd128"],
            vec!["run", "Main.tz", "--wasm-feature", "simd128"],
            vec!["run", "Main.tz", "--report", "parallel"],
            vec!["test", "Main.tz", "--report", "parallel"],
            vec!["fmt", "Main.tz", "--report", "parallel"],
        ] {
            assert!(parse(&values).is_err(), "{values:?}");
        }
        for values in [
            vec!["check"],
            vec!["check", "Main.tz", "--trap-info"],
            vec!["test", "Main.tz", "--trap-info"],
            vec!["build", "Main.tz", "--emit", "header", "--trap-info"],
            vec!["build", "Main.tz", "--trap-info", "--trap-info"],
            vec!["check", "Main.tz", "--debug-output"],
            vec!["test", "Main.tz", "--debug-output"],
            vec!["build", "Main.tz", "--emit", "header", "--debug-output"],
            vec!["check", "Main.tz", "--filter", "name"],
            vec!["test", "Main.tz", "--filter"],
            vec!["test", "Main.tz", "--filter", "a", "--filter", "b"],
            vec!["test", "Main.tz", "--cpu", "native"],
            vec!["test", "Main.tz", "--emit", "llvm"],
            vec!["test", "Main.tz", "-o", "output"],
            vec!["check", "Main.tz", "--check"],
            vec!["fmt", "Main.tz", "--check", "--check"],
            vec!["fmt", "Main.tz", "--deny-warnings"],
            vec!["fmt", "Main.tz", "--warn", "implicit-copy"],
            vec!["check", "Main.tz", "--warn"],
            vec!["check", "Main.tz", "--warn", "shadowing"],
            vec![
                "check",
                "Main.tz",
                "--warn",
                "implicit-copy",
                "--warn",
                "implicit-copy",
            ],
            vec!["fmt", "Main.tz", "-O0"],
            vec!["fmt", "Main.tz", "--cpu", "native"],
            vec!["fmt", "Main.tz", "-o", "Other.tz"],
            vec!["check", "Main.tz", "--deny-warnings", "--deny-warnings"],
            vec!["A.tz", "B.tz"],
            vec!["build", "Main.tz", "-O9"],
            vec!["build", "Main.tz", "--output"],
            vec!["build", "Main.tz", "--emit", "wasm"],
            vec!["check", "A.tz", "-O0"],
            vec!["run", "Main.tz", "-o", "app"],
            vec!["build", "Main.tz", "-O0", "-O3"],
            vec!["build", "Main.tz", "--cpu"],
            vec!["build", "Main.tz", "--cpu", "unsupported"],
            vec!["build", "Main.tz", "--cpu", "generic", "--cpu", "native"],
            vec!["check", "Main.tz", "--cpu", "generic"],
            vec!["build", "Main.tz", "--target", "wasm32", "--cpu", "native"],
            vec!["build", "Main.tz", "--emit", "llvm", "--cpu", "native"],
            vec!["build", "Main.tz", "--emit", "header", "--cpu", "native"],
            vec!["run", "Main.tz", "--wasm-max-memory", "64MiB"],
            vec!["check", "Main.tz", "--wasm-stack-size", "2MiB"],
            vec!["doc", "Main.tz", "-o", "docs", "--wasm-max-memory", "64MiB"],
            vec!["fmt", "Main.tz", "--wasm-stack-size", "2MiB"],
            vec!["test", "Main.tz", "--wasm-max-memory", "64MiB"],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-max-memory",
                "64MiB",
                "--wasm-max-memory",
                "64MiB",
            ],
            vec![
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--wasm-max-memory=64MiB",
            ],
        ] {
            assert!(parse(&values).is_err(), "{values:?}");
        }
        let unused = "--wasm-max-memory and --wasm-stack-size are only valid with build or test";
        let unknown_target = format!(
            "unknown target 'wasm128'; use native, wasm32, wasm64, or one of {}",
            Triple::names()
        );
        let untargeted =
            "--wasm-max-memory and --wasm-stack-size require --target wasm32 or wasm64";
        let output =
            "--wasm-max-memory requires wasm32 or wasm64 object, LLVM IR, bitcode, or WASM output";
        let stack_output = "--wasm-stack-size requires WASM output; link object and LLVM IR output with wasm-ld -z stack-size";
        let memory_range =
            "--wasm-max-memory must be a multiple of 64 KiB and at most 4 GiB - 64 KiB on wasm32";
        let memory64_range =
            "--wasm-max-memory must be a multiple of 64 KiB and at most 16 GiB on wasm64";
        let stack_range = "--wasm-stack-size must be a multiple of 16 bytes and at least 64 KiB";
        let relation = "--wasm-max-memory must be at least the stack size plus 64 KiB; raise the memory limit or lower --wasm-stack-size";
        for (values, message) in [
            (vec!["run", "app", "--wasm-max-memory", "64MiB"], unused),
            (vec!["check", "app", "--wasm-stack-size", "2MiB"], unused),
            (
                vec!["doc", "app", "-o", "docs", "--wasm-max-memory", "64MiB"],
                unused,
            ),
            (vec!["fmt", "app", "--wasm-stack-size", "2MiB"], unused),
            (
                vec![
                    "build",
                    "app",
                    "--target",
                    "wasm32",
                    "--wasm-max-memory",
                    "64MiB",
                    "--wasm-max-memory",
                    "128MiB",
                ],
                "WASM maximum memory specified more than once",
            ),
            (
                vec![
                    "test",
                    "app",
                    "--target",
                    "wasm32",
                    "--wasm-stack-size",
                    "2MiB",
                    "--wasm-stack-size",
                    "2MiB",
                ],
                "WASM stack size specified more than once",
            ),
            (
                vec!["test", "app", "--wasm-max-memory", "64MiB"],
                untargeted,
            ),
            (
                vec![
                    "test",
                    "app",
                    "--target",
                    "native",
                    "--wasm-stack-size",
                    "2MiB",
                ],
                untargeted,
            ),
            (
                vec![
                    "build",
                    "app",
                    "--target",
                    "wasm32",
                    "--wasm-max-memory=64MiB",
                ],
                "unknown option '--wasm-max-memory=64MiB'; use --help",
            ),
            (
                vec!["build", "app", "--target", "wasm32", "--wasm-stack-size"],
                "--wasm-stack-size needs a value",
            ),
            (vec!["build", "app", "--wasm-max-memory", "64MiB"], output),
            (
                vec![
                    "build",
                    "app",
                    "--emit",
                    "wgsl",
                    "--wasm-max-memory",
                    "64MiB",
                ],
                output,
            ),
            (
                vec![
                    "build",
                    "app",
                    "--target",
                    "wasm32",
                    "--emit",
                    "header",
                    "--wasm-max-memory",
                    "64MiB",
                ],
                output,
            ),
            (
                vec![
                    "build",
                    "app",
                    "--target",
                    "wasm32",
                    "--emit",
                    "object",
                    "--wasm-stack-size",
                    "2MiB",
                ],
                stack_output,
            ),
            (
                vec![
                    "build",
                    "app",
                    "--target",
                    "wasm32",
                    "--wasm-max-memory",
                    "100000",
                ],
                memory_range,
            ),
            (
                vec![
                    "build",
                    "app",
                    "--target",
                    "wasm32",
                    "--wasm-max-memory",
                    "4GiB",
                ],
                memory_range,
            ),
            (
                vec![
                    "test",
                    "app",
                    "--target",
                    "wasm64",
                    "--wasm-max-memory",
                    "17GiB",
                ],
                memory64_range,
            ),
            (
                vec!["build", "app", "--target", "wasm128"],
                unknown_target.as_str(),
            ),
            (
                vec![
                    "build",
                    "app",
                    "--target",
                    "wasm64",
                    "--wasm-feature",
                    "threads",
                ],
                "--wasm-feature threads requires wasm32 object or WASM output",
            ),
            (
                vec![
                    "build",
                    "app",
                    "--target",
                    "wasm32",
                    "--wasm-max-memory",
                    "1MiB",
                ],
                relation,
            ),
            (
                vec![
                    "test",
                    "app",
                    "--target",
                    "wasm32",
                    "--wasm-stack-size",
                    "16MiB",
                ],
                relation,
            ),
            (
                vec![
                    "build",
                    "app",
                    "--target",
                    "wasm32",
                    "--wasm-stack-size",
                    "1000",
                ],
                stack_range,
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
    }

    #[test]
    fn parses_wasm_memory_sizes() {
        for (text, bytes) in [
            ("0", 0),
            ("65536", 65536),
            ("4KiB", 4096),
            ("64MiB", 67108864),
            ("1GiB", 1073741824),
            ("17179869183GiB", 17179869183 << 30),
        ] {
            assert_eq!(
                parse_size(OsStr::new(text), "--wasm-max-memory"),
                Ok(bytes),
                "{text}"
            );
        }
        for text in [
            "64MB",
            "64 MiB",
            "",
            "0x10",
            "1.5MiB",
            "+64MiB",
            "-1",
            "MiB",
            "64mib",
            "64MiB ",
            "18446744073709551616",
            "17179869184GiB",
        ] {
            assert_eq!(
                parse_size(OsStr::new(text), "--wasm-stack-size")
                    .unwrap_err()
                    .message,
                "--wasm-stack-size must be a byte count or a number followed by KiB, MiB, or GiB, such as 4194304 or 4MiB",
                "{text}"
            );
        }
        assert_eq!(
            parse(&[
                "build",
                "app",
                "--target",
                "wasm32",
                "--wasm-max-memory",
                "64MB"
            ])
            .unwrap_err(),
            "--wasm-max-memory must be a byte count or a number followed by KiB, MiB, or GiB, such as 67108864 or 64MiB"
        );
        let build = parse(&[
            "build",
            "app",
            "--target",
            "wasm32",
            "--wasm-max-memory",
            "256MiB",
            "--wasm-stack-size",
            "4MiB",
        ])
        .unwrap();
        assert_eq!(
            (build.options.wasm_max_memory, build.options.wasm_stack_size),
            (Some(268435456), Some(4194304))
        );
        let test = parse(&[
            "test",
            "app",
            "--wasm-stack-size",
            "65536",
            "--target",
            "wasm32",
            "--wasm-max-memory",
            "2GiB",
        ])
        .unwrap();
        assert_eq!(test.action, Action::Test);
        assert_eq!(
            (test.options.wasm_max_memory, test.options.wasm_stack_size),
            (Some(2147483648), Some(65536))
        );
        for emit in ["object", "llvm"] {
            let arguments = parse(&[
                "build",
                "app",
                "--target",
                "wasm32",
                "--emit",
                emit,
                "--wasm-max-memory",
                "64MiB",
            ])
            .unwrap();
            assert_eq!(arguments.options.wasm_max_memory, Some(67108864));
        }
        let threads = parse(&[
            "build",
            "app",
            "--target",
            "wasm32",
            "--wasm-feature",
            "threads",
            "--wasm-max-memory",
            "1GiB",
        ])
        .unwrap();
        assert_eq!(threads.options.wasm_max_memory, Some(1073741824));
        let defaults = parse(&["build", "app", "--target", "wasm32"]).unwrap();
        assert_eq!(
            (
                defaults.options.wasm_max_memory,
                defaults.options.wasm_stack_size
            ),
            (None, None)
        );
        let wasm64 = parse(&[
            "build",
            "app",
            "--target",
            "wasm64",
            "--wasm-max-memory",
            "16GiB",
        ])
        .unwrap();
        assert_eq!(
            (
                wasm64.options.target,
                wasm64.options.emit,
                wasm64.options.wasm_max_memory
            ),
            (Target::Wasm64, Emit::Wasm, Some(17179869184))
        );
        let near_4_gib = parse(&[
            "test",
            "app",
            "--target",
            "wasm32",
            "--wasm-max-memory",
            "4194240KiB",
        ])
        .unwrap();
        assert_eq!(near_4_gib.options.wasm_max_memory, Some(4294901760));
    }

    #[test]
    fn parses_link_inputs() {
        let arguments = parse(&[
            "build", "Main.tz", "--link", "host.o", "-L", "lib", "-l", "sqlite3", "--link",
            "util.a", "-l", "m",
        ])
        .unwrap();
        assert_eq!(
            arguments.links.paths,
            [PathBuf::from("host.o"), PathBuf::from("util.a")]
        );
        assert_eq!(arguments.links.libraries, ["sqlite3", "m"]);
        assert_eq!(arguments.links.search, [PathBuf::from("lib")]);
        for action in ["run", "test"] {
            assert!(
                parse(&[action, "Main.tz", "--link", "host.o"]).is_ok(),
                "{action}"
            );
        }
        assert!(parse(&["build", "Main.tz", "--emit", "exe", "-l", "m"]).is_ok());
        assert!(parse(&["build", "Main.tz"]).unwrap().links.is_empty());
        for (values, message) in [
            (vec!["build", "Main.tz", "-l"], "-l needs a value"),
            (vec!["run", "Main.tz", "--link"], "--link needs a value"),
            (vec!["run", "Main.tz", "-L"], "-L needs a value"),
            (
                vec!["run", "Main.tz", "-l", "libm"],
                "invalid library name 'libm'; pass the name without the 'lib' prefix or extension, for example -l sqlite3",
            ),
            (
                vec!["run", "Main.tz", "-l", "m.a"],
                "invalid library name 'm.a'; pass the name without the 'lib' prefix or extension, for example -l sqlite3",
            ),
            (
                vec!["run", "Main.tz", "-l", "a/b"],
                "invalid library name 'a/b'; pass the name without the 'lib' prefix or extension, for example -l sqlite3",
            ),
            (
                vec!["run", "Main.tz", "--link", "a.o", "--link", "a.o"],
                "link input 'a.o' specified more than once",
            ),
            (
                vec!["run", "Main.tz", "-l", "m", "-l", "m"],
                "link input 'm' specified more than once",
            ),
            (
                vec!["run", "Main.tz", "-L", "d", "-L", "d"],
                "link input 'd' specified more than once",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        let many: Vec<String> = (0..=256)
            .flat_map(|index| ["--link".to_owned(), format!("object{index}.o")])
            .collect();
        let mut values = vec!["run", "Main.tz"];
        values.extend(many.iter().map(String::as_str));
        assert_eq!(
            parse(&values).unwrap_err(),
            "too many link inputs; at most 256 are supported"
        );
        values.truncate(2 + 2 * 256);
        assert!(parse(&values).is_ok());
    }

    #[test]
    fn rejects_link_inputs_outside_native_executables() {
        let message = "link inputs require a native executable; remove --link, -l and -L or build the native target with --emit exe";
        for values in [
            vec!["build", "Main.tz", "--target", "wasm32", "--link", "host.o"],
            vec!["build", "Main.tz", "--target", "wasm64", "-l", "m"],
            vec!["build", "Main.tz", "--emit", "object", "-l", "m"],
            vec!["build", "Main.tz", "--emit", "llvm", "-L", "lib"],
            vec!["build", "Main.tz", "--emit", "header", "--link", "host.o"],
            vec!["check", "Main.tz", "--link", "host.o"],
            vec!["doc", "Main.tz", "-o", "docs", "-l", "m"],
            vec!["fmt", "Main.tz", "-L", "lib"],
            vec!["test", "Main.tz", "--target", "wasm32", "--link", "host.o"],
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        // Without link inputs every one of these stays valid.
        assert!(parse(&["build", "Main.tz", "--target", "wasm32"]).is_ok());
        assert!(parse(&["build", "Main.tz", "--emit", "object"]).is_ok());

        // M20: `--framework`, `-F`, and `--rpath` parse for macOS targets, widen the requires-build message
        // when used with wasm/check/object, and report `option_unsupported_platform` on non-macOS native targets.
        let macos = parse(&[
            "build",
            "Main.tz",
            "--target",
            "aarch64-apple-darwin",
            "--framework",
            "AppKit",
            "--framework",
            "Metal",
            "-F",
            "vendor/Frameworks",
            "--rpath",
            "@executable_path/../Frameworks",
        ])
        .unwrap();
        assert_eq!(macos.links.frameworks, ["AppKit", "Metal"]);
        assert_eq!(
            macos.links.framework_search,
            [PathBuf::from("vendor/Frameworks")]
        );
        assert_eq!(macos.links.rpaths, ["@executable_path/../Frameworks"]);

        assert_eq!(
            parse(&[
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--framework",
                "AppKit"
            ])
            .unwrap_err(),
            "link inputs require a native executable; remove --link, -l, -L, --framework, -F and --rpath or build the native target with --emit exe"
        );
        assert_eq!(
            parse(&["check", "Main.tz", "--rpath", "/opt/lib"]).unwrap_err(),
            "link inputs require a native executable; remove --link, -l, -L, --framework, -F and --rpath or build the native target with --emit exe"
        );
        assert_eq!(
            parse(&["test", "--doc", "Main.tz", "--framework", "AppKit"]).unwrap_err(),
            "--doc does not use --link, -l, -L, --framework, -F, or --rpath; list native inputs in Tsuzuri.toml"
        );
        assert_eq!(
            parse(&[
                "build",
                "Main.tz",
                "--target",
                "x86_64-unknown-linux-gnu",
                "--framework",
                "AppKit"
            ])
            .unwrap_err(),
            "--framework, -F and --rpath apply only to macOS targets; build for aarch64-apple-darwin or on a Mac, or remove them"
        );
        for opt in ["--framework", "-F", "--rpath"] {
            assert_eq!(
                parse(&["build", "Main.tz", opt]).unwrap_err(),
                format!("{opt} needs a value")
            );
        }
    }

    #[test]
    fn parses_bitcode_output() {
        let wasm = parse(&[
            "build",
            "Kernel.tz",
            "--emit",
            "bitcode",
            "--target",
            "wasm32",
        ]);
        assert_eq!(wasm.unwrap().options.emit, Emit::Bitcode);
        if cfg!(windows) {
            assert_eq!(
                parse(&["build", "Kernel.tz", "--emit", "bitcode"]).unwrap_err(),
                "'--emit bitcode' is not supported on Windows yet (G10); build an object with --emit object and link it normally"
            );
            return;
        }
        let bitcode = parse(&["build", "Kernel.tz", "--emit", "bitcode"]).unwrap();
        assert_eq!(bitcode.options.emit, Emit::Bitcode);
        assert_eq!(
            bitcode.options.output_path(Path::new("dir/Kernel.tz")),
            Path::new("dir/Kernel.bc")
        );
        // The options of an object keep their meaning for bitcode.
        for values in [
            vec!["build", "Kernel.tz", "--emit", "bitcode", "-O0"],
            vec!["build", "Kernel.tz", "--emit", "bitcode", "-Oz", "-g"],
            vec!["build", "Kernel.tz", "--emit", "bitcode", "--trap-info"],
            vec![
                "build",
                "Kernel.tz",
                "--emit",
                "bitcode",
                "--allocator",
                "small",
            ],
            vec![
                "build",
                "Kernel.tz",
                "--emit",
                "bitcode",
                "--allocator",
                "host",
            ],
            vec!["build", "Kernel.tz", "--emit", "bitcode", "--no-cache"],
            vec![
                "build",
                "Kernel.tz",
                "--emit",
                "bitcode",
                "--target",
                "wasm32",
            ],
            vec![
                "build",
                "Kernel.tz",
                "--emit",
                "bitcode",
                "--target",
                "wasm32",
                "--wasm-feature",
                "simd128",
                "--wasm-max-memory",
                "64MiB",
            ],
        ] {
            assert_eq!(
                parse(&values).unwrap().options.emit,
                Emit::Bitcode,
                "{values:?}"
            );
        }
        let returning = parse(&[
            "build",
            "Kernel.tz",
            "--emit",
            "bitcode",
            "--trap-mode",
            "return",
        ])
        .unwrap();
        assert!(returning.options.trap_return && returning.options.trap_info);
        for (values, message) in [
            (
                vec![
                    "build",
                    "Kernel.tz",
                    "--emit",
                    "bitcode",
                    "--target",
                    "wasm64",
                ],
                "'--emit bitcode' requires '--target native' or '--target wasm32'; wasm64 bitcode is not supported",
            ),
            (
                vec![
                    "build",
                    "Kernel.tz",
                    "--emit",
                    "bitcode",
                    "--link",
                    "host.o",
                ],
                "link inputs require a native executable; remove --link, -l and -L or build the native target with --emit exe",
            ),
            (
                vec!["build", "Kernel.tz", "--emit", "bitcode", "--strip"],
                "--strip requires native executable output (--emit exe)",
            ),
            (
                vec![
                    "build",
                    "Kernel.tz",
                    "--emit",
                    "bitcode",
                    "--freestanding",
                    "--allocator",
                    "host",
                ],
                "--freestanding requires object, LLVM IR, or header output",
            ),
            (
                vec!["run", "Kernel.tz", "--emit", "bitcode"],
                "--output requires build or doc; --target and --emit require a supported build/test action",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
    }

    #[test]
    fn parses_trap_mode_return() {
        let object = parse(&[
            "build",
            "Main.tz",
            "--emit",
            "object",
            "--trap-mode",
            "return",
        ])
        .unwrap();
        assert!(object.options.trap_return && object.options.trap_info);
        let header = parse(&[
            "build",
            "Main.tz",
            "--emit",
            "header",
            "--trap-mode",
            "return",
        ])
        .unwrap();
        assert!(header.options.trap_return && !header.options.trap_info);
        let plain = parse(&["build", "Main.tz", "--emit", "object"]).unwrap();
        assert!(!plain.options.trap_return && !plain.options.trap_info);
        for (values, message) in [
            (
                vec!["build", "Main.tz", "--trap-mode"],
                "--trap-mode needs a value",
            ),
            (
                vec!["build", "Main.tz", "--trap-mode", "abort"],
                "trap mode must be 'return'",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--trap-mode",
                    "return",
                    "--trap-mode",
                    "return",
                ],
                "trap mode specified more than once",
            ),
            (
                vec!["run", "Main.tz", "--trap-mode", "return"],
                "--trap-mode is only valid with build",
            ),
            (
                vec!["check", "Main.tz", "--trap-mode", "return"],
                "--trap-mode is only valid with build",
            ),
            (
                vec!["test", "Main.tz", "--trap-mode", "return"],
                "--trap-mode is only valid with build",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
    }

    #[test]
    fn parses_profile_options() {
        use tsuzuri::driver::{BoltProfile, LtoMode, Profile};
        assert_eq!(parse(&["build", "Main.tz"]).unwrap().profile, Profile::None);
        assert_eq!(
            parse(&["build", "Main.tz"]).unwrap().bolt_use,
            BoltProfile::None
        );
        assert!(!parse(&["build", "Main.tz"]).unwrap().options.emit_relocs);
        // The directory that an instrumented program writes to is absolute: the program decides where it runs.
        let generate = parse(&["build", "Main.tz", "--profile-generate", "prof"]).unwrap();
        assert_eq!(
            generate.profile,
            Profile::Generate(std::path::absolute("prof").unwrap())
        );
        let used = parse(&[
            "build",
            "Main.tz",
            "--profile-use",
            "p.profdata",
            "--emit",
            "object",
            "-O2",
        ])
        .unwrap();
        assert_eq!(used.profile, Profile::Use(PathBuf::from("p.profdata")));
        // `--lto thin` combines with both `--profile-generate` and `--profile-use`.
        for (option, value) in [
            ("--profile-generate", "prof"),
            ("--profile-use", "p.profdata"),
        ] {
            let thin = parse(&["build", "Main.tz", "-O3", "--lto", "thin", option, value]).unwrap();
            assert_eq!(thin.options.lto, LtoMode::Thin);
            let thin_wasm = parse(&[
                "build", "Main.tz", "--target", "wasm32", "-O3", "--lto", "thin", option, value,
            ])
            .unwrap();
            assert_eq!(thin_wasm.options.lto, LtoMode::Thin);
        }
        // `run` takes both options too: it builds the program with them and runs it.
        let run = parse(&["run", "Main.tz", "--profile-generate", "prof", "-O2"]).unwrap();
        assert_eq!(run.action, Action::Run);
        assert_eq!(
            run.profile,
            Profile::Generate(std::path::absolute("prof").unwrap())
        );
        let run = parse(&["run", "Main.tz", "--profile-use", "p.profdata"]).unwrap();
        assert_eq!(run.profile, Profile::Use(PathBuf::from("p.profdata")));
        assert_eq!(
            parse(&[
                "run",
                "Main.tz",
                "--profile-use",
                "p",
                "--profile-generate",
                "q"
            ])
            .unwrap_err(),
            "--profile-generate and --profile-use cannot be combined; build once with each"
        );
        // A `wasm32` module is instrumented, and trained by its host (macOS, Linux, and Windows).
        for option in ["--profile-generate", "--profile-use"] {
            let wasm = parse(&["build", "Main.tz", "--target", "wasm32", option, "prof"]);
            assert!(wasm.is_ok(), "{option}: {:?}", wasm.err());
        }
        for text in [
            "--profile-generate DIR",
            "--profile-use PATH",
            "--emit-relocs",
            "--bolt-use PATH",
            "TSUZURI_LLVM_PROFDATA",
            "TSUZURI_LLVM_BOLT",
            "writeProfile(instance)",
            "The counters are not atomic",
            "W2001",
        ] {
            assert!(HELP.contains(text), "{text}");
        }
        // Linux ELF post-link options (`--emit-relocs` and `--bolt-use`).
        let relocs = parse(&[
            "build",
            "Main.tz",
            "--target",
            "x86_64-unknown-linux-gnu",
            "--emit-relocs",
        ])
        .unwrap();
        assert!(relocs.options.emit_relocs);
        let bolt = parse(&[
            "build",
            "Main.tz",
            "--target",
            "x86_64-unknown-linux-gnu",
            "--emit-relocs",
            "--bolt-use",
            "app.fdata",
            "--lto",
            "thin",
        ])
        .unwrap();
        assert!(bolt.options.emit_relocs);
        assert_eq!(bolt.bolt_use, BoltProfile::Use(PathBuf::from("app.fdata")));
        let bolt_run = parse(&[
            "run",
            "Main.tz",
            "--target",
            "aarch64-unknown-linux-gnu",
            "--bolt-use",
            "app.fdata",
        ])
        .unwrap();
        assert_eq!(
            bolt_run.bolt_use,
            BoltProfile::Use(PathBuf::from("app.fdata"))
        );
        // Nothing else of the build is a reason to refuse a profile (D16).
        for extra in [
            &["-O0"][..],
            &["-Os"],
            &["-Oz"],
            &["--no-cache"],
            &["--strip"],
            &["-g"],
            &["--trap-info"],
            &["--cpu", "native"],
            &["--allocator", "small"],
        ] {
            for option in ["--profile-generate", "--profile-use"] {
                let mut values = vec!["build", "Main.tz", option, "prof"];
                values.extend_from_slice(extra);
                parse(&values).unwrap_or_else(|error| panic!("{values:?}: {error}"));
            }
        }
    }

    #[test]
    fn rejects_invalid_profile_combinations() {
        let wasm64 = "profile-guided optimization supports --target wasm32 only; remove --target wasm64 or the profile option";
        let wasm_emit = "profile-guided optimization needs --emit wasm for WebAssembly; remove the profile option for other output kinds";
        let threads = "--profile-generate and --profile-use cannot be combined with --wasm-feature threads: the counters are not atomic";
        let emit = "profile-guided optimization needs --emit exe or object; remove the profile option for other output kinds";
        let only_build_or_run =
            "--profile-generate and --profile-use are only valid with build or run";
        for (values, expected) in [
            (
                &[
                    "build",
                    "Main.tz",
                    "--profile-generate",
                    "a",
                    "--profile-generate",
                    "b",
                ][..],
                "profile generation specified more than once",
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--profile-use",
                    "a",
                    "--profile-use",
                    "b",
                ],
                "profile use specified more than once",
            ),
            (
                &["build", "Main.tz", "--profile-generate"],
                "--profile-generate needs a value",
            ),
            (
                &["build", "Main.tz", "--profile-use"],
                "--profile-use needs a value",
            ),
            (
                &["build", "Main.tz", "--profile-generate", ""],
                "--profile-generate needs a value",
            ),
            (
                &["build", "Main.tz", "--profile-use", ""],
                "--profile-use needs a value",
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--profile-generate",
                    "a",
                    "--profile-use",
                    "b",
                ],
                "--profile-generate and --profile-use cannot be combined; build once with each",
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--emit",
                    "object",
                    "--profile-use",
                    "p",
                ],
                wasm_emit,
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--emit",
                    "bitcode",
                    "--profile-generate",
                    "p",
                ],
                wasm_emit,
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "threads",
                    "--profile-generate",
                    "p",
                ],
                threads,
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-opt",
                    "--profile-generate",
                    "p",
                ],
                "--profile-generate cannot be combined with --wasm-opt: Binaryen may drop what the profile writer reads",
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm64",
                    "--profile-use",
                    "p",
                ],
                wasm64,
            ),
            (
                &["build", "Main.tz", "--emit", "llvm", "--profile-use", "p"],
                emit,
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--emit",
                    "header",
                    "--profile-generate",
                    "p",
                ],
                emit,
            ),
            (
                &["build", "Main.tz", "--emit", "wgsl", "--profile-use", "p"],
                emit,
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--emit",
                    "bindings-py",
                    "--profile-use",
                    "p",
                ],
                emit,
            ),
            (
                &["check", "Main.tz", "--profile-use", "p"],
                only_build_or_run,
            ),
            (
                &["test", "Main.tz", "--profile-use", "p"],
                only_build_or_run,
            ),
            (
                &["bench", "Main.tz", "--profile-generate", "p"],
                only_build_or_run,
            ),
            (&["fmt", "Main.tz", "--profile-use", "p"], only_build_or_run),
            (&["doc", "Main.tz", "--profile-use", "p"], only_build_or_run),
        ] {
            assert_eq!(parse(values).unwrap_err(), expected, "{values:?}");
        }
        for (values, expected) in [
            (
                &["build", "Main.tz", "--profile-generate", "/tmp/100%/prof"][..],
                "--profile-generate directory must not contain '%'; choose another directory",
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--emit",
                    "object",
                    "--allocator",
                    "host",
                    "--freestanding",
                    "--profile-generate",
                    "p",
                ],
                "--profile-generate cannot be combined with --freestanding: the profile runtime needs the C library",
            ),
        ] {
            assert_eq!(parse(values).unwrap_err(), expected, "{values:?}");
        }
        // The bitcode of --emit bitcode (PR08) is not instrumented or trained: a host's own link would do that.
        // A Windows host refuses --emit bitcode for itself before this check.
        if !cfg!(windows) {
            for option in ["--profile-generate", "--profile-use"] {
                assert_eq!(
                    parse(&["build", "Main.tz", "--emit", "bitcode", option, "p"]).unwrap_err(),
                    emit,
                    "{option}"
                );
            }
        }
        // `--emit-relocs` and `--bolt-use` invalid combinations and targets.
        for (values, expected) in [
            (
                &["build", "Main.tz", "--emit-relocs", "--emit-relocs"][..],
                "emit-relocs specified more than once",
            ),
            (
                &["build", "Main.tz", "--bolt-use"],
                "--bolt-use needs a value",
            ),
            (
                &["build", "Main.tz", "--bolt-use", ""],
                "--bolt-use needs a value",
            ),
            (
                &["build", "Main.tz", "--bolt-use", "a", "--bolt-use", "b"],
                "bolt-use specified more than once",
            ),
            (
                &["check", "Main.tz", "--emit-relocs"],
                "--emit-relocs is only valid with build or run",
            ),
            (
                &["test", "Main.tz", "--bolt-use", "a.fdata"],
                "--bolt-use is only valid with build or run",
            ),
            (
                &["bench", "Main.tz", "--emit-relocs"],
                "--emit-relocs is only valid with build or run",
            ),
            (
                &["fmt", "Main.tz", "--bolt-use", "a.fdata"],
                "--bolt-use is only valid with build or run",
            ),
            (
                &["doc", "Main.tz", "--emit-relocs"],
                "--emit-relocs is only valid with build or run",
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--target",
                    "x86_64-pc-windows-msvc",
                    "--emit-relocs",
                ],
                "--emit-relocs is only supported for Linux ELF targets (*-unknown-linux-gnu, *-unknown-linux-musl); build for Linux or remove it",
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--target",
                    "aarch64-apple-darwin",
                    "--bolt-use",
                    "a.fdata",
                ],
                "--bolt-use is only supported for Linux ELF targets (*-unknown-linux-gnu, *-unknown-linux-musl); build for Linux or remove it",
            ),
            (
                &["build", "Main.tz", "--target", "wasm32", "--emit-relocs"],
                "--emit-relocs requires Linux ELF native executable output (--emit exe); remove it for other targets or output kinds",
            ),
            (
                &[
                    "build",
                    "Main.tz",
                    "--target",
                    "x86_64-unknown-linux-gnu",
                    "--emit",
                    "object",
                    "--bolt-use",
                    "a.fdata",
                ],
                "--bolt-use requires Linux ELF native executable output (--emit exe); remove it for other targets or output kinds",
            ),
        ] {
            assert_eq!(parse(values).unwrap_err(), expected, "{values:?}");
        }
    }

    #[test]
    fn repl_and_script_do_not_take_profile_options() {
        for option in ["--profile-generate", "--profile-use", "--bolt-use"] {
            assert_eq!(parse_repl(&[option, "p"]).unwrap_err(), REPL_USAGE);
            let split = script_arguments(
                &[option, "p", "a.tz"]
                    .iter()
                    .map(OsString::from)
                    .collect::<Vec<_>>(),
            );
            assert_eq!(split.unwrap_err().message, SCRIPT_OPTIONS);
        }
        assert_eq!(parse_repl(&["--emit-relocs"]).unwrap_err(), REPL_USAGE);
        let split = script_arguments(
            &["--emit-relocs", "a.tz"]
                .iter()
                .map(OsString::from)
                .collect::<Vec<_>>(),
        );
        assert_eq!(split.unwrap_err().message, SCRIPT_OPTIONS);
    }

    #[test]
    fn parses_allocator_selection() {
        use tsuzuri::llvm::Allocator;
        let allocator = |values: &[&str]| parse(values).unwrap().options.allocator;
        for action in ["build", "run", "test"] {
            assert_eq!(
                allocator(&[action, "Main.tz", "--allocator", "counting"]),
                Allocator::Counting
            );
        }
        for emit in ["object", "llvm", "header"] {
            assert_eq!(
                allocator(&["build", "Main.tz", "--emit", emit, "--allocator", "host"]),
                Allocator::Host
            );
            assert_eq!(
                allocator(&[
                    "build",
                    "Main.tz",
                    "--emit",
                    emit,
                    "--allocator",
                    "counting"
                ]),
                Allocator::Counting
            );
        }
        assert_eq!(
            allocator(&["build", "Main.tz", "--emit", "object"]),
            Allocator::System
        );
        // `small` is for native executables, objects, shared libraries, LLVM IR, and headers (PM05).
        for emit in ["object", "llvm", "header"] {
            assert_eq!(
                allocator(&["build", "Main.tz", "--emit", emit, "--allocator", "small"]),
                Allocator::Small
            );
        }
        assert_eq!(
            allocator(&["build", "Main.tz", "--allocator", "small"]),
            Allocator::Small
        );
        for value in ["system", "host", "counting"] {
            parse(&[
                "build",
                "Main.tz",
                "--target",
                "wasm32",
                "--allocator",
                value,
            ])
            .unwrap();
        }
        let freestanding = parse(&[
            "build",
            "Main.tz",
            "--emit",
            "object",
            "--allocator",
            "host",
            "--freestanding",
        ])
        .unwrap();
        assert!(freestanding.options.freestanding);
        let host_output = "--allocator host requires object, LLVM IR, header, or WebAssembly output; link the object into a host that defines tsuzuri_host_alloc, tsuzuri_host_free, and tsuzuri_host_realloc";
        for (values, message) in [
            (vec!["build", "Main.tz", "--allocator", "host"], host_output),
            (
                vec!["build", "Main.tz", "--emit", "wgsl", "--allocator", "host"],
                host_output,
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--emit",
                    "wgsl",
                    "--allocator",
                    "counting",
                ],
                "--allocator counting requires executable, object, shared library, LLVM IR, header, or WebAssembly output",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--allocator",
                    "small",
                ],
                "--allocator small requires a native target; WebAssembly modules keep their own heap",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm64",
                    "--allocator",
                    "small",
                ],
                "--allocator small requires a native target; WebAssembly modules keep their own heap",
            ),
            (
                vec!["build", "Main.tz", "--emit", "wgsl", "--allocator", "small"],
                "--allocator small requires executable, object, shared library, LLVM IR, or header output",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--emit",
                    "object",
                    "--trap-mode",
                    "return",
                    "--allocator",
                    "small",
                ],
                "--trap-mode return keeps its own tracked allocator; remove --allocator",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--emit",
                    "object",
                    "--freestanding",
                    "--allocator",
                    "small",
                ],
                "--freestanding requires --allocator host: without the C library the host provides the heap",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "threads",
                    "--allocator",
                    "host",
                ],
                "--allocator host cannot be combined with --wasm-feature threads; WASM threads keep their locked internal allocator",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--emit",
                    "object",
                    "--trap-mode",
                    "return",
                    "--allocator",
                    "counting",
                ],
                "--trap-mode return keeps its own tracked allocator; remove --allocator",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--emit",
                    "object",
                    "--allocator",
                    "pool",
                ],
                "allocator must be 'system', 'host', 'counting', or 'small'",
            ),
            (
                vec!["build", "Main.tz", "--emit", "object", "--allocator"],
                "--allocator needs a value",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--emit",
                    "object",
                    "--allocator",
                    "host",
                    "--allocator",
                    "host",
                ],
                "allocator specified more than once",
            ),
            (
                vec!["run", "Main.tz", "--allocator", "system"],
                "--allocator is only valid with build",
            ),
            (
                vec!["check", "Main.tz", "--allocator", "system"],
                "--allocator is only valid with build",
            ),
            (
                vec!["test", "Main.tz", "--allocator", "system"],
                "--allocator is only valid with build",
            ),
            (
                vec!["build", "Main.tz", "--emit", "object", "--freestanding"],
                "--freestanding requires --allocator host: without the C library the host provides the heap",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--allocator",
                    "host",
                    "--freestanding",
                ],
                "--freestanding requires a native target",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--emit",
                    "object",
                    "--allocator",
                    "host",
                    "--freestanding",
                    "--trap-info",
                ],
                "--freestanding cannot be combined with --trap-info or --debug-output: they write through the C library",
            ),
            (
                vec![
                    "build",
                    "Main.tz",
                    "--emit",
                    "object",
                    "--allocator",
                    "host",
                    "--freestanding",
                    "--freestanding",
                ],
                "freestanding specified more than once",
            ),
            (
                vec!["run", "Main.tz", "--freestanding"],
                "--freestanding is only valid with build",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
    }

    #[test]
    fn watch_arguments_accept_check_build_test_only() {
        let watch = |values: &[&str]| {
            parse_watch_arguments(&values.iter().map(OsString::from).collect::<Vec<_>>())
                .map_err(|error| error.message.clone())
        };
        for (values, action, input) in [
            (vec!["check", "Main.tz"], Action::Check, "Main.tz"),
            (
                vec!["build", "Main.tz", "-O0", "-o", "out"],
                Action::Build,
                "Main.tz",
            ),
            (
                vec!["test", "Specs.tz", "--filter", "x"],
                Action::Test,
                "Specs.tz",
            ),
            (vec!["check", "app", "--json"], Action::Check, "app"),
            // A directory named `watch` or `check` is a path after the command.
            (vec!["check", "watch"], Action::Check, "watch"),
            (vec!["build", "--", "check"], Action::Build, "check"),
        ] {
            let parsed = watch(&values).unwrap_or_else(|error| panic!("{values:?}: {error}"));
            assert_eq!(parsed.action, action, "{values:?}");
            assert_eq!(parsed.input, PathBuf::from(input), "{values:?}");
        }
        let usage = "watch runs check, build, or test; use tsuzuri watch check <path>";
        for values in [
            vec![],
            vec!["run", "Main.tz"],
            vec!["fmt", "Main.tz"],
            vec!["lsp"],
            vec!["doc", "app", "-o", "out"],
            vec!["bench", "Specs.tz"],
            vec!["watch", "check", "Main.tz"],
            // An input without a command is not a build: the command is always named.
            vec!["Main.tz"],
            vec!["--json", "check", "Main.tz"],
        ] {
            assert_eq!(watch(&values).unwrap_err(), usage, "{values:?}");
        }
        // The command's own rules apply.
        assert_eq!(
            watch(&["check", "Main.tz", "--no-cache"]).unwrap_err(),
            "--no-cache is only valid with build, run, script, or repl"
        );
        assert!(watch(&["check"]).is_err());
        assert!(watch(&["check", "a", "b"]).is_err());
    }

    #[test]
    fn serve_arguments_need_one_directory_and_valid_timeout() {
        let serve = |values: &[&str]| {
            parse_serve_arguments(&values.iter().map(OsString::from).collect::<Vec<_>>())
                .map_err(|error| error.message.clone())
        };
        let run = |input: &str, idle| ServeMode::Run {
            input: PathBuf::from(input),
            idle,
        };
        assert_eq!(serve(&["app"]), Ok(run("app", 1800)));
        assert_eq!(serve(&["app", "--idle-timeout", "1"]), Ok(run("app", 1)));
        assert_eq!(
            serve(&["--idle-timeout", "86400", "app"]),
            Ok(run("app", 86400))
        );
        assert_eq!(serve(&["app/Main.tz"]), Ok(run("app/Main.tz", 1800)));
        assert_eq!(
            serve(&["--status", "app"]),
            Ok(ServeMode::Status(PathBuf::from("app")))
        );
        assert_eq!(
            serve(&["app", "--stop"]),
            Ok(ServeMode::Stop(PathBuf::from("app")))
        );
        for values in [
            vec![],
            vec!["a", "b"],
            vec!["--status"],
            vec!["--idle-timeout", "5"],
            vec!["app", "--idle-timeout"],
            vec!["app", "--idle-timeout", "0"],
            vec!["app", "--idle-timeout", "86401"],
            vec!["app", "--idle-timeout", "x"],
            vec!["app", "--idle-timeout", "-1"],
            vec!["app", "--idle-timeout", "1", "--idle-timeout", "2"],
            vec!["app", "-O0"],
            vec!["app", "--json"],
            vec!["--status", "--stop", "app"],
            vec!["--status", "--status", "app"],
            vec!["--stop", "--stop", "app"],
            vec!["--status", "app", "--idle-timeout", "5"],
            vec!["--stop", "app", "--idle-timeout", "5"],
        ] {
            assert!(serve(&values).is_err(), "{values:?}");
        }
        assert_eq!(
            serve(&["app", "--idle-timeout", "0"]).unwrap_err(),
            "--idle-timeout must be an integer from 1 to 86400, not '0'"
        );
        assert_eq!(serve(&[]).unwrap_err(), SERVE_USAGE);
    }

    #[test]
    fn command_line_errors_carry_their_kinds() {
        let strings = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        for (values, expected) in [
            (
                &["build", "Main.tz", "--nope"][..],
                DiagnosticKind::UnknownOption,
            ),
            (
                &["build", "-O0", "-O3", "Main.tz"],
                DiagnosticKind::DuplicateOption,
            ),
            (
                &["build", "Main.tz", "--emit"],
                DiagnosticKind::OptionMissingValue,
            ),
            (
                &["build", "Main.tz", "--cpu", "fast"],
                DiagnosticKind::OptionInvalidValue,
            ),
            (
                &["build", "Main.tz", "--target", "nope"],
                DiagnosticKind::UnknownTarget,
            ),
            (&["build"], DiagnosticKind::MissingInput),
            (
                &["build", "a.tz", "b.tz"],
                DiagnosticKind::InputCountInvalid,
            ),
            (
                &["check", "Main.tz", "--strip"],
                DiagnosticKind::OptionInvalidForCommand,
            ),
            (
                &["test", "Main.tz", "--coverage", "c", "--list"],
                DiagnosticKind::OptionConflict,
            ),
            // `BuildOptions::validate` gives the kind, which the command line keeps.
            (
                &[
                    "build",
                    "Main.tz",
                    "--target",
                    "wasm32",
                    "--wasm-feature",
                    "net",
                ],
                DiagnosticKind::OptionRequiresOption,
            ),
        ] {
            let error = parse_arguments(&strings(values)).unwrap_err();
            assert_eq!(
                error.kind_of(),
                Some(expected),
                "{values:?}: {}",
                error.message
            );
            assert_eq!(
                (error.code, error.span),
                ("E2000", Span::default()),
                "{values:?}"
            );
        }
        let kind = |result: Result<(), Diagnostic>| result.unwrap_err().kind_of();
        let usage = Some(DiagnosticKind::UsageError);
        assert_eq!(
            kind(parse_repl_arguments(&strings(&["--bogus"])).map(drop)),
            usage
        );
        assert_eq!(kind(script_arguments(&strings(&[])).map(drop)), usage);
        assert_eq!(
            kind(parse_watch_arguments(&strings(&["run", "a.tz"])).map(drop)),
            usage
        );
        assert_eq!(
            kind(parse_serve_arguments(&strings(&["--status", "--stop", "app"])).map(drop)),
            Some(DiagnosticKind::OptionConflict)
        );
    }

    #[test]
    fn no_server_is_only_valid_with_check_or_build() {
        for values in [
            vec!["check", "Main.tz", "--no-server"],
            vec!["build", "Main.tz", "--no-server", "-O0"],
            vec!["--no-server", "Main.tz"],
        ] {
            assert!(parse(&values).unwrap().no_server, "{values:?}");
        }
        assert!(!parse(&["check", "Main.tz"]).unwrap().no_server);
        for values in [
            vec!["run", "Main.tz", "--no-server"],
            vec!["test", "Main.tz", "--no-server"],
            vec!["bench", "Main.tz", "--no-server"],
            vec!["doc", "Main.tz", "-o", "out", "--no-server"],
            vec!["fmt", "Main.tz", "--no-server"],
        ] {
            assert_eq!(
                parse(&values).unwrap_err(),
                "--no-server is only valid with check or build",
                "{values:?}"
            );
        }
        assert_eq!(
            parse(&["check", "Main.tz", "--no-server", "--no-server"]).unwrap_err(),
            "no-server specified more than once"
        );
        assert!(parse(&["lsp", "--no-server"]).is_err());
    }

    /// G27: the knowledge graph flags belong to check, build, run and test.
    #[test]
    fn accepts_the_kg_flags_only_where_they_apply() {
        for command in ["check", "build", "run", "test"] {
            let parsed = parse(&[command, "Main.tz", "--kg", "--kg-dir", "out"]).unwrap();
            assert!(parsed.kg.kg && !parsed.kg.no_kg, "{command}");
            assert_eq!(parsed.kg.dir, Some(PathBuf::from("out")), "{command}");
            assert!(parse(&[command, "Main.tz", "--no-kg"]).unwrap().kg.no_kg);
        }
        for values in [
            vec!["doc", "Main.tz", "-o", "out", "--kg"],
            vec!["fmt", "Main.tz", "--no-kg"],
            vec!["bench", "Main.tz", "--kg-dir", "x"],
        ] {
            assert_eq!(
                parse(&values).unwrap_err(),
                "--kg, --no-kg, and --kg-dir are only valid with check, build, run, or test",
                "{values:?}"
            );
        }
        for (values, message) in [
            (
                vec!["check", "Main.tz", "--kg", "--kg"],
                "kg specified more than once",
            ),
            (
                vec!["check", "Main.tz", "--no-kg", "--no-kg"],
                "no-kg specified more than once",
            ),
            (
                vec!["check", "Main.tz", "--kg-dir", "a", "--kg-dir", "b"],
                "kg-dir specified more than once",
            ),
            (
                vec!["check", "Main.tz", "--kg-dir"],
                "--kg-dir needs a value",
            ),
            (
                vec!["check", "Main.tz", "--kg-dir", ""],
                "--kg-dir must not be empty",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
        // Both flags parse; the settings reject them (E2000) before any source is read.
        assert!(parse(&["check", "Main.tz", "--kg", "--no-kg"]).is_ok());
    }

    /// G29: `tsuzuri mcp` takes `--root` and `--kg-dir`, each once and with a value.
    #[test]
    fn parses_mcp_arguments() {
        let parse = |values: &[&str]| {
            parse_mcp_arguments(&values.iter().map(OsString::from).collect::<Vec<_>>())
        };
        assert_eq!(parse(&[]), Ok(McpArguments::default()));
        assert_eq!(
            parse(&["--kg-dir", "b", "--root", "a"]),
            Ok(McpArguments {
                root: Some(PathBuf::from("a")),
                kg_dir: Some(PathBuf::from("b")),
            })
        );
        for (values, message) in [
            (
                vec!["--root", "a", "--root", "b"],
                "--root specified more than once",
            ),
            (vec!["--root"], "--root needs a directory"),
            (vec!["--kg-dir", ""], "--kg-dir needs a directory"),
            (
                vec!["--json"],
                "mcp takes no paths; supported options are --root and --kg-dir",
            ),
            (
                vec!["x"],
                "mcp takes no paths; supported options are --root and --kg-dir",
            ),
        ] {
            assert_eq!(parse(&values), Err(message.to_owned()), "{values:?}");
        }
    }

    /// G28: `--affected BASE` selects the tests of `test` and nothing else.
    #[test]
    fn accepts_affected_only_with_test() {
        let parsed = parse(&["test", "Main.tz", "--affected", "HEAD"]).unwrap();
        assert_eq!(parsed.affected.as_deref(), Some("HEAD"));
        for (values, message) in [
            (
                vec!["check", "Main.tz", "--affected", "HEAD"],
                "--affected is only valid with test",
            ),
            (
                vec!["test", "Main.tz", "--affected", "a", "--affected", "b"],
                "affected specified more than once",
            ),
            (
                vec!["test", "Main.tz", "--affected"],
                "--affected needs a value",
            ),
            (
                vec!["test", "Main.tz", "--affected", "HEAD", "--filter", "x"],
                "--affected cannot be combined with --filter or --index",
            ),
            (
                vec!["test", "Main.tz", "--affected", "HEAD", "--index", "0"],
                "--affected cannot be combined with --filter or --index",
            ),
            (
                vec!["test", "Main.tz", "--affected", "HEAD", "--no-kg"],
                "--affected needs the KG; remove --no-kg or TSUZURI_KG=0",
            ),
        ] {
            assert_eq!(parse(&values).unwrap_err(), message, "{values:?}");
        }
    }

    #[test]
    fn the_help_lists_the_kg_options() {
        let text = help();
        for needle in [
            "--kg-dir",
            "--no-kg",
            "TSUZURI_KG=0",
            "TSUZURI_KG_DIR",
            "tsuzuri kg build",
            "tsuzuri kg verify",
            "tsuzuri kg export",
            "tsuzuri kg brief",
            "tsuzuri kg show",
            "tsuzuri kg callers|callees",
            "tsuzuri kg search",
            "tsuzuri kg find",
            "tsuzuri kg path",
            "tsuzuri kg impact",
            "[--affected BASE]",
            "tsuzuri kg diagram",
        ] {
            assert!(text.contains(needle), "{needle}");
        }
    }

    /// A server hands a command's `out` and `err` to the client. A print that bypasses them in a
    /// function that `check` or `build` reach would appear on the server's terminal instead.
    #[test]
    fn only_functions_that_a_server_never_runs_print_directly() {
        let source = include_str!("main.rs");
        let source = &source[..source.find("#[cfg(test)]").unwrap()];
        let mut function = "";
        let mut found = std::collections::BTreeSet::new();
        for line in source.lines() {
            let line = line.trim_start();
            let declared = ["pub fn ", "async fn ", "fn "]
                .iter()
                .find_map(|prefix| line.strip_prefix(prefix));
            if let Some(rest) = declared {
                function = rest
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .next()
                    .unwrap();
            }
            let prints = ["println!(", "print!(", "io::stdout()", "io::stderr()"]
                .iter()
                .any(|site| line.contains(site));
            if prints && !line.starts_with("//") {
                found.insert(function);
            }
        }
        let expected = std::collections::BTreeSet::from([
            "api_diff_command",
            "audit_command",
            "bindgen_command",
            "debug_test",
            "explain_command",
            "fix_command",
            "guide_command",
            "main",
            "mcp_command",
            "new_project",
            "notarize_command",
            "print_coverage",
            "print_diagnostic",
            "print_diagnostics",
            "print_output",
            "prove_command",
            "publish_package",
            "repl_command",
            "run_bench_action",
            "run_doctest_action",
            "run_formatter",
            "run_test_action",
            "select_affected",
            "serve_main",
            "start_server",
            "watch_main",
        ]);
        assert_eq!(
            found, expected,
            "write through the `out` and `err` of `cli` in whatever `check` and `build` reach; \
             list a function here only if a server refuses its command"
        );
    }

    #[test]
    fn a_command_that_panics_is_not_trusted_and_the_state_keeps_the_compiler_it_pinned() {
        let directory = env::temp_dir().join(format!("tz-panic-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("Main.tz"), "42\n").unwrap();
        let mut server = CommandServer {
            state: tsuzuri::resident::ResidentState::new(),
            root: directory.clone(),
        };
        let pinned = server.state.compiler_identity();
        assert!(pinned.is_some());
        // A command that read the project leaves its sources in the state.
        let (code, out, _) = server
            .guarded(|out, _| {
                out.extend_from_slice(b"read\n");
                u8::from(tsuzuri::driver::Project::load(&directory).is_err())
            })
            .unwrap();
        assert_eq!((code, out.as_slice()), (0, b"read\n".as_slice()));
        if cfg!(unix) {
            assert!(server.state.bytes() > 0);
        }
        // A panic gives no result; the state forgets what it held, and it is still the state of
        // the compiler that the process started from.
        let outcome = server.guarded(|_, _| panic!("a command that panics"));
        assert!(outcome.is_none());
        assert_eq!(server.state.bytes(), 0);
        assert_eq!(server.state.compiler_identity(), pinned);
        // The state works after it.
        assert!(server.guarded(|_, _| 0).is_some());
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
