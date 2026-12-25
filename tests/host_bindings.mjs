// End-to-end test of `--emit shared` and the C#, Python and C++ bindings of E13 Phase 2 on the native
// target: the library exports only the public C ABI and links its extern imports from --link, each
// binding passes the same calls (scalars, buffers, strings, records, fixed arrays, handles), owned
// results leave no allocation behind (--allocator counting), a trap ends the process, and with
// --trap-mode return a trap becomes an exception of the host language. The headers of two libraries
// are read in one C or C++ translation unit and both libraries are called from it.
// usage: node tests/host_bindings.mjs target/release/tsuzuri
// Python 3 (PYTHON or python3), clang++ (TSUZURI_CLANGXX or clang++) and dotnet 8+ run when present.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? "target/release/tsuzuri");
const isWindows = process.platform === "win32";
const supportsTrapReturn = true;
const clang = process.env.TSUZURI_CLANG ?? "clang";
const isBundledClang = /tsuzuri-clang(?:\.exe)?$/i.test(clang);
const winTargetArgs = isWindows && !isBundledClang
  ? [`--target=${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`]
  : [];
const clangxx = process.env.TSUZURI_CLANGXX ?? (isWindows && !isBundledClang && /[\\/]/.test(clang)
  ? join(dirname(clang), "clang++.exe")
  : "clang++");
const python = process.env.PYTHON ?? (isWindows ? "python" : "python3");
const root = mkdtempSync(join(tmpdir(), "tsuzuri-host-bindings-"));
const fixture = join(root, "fixture");
cpSync(join(repository, "tests/fixtures/bindings_native"), fixture, { recursive: true });
const extension = isWindows ? "dll" : process.platform === "darwin" ? "dylib" : "so";
const libPrefix = isWindows ? "" : "lib";
const exeExt = isWindows ? ".exe" : "";
const objExt = isWindows ? "obj" : "o";
const picFlags = isWindows ? [] : ["-fPIC"];
const readobjTool = (() => {
  if (!isWindows) return "llvm-readobj";
  const candidate = /[\\/]/.test(clang) ? join(dirname(clang), "llvm-readobj.exe") : "";
  return candidate && existsSync(candidate) ? candidate : "llvm-readobj";
})();
const linkLibraryArgs = (libraryPath, directory) =>
  isWindows ? [libraryPath.replace(/\.dll$/i, ".lib")] : [libraryPath, `-Wl,-rpath,${directory}`];

function execute(program, args, options = {}) {
  const result = spawnSync(program, args, { encoding: "utf8", timeout: 600_000, maxBuffer: 16 * 1024 * 1024, ...options });
  if (options.allowFailure) return result;
  assert.ifError(result.error);
  assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
function available(program, args) {
  const result = spawnSync(program, args, { encoding: "utf8" });
  return result.status === 0 ? result.stdout.trim() : null;
}
function rejected(args, code, status, message) {
  const result = execute(compiler, args, { allowFailure: true });
  assert.equal(result.status, status, `${args.join(" ")}\n${result.stderr}`);
  assert.match(result.stderr, new RegExp(`error\\[${code}\\]`), result.stderr);
  if (message) assert.ok(result.stderr.includes(message), `${args.join(" ")}\n${result.stderr}`);
}
// The defined external symbols of a shared library.
function exported(library) {
  if (isWindows) {
    return execute(readobjTool, ["--coff-exports", library])
      .stdout.split(/\r?\n/)
      .map((line) => /^\s*Name:\s*(\S+)\s*$/.exec(line)?.[1])
      .filter(Boolean)
      .sort();
  }
  const listing = process.platform === "darwin" ? execute("nm", ["-gU", library]).stdout : execute("nm", ["-D", "--defined-only", library]).stdout;
  return listing.split("\n").map((line) => line.trim().split(/\s+/).at(-1)).filter(Boolean)
    .map((name) => (process.platform === "darwin" ? name.replace(/^_/, "") : name)).sort();
}

const exportNames = ["add", "add_u64", "area", "check", "checksum", "copy_text", "copy_utf8", "copy_values", "counters", "divide", "make_bytes", "make_window", "narrow", "negate", "pass_through", "peek", "scaled", "sum_float", "twice32", "update", "widen", "window_total"];

try {
  const host = join(root, `host.${objExt}`);
  execute(clang, [...winTargetArgs, "-c", ...picFlags, "-O2", join(repository, "tests/host_bindings_host.c"), "-o", host]);
  // The bindings come from the sources alone and are byte-identical every time.
  const directories = {};
  for (const kind of ["py", "cpp", "cs", "swift"]) mkdirSync((directories[kind] = join(root, kind)));
  mkdirSync(join(root, "again"));
  const bindings = (kind, output, ...flags) => {
    // The file name names the library, so the second copy keeps it in another directory.
    const again = join(root, "again", basename(output));
    for (const path of [output, again]) execute(compiler, ["build", fixture, "--emit", `bindings-${kind}`, ...flags, "-o", path]);
    assert.deepEqual(readFileSync(output), readFileSync(again), `${kind} bindings are deterministic`);
  };
  bindings("py", join(directories.py, "native.py"));
  bindings("py", join(directories.py, "native_trap.py"), "--trap-mode", "return");
  bindings("cpp", join(directories.cpp, "native.hpp"));
  bindings("cpp", join(directories.cpp, "native_trap.hpp"), "--trap-mode", "return");
  bindings("cs", join(directories.cs, "native.cs"));
  bindings("cs", join(directories.cs, "native_trap.cs"), "--trap-mode", "return");
  bindings("swift", join(directories.swift, "native.swift"));
  bindings("swift", join(directories.swift, "native_trap.swift"), "--trap-mode", "return");
  execute(compiler, ["build", fixture, "--emit", "header", "--allocator", "counting", "-o", join(directories.cpp, "native.h")]);
  execute(compiler, ["build", fixture, "--emit", "header", "--trap-mode", "return", "-o", join(directories.cpp, "native_trap.h")]);

  // The library of --trap-mode return, and its trap side table (E2000 on Windows until W35).
  const trapLibrary = join(root, `${libPrefix}native_trap.${extension}`);
  if (supportsTrapReturn) {
    execute(compiler, ["build", fixture, "--emit", "shared", "--trap-mode", "return", "--link", host, "-o", trapLibrary]);
    assert.ok(existsSync(`${trapLibrary}.trap.json`));
    assert.deepEqual(exported(trapLibrary), [...exportNames.map((name) => `tsuzuri_try_${name}`), "tsuzuri_alloc", "tsuzuri_free", ...exportNames.map((name) => `tz_${name}`)].sort());
  } else {
    rejected(["build", fixture, "--emit", "shared", "--trap-mode", "return", "--link", host, "-o", trapLibrary], "E2000", 2, "--trap-mode return is not supported for Windows shared libraries yet");
  }

  const rawPythonVersion = available(python, ["--version"]);
  const pythonArch = rawPythonVersion && isWindows
    ? available(python, ["-c", "import sysconfig; p = sysconfig.get_platform(); print('arm64' if p == 'win-arm64' else 'x64' if p == 'win-amd64' else p)"])
    : process.arch;
  const pythonVersion = rawPythonVersion && pythonArch === process.arch ? rawPythonVersion : null;
  const clangxxVersion = available(clangxx, ["--version"])?.split("\n")[0];
  for (const optimization of ["-O0", "-O3"]) {
    // The file name is the library's install name (soname / DLL name), which hosts record when they link it.
    mkdirSync(join(root, optimization));
    const library = join(root, optimization, `${libPrefix}native.${extension}`);
    execute(compiler, ["build", fixture, "--emit", "shared", "--allocator", "counting", "--link", host, optimization, "-o", library]);
    // Only the public C ABI leaves the library; the runtime and the host's own functions stay inside.
    assert.deepEqual(exported(library), ["tsuzuri_alloc", "tsuzuri_alloc_stats", "tsuzuri_free", ...exportNames.map((name) => `tz_${name}`)].sort());
    if (pythonVersion) {
      // Unlink first so macOS ARM64 reads the code signature of the new Mach-O dylib inode.
      const pyLib = join(directories.py, `${libPrefix}native.${extension}`);
      rmSync(pyLib, { force: true });
      copyFileSync(library, pyLib);
      if (supportsTrapReturn) {
        const pyTrapLib = join(directories.py, `${libPrefix}native_trap.${extension}`);
        rmSync(pyTrapLib, { force: true });
        copyFileSync(trapLibrary, pyTrapLib);
        execute(python, [join(repository, "tests/host_bindings_test.py"), join(directories.py, "native.py"), pyLib, join(directories.py, "native_trap.py"), pyTrapLib, `${trapLibrary}.trap.json`]);
      } else {
        execute(python, [join(repository, "tests/host_bindings_test.py"), join(directories.py, "native.py"), pyLib]);
      }
      execute(python, ["-c", `import sys; sys.path.insert(0, ${JSON.stringify(directories.py)}); import native; assert native.load().add(40, 2) == 42`]);
    }
    if (clangxxVersion) {
      const program = join(directories.cpp, `cpp${optimization}${exeExt}`);
      const dstLib = join(directories.cpp, `${libPrefix}native.${extension}`);
      rmSync(dstLib, { force: true });
      copyFileSync(library, dstLib);
      if (isWindows) copyFileSync(library.replace(/\.dll$/i, ".lib"), dstLib.replace(/\.dll$/i, ".lib"));
      execute(clangxx, [...winTargetArgs, "-std=c++20", "-Wall", "-Wextra", "-Werror", optimization, join(repository, "tests/host_bindings_test.cpp"), "-I", directories.cpp, ...linkLibraryArgs(dstLib, directories.cpp), "-o", program]);
      execute(program, []);
      // A trap ends the process when the library was not built with --trap-mode return.
      const trapped = execute(program, ["trap"], { allowFailure: true });
      assert.ok(trapped.status !== 0, `the trap ended the process: ${trapped.status} ${trapped.signal}`);
    }
    console.log(`host bindings: ${optimization} passed (${[pythonVersion && "Python", clangxxVersion && "C++"].filter(Boolean).join(", ") || "no host language found"})`);
  }
  if (clangxxVersion && supportsTrapReturn) {
    const program = join(directories.cpp, `cpp-trap${exeExt}`);
    const dstTrapLib = join(directories.cpp, `${libPrefix}native_trap.${extension}`);
    rmSync(dstTrapLib, { force: true });
    copyFileSync(trapLibrary, dstTrapLib);
    if (isWindows) copyFileSync(trapLibrary.replace(/\.dll$/i, ".lib"), dstTrapLib.replace(/\.dll$/i, ".lib"));
    execute(clangxx, [...winTargetArgs, "-std=c++20", "-Wall", "-Wextra", "-Werror", "-O2", "-DTRAP_MODE", join(repository, "tests/host_bindings_test.cpp"), "-I", directories.cpp, ...linkLibraryArgs(dstTrapLib, directories.cpp), "-o", program]);
    execute(program, []);
    console.log(`host bindings: C++ --trap-mode return passed (${clangxxVersion})`);
  } else if (!clangxxVersion) {
    console.log("host bindings: C++ skipped (no clang++)");
  }
  if (!pythonVersion) {
    console.log(rawPythonVersion ? `host bindings: Python skipped (${rawPythonVersion} is ${pythonArch}, target is ${process.arch})` : "host bindings: Python skipped (no python3)");
  }

  // Two libraries in one translation unit: every header carries the shared declarations behind one
  // guard, and liba and libb both export the record of the package they depend on, which stands behind
  // a guard of its own. C11, C++17 and the C++20 bindings of both read the headers together and call
  // both libraries; libb is built with --trap-mode return where supported.
  const two = join(root, "two");
  const twoOut = join(two, "out");
  for (const directory of ["common", "liba", "libb", "out"]) mkdirSync(join(two, directory), { recursive: true });
  writeFileSync(join(two, "common", "Tsuzuri.toml"), '[package]\nname = "common"\nversion = "0.1.0"\n');
  writeFileSync(join(two, "common", "Geo.tz"), "record Point { x: f64, y: f64 }\n");
  for (const name of ["liba", "libb"]) {
    writeFileSync(join(two, name, "Tsuzuri.toml"), `[package]\nname = "${name}"\nversion = "0.1.0"\n\n[dependencies]\ncommon = { path = "../common" }\n`);
  }
  writeFileSync(join(two, "liba", "Lib.tz"), "export def coordinate_sum :: ref Common::Geo.Point -> f64\nfn coordinate_sum point = point.x + point.y\n\nexport def greet :: ref string -> string\nfn greet name = strdup name\n");
  writeFileSync(join(two, "libb", "Lib.tz"), "export def origin :: own i64 -> Common::Geo.Point\nfn origin x = Common::Geo.Point { x: x as f64, y: 0.5 }\n\nexport def total :: ref [i64] -> i64\nfn total values = Array.sum values\n\nexport def echo :: ref utf8string -> utf8string\nfn echo text = Utf8String.clone text\n\nexport def divide :: own i64 -> own i64 -> i64\nfn divide a b = a / b\n");
  // On POSIX libb uses --trap-mode return; on Windows libb uses --allocator small while liba uses
  // system, verifying DLL-specific tsuzuri_free resolution across mixed allocators and CRT heaps.
  const libbApiFlags = supportsTrapReturn ? ["--trap-mode", "return"] : [];
  const libbSharedFlags = supportsTrapReturn ? ["--trap-mode", "return"] : ["--allocator", "small"];
  const libraries = {
    liba: { source: join(two, "liba", "Lib.tz"), apiFlags: [], sharedFlags: [] },
    libb: { source: join(two, "libb", "Lib.tz"), apiFlags: libbApiFlags, sharedFlags: libbSharedFlags },
  };
  for (const [name, { source, apiFlags, sharedFlags }] of Object.entries(libraries)) {
    execute(compiler, ["build", source, "--emit", "header", ...apiFlags, "-o", join(twoOut, `${name}.h`)]);
    execute(compiler, ["build", source, "--emit", "shared", ...sharedFlags, "-o", join(twoOut, `${libPrefix}${name}.${extension}`)]);
    if (clangxxVersion) execute(compiler, ["build", source, "--emit", "bindings-cpp", ...apiFlags, "-o", join(twoOut, `${name}.hpp`)]);
  }
  execute(compiler, ["build", libraries.libb.source, "--emit", "header", ...libbApiFlags, "-o", join(two, "again.h")]);
  assert.deepEqual(readFileSync(join(two, "again.h")), readFileSync(join(twoOut, "libb.h")), "the header is deterministic");
  const twoHost = join(repository, "tests/host_bindings_two_libraries.c");
  const twoFlags = [...winTargetArgs, ...(supportsTrapReturn ? [] : ["-DTSUZURI_NO_TRAP_MODE"]), "-Wall", "-Wextra", "-pedantic", "-Werror", "-I", twoOut];
  const twoLink = isWindows
    ? [join(twoOut, "liba.lib"), join(twoOut, "libb.lib")]
    : [join(twoOut, `libliba.${extension}`), join(twoOut, `liblibb.${extension}`), `-Wl,-rpath,${twoOut}`];
  const twoRuns = [[clang, "C11", ["-std=c11", ...twoFlags, twoHost]]];
  if (clangxxVersion) {
    twoRuns.push(
      [clangxx, "C++17", ["-std=c++17", ...twoFlags, "-x", "c++", twoHost, "-x", "none"]],
      [clangxx, "C++20 bindings", ["-std=c++20", "-DTSUZURI_CPP_BINDINGS", ...twoFlags, "-x", "c++", twoHost, "-x", "none"]],
      ...(isWindows
        ? [[clangxx, "C++20 bindings NO_STRICT", ["-std=c++20", "-DNO_STRICT", "-DTSUZURI_CPP_BINDINGS", ...twoFlags, "-x", "c++", twoHost, "-x", "none"]]]
        : []),
    );
  }
  for (const [tool, label, args] of twoRuns) {
    const program = join(twoOut, `${label.replace(/\W+/g, "_")}${exeExt}`);
    execute(tool, [...args, ...twoLink, "-o", program]);
    assert.match(execute(program, []).stdout, /^two libraries passed\r?$/m, label);
  }
  if (isWindows && clangxxVersion) {
    // Windows SDK headers define macros such as `near`, `far`, `cdecl`, `pascal`, and `ERROR`;
    // generated C++ headers must shield their namespace, export, and field identifiers while
    // preserving the caller's macro state.
    const macroDir = join(root, "win-macros");
    const macroOut = join(macroDir, "out");
    mkdirSync(macroOut, { recursive: true });
    writeFileSync(
      join(macroDir, "Main.tz"),
      [
        "record Span { near: i64, far: i64, cdecl: i64, pascal: i64 }",
        "export def near :: i64 -> [ubyte]",
        "fn near n = Array.init n (\\i -> (65 + i) as ubyte)",
        "export def far :: ref Span -> [ubyte]",
        "fn far s = Array.init (s.far - s.near) (\\i -> (97 + i) as ubyte)",
        "export def cdecl :: i64 -> [ubyte]",
        "fn cdecl n = Array.init n (\\i -> (48 + i) as ubyte)",
        "export def pascal :: ref Span -> [ubyte]",
        "fn pascal s = Array.init (s.pascal - s.cdecl) (\\i -> (65 + i) as ubyte)",
        "",
      ].join("\n"),
    );
    for (const stem of ["near", "cdecl", "ERROR"]) {
      execute(compiler, ["build", macroDir, "--emit", "header", "-o", join(macroOut, `${stem}.h`)]);
      execute(compiler, ["build", macroDir, "--emit", "bindings-cpp", "-o", join(macroOut, `${stem}.hpp`)]);
      execute(compiler, ["build", macroDir, "--emit", "shared", "-o", join(macroOut, `${stem}.dll`)]);
    }
    const macroPlainCpp = join(macroDir, "macro_plain.cpp");
    writeFileSync(
      macroPlainCpp,
      [
        "#undef NDEBUG",
        "#include <cassert>",
        '#include "ERROR.hpp"',
        '#include "near.hpp"',
        '#include "cdecl.hpp"',
        "#include <windows.h>",
        "int main(int argc, char **) {",
        "  if (argc > 100) {",
        "    (void)::MessageBoxW(nullptr, L\"msg\", L\"cap\", MB_OK);",
        "  }",
        "  tz_record_4Main_4Span s{1, 3, 2, 5};",
        "  auto a = tsuzuri::near::near(3);",
        "  auto b = tsuzuri::near::far(s);",
        "  auto c = tsuzuri::cdecl::cdecl(2);",
        "  auto d = tsuzuri::cdecl::pascal(s);",
        "  auto e = tsuzuri::ERROR::near(4);",
        "  assert(a.size() == 3 && b.size() == 2 && c.size() == 2 && d.size() == 3 && e.size() == 4);",
        "  return 0;",
        "}",
        "",
      ].join("\n"),
    );
    const macroWithWinCpp = join(macroDir, "macro_with_win.cpp");
    writeFileSync(
      macroWithWinCpp,
      [
        "#undef NDEBUG",
        "#include <windows.h>",
        "#include <cassert>",
        '#include "near.hpp"',
        '#include "cdecl.hpp"',
        '#include "ERROR.hpp"',
        "static_assert(ERROR == 0, \"caller ERROR macro preserved\");",
        "#undef near",
        "#undef far",
        "#undef cdecl",
        "#undef pascal",
        "#undef ERROR",
        "int main() {",
        "  tz_record_4Main_4Span s{0, 2, 1, 3};",
        "  auto a = tsuzuri::near::near(2);",
        "  auto b = tsuzuri::cdecl::pascal(s);",
        "  auto c = tsuzuri::ERROR::far(s);",
        "  assert(a.size() == 2 && b.size() == 2 && c.size() == 2);",
        "  return 0;",
        "}",
        "",
      ].join("\n"),
    );
    const macroLibs = [join(macroOut, "near.lib"), join(macroOut, "cdecl.lib"), join(macroOut, "ERROR.lib"), "-luser32"];
    for (const [tag, src] of [["plain", macroPlainCpp], ["with_win", macroWithWinCpp]]) {
      const exe = join(macroOut, `macro_${tag}.exe`);
      execute(clangxx, [...winTargetArgs, "-std=c++20", "-Wall", "-Wextra", "-pedantic", "-Werror", "-I", macroOut, src, ...macroLibs, "-o", exe]);
      execute(exe, []);
    }
  }
  console.log(`host bindings: two libraries in one translation unit passed (${twoRuns.map(([, label]) => label).join(", ")})`);

  // C#: one console project with both bindings, against both libraries.
  const rawDotnetVersion = available("dotnet", ["--version"]);
  const dotnetInfo = rawDotnetVersion && isWindows ? available("dotnet", ["--info"]) ?? "" : "";
  const dotnetArchMatch = !isWindows || new RegExp(`^\\s*Architecture:\\s*${process.arch}\\s*$`, "im").test(dotnetInfo);
  const dotnetVersion = rawDotnetVersion && dotnetArchMatch ? rawDotnetVersion : null;
  const major = Number(dotnetVersion?.split(".")[0]);
  if (major >= 8) {
    const project = directories.cs;
    copyFileSync(join(repository, "tests/host_bindings_test.cs"), join(project, "Program.cs"));
    writeFileSync(join(project, "bindings.csproj"), `<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net${major}.0</TargetFramework>
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
    <Nullable>enable</Nullable>
    <ImplicitUsings>disable</ImplicitUsings>
    <TreatWarningsAsErrors>true</TreatWarningsAsErrors>
  </PropertyGroup>
</Project>
`);
    const environment = { ...process.env, DOTNET_CLI_TELEMETRY_OPTOUT: "1", DOTNET_NOLOGO: "1", DOTNET_SKIP_FIRST_TIME_EXPERIENCE: "1" };
    delete environment.Platform;
    // Freed memory is overwritten, so a buffer freed during a copy shows (macOS, glibc).
    const scribbled = { ...environment, MallocScribble: "1", MALLOC_PERTURB_: "85" };
    const csOut = join(project, "out");
    execute("dotnet", ["build", "-c", "Release", "-o", csOut, "-nologo", "-v", "q"], { cwd: project, env: environment });
    for (const optimization of ["-O0", "-O3"]) {
      const csArgs = [join(csOut, "bindings.dll"), join(root, optimization, `${libPrefix}native.${extension}`)];
      if (supportsTrapReturn) csArgs.push(trapLibrary);
      const output = execute("dotnet", csArgs, { env: scribbled });
      assert.match(output.stdout, supportsTrapReturn ? /^csharp bindings passed \(trap site \d+\)/ : /^csharp bindings passed/);
    }
    console.log(`host bindings: C# passed (.NET SDK ${dotnetVersion})`);
  } else {
    console.log("host bindings: C# skipped (no .NET 8 or later SDK)");
  }

  // Swift (M11): bridging header (`-import-objc-header`) and module map (`NativeC`), in Swift 5,
  // Swift 6, and `-default-isolation MainActor`, plus `--trap-mode return` and NS02 Optional.
  const swiftc = process.env.TSUZURI_SWIFTC ?? "swiftc";
  const swiftVersion = process.platform === "darwin" ? available(swiftc, ["--version"])?.split("\n")[0] : null;
  if (swiftVersion) {
    const swiftDir = directories.swift;
    copyFileSync(join(directories.cpp, "native.h"), join(swiftDir, "native.h"));
    copyFileSync(join(directories.cpp, "native_trap.h"), join(swiftDir, "native_trap.h"));
    copyFileSync(join(root, "-O3", `${libPrefix}native.${extension}`), join(swiftDir, `${libPrefix}native.${extension}`));
    copyFileSync(trapLibrary, join(swiftDir, `${libPrefix}native_trap.${extension}`));
    const swiftTest = join(repository, "tests/host_bindings_test.swift");
    const rpathArgs = ["-Xlinker", "-rpath", "-Xlinker", swiftDir];
    const supportsMainActorDefault = spawnSync(
      swiftc,
      ["-typecheck", "-swift-version", "6", "-default-isolation", "MainActor", "-import-objc-header", join(swiftDir, "native.h"), join(swiftDir, "native.swift")],
      { encoding: "utf8" },
    ).status === 0;

    for (const opt of ["-Onone", "-O"]) {
      const exe = join(swiftDir, `swift_bridge_${opt}`);
      execute(swiftc, ["-swift-version", "6", "-warnings-as-errors", opt, "-import-objc-header", join(swiftDir, "native.h"), join(swiftDir, "native.swift"), swiftTest, join(swiftDir, `${libPrefix}native.${extension}`), ...rpathArgs, "-o", exe]);
      execute(exe, []);
      const trapped = execute(exe, ["trap"], { allowFailure: true });
      assert.ok(trapped.status !== 0 || trapped.signal !== null, "unwrapped trap ends the Swift host process");
    }
    execute(swiftc, ["-swift-version", "5", "-warnings-as-errors", "-import-objc-header", join(swiftDir, "native.h"), join(swiftDir, "native.swift"), swiftTest, join(swiftDir, `${libPrefix}native.${extension}`), ...rpathArgs, "-o", join(swiftDir, "swift5")]);
    execute(join(swiftDir, "swift5"), []);

    if (supportsMainActorDefault) {
      const actorExe = join(swiftDir, "swift_main_actor");
      execute(swiftc, ["-swift-version", "6", "-default-isolation", "MainActor", "-warnings-as-errors", "-import-objc-header", join(swiftDir, "native.h"), join(swiftDir, "native.swift"), swiftTest, join(swiftDir, `${libPrefix}native.${extension}`), ...rpathArgs, "-o", actorExe]);
      execute(actorExe, []);
    }

    // Module map path without `-import-objc-header`.
    const modDir = join(swiftDir, "mod");
    mkdirSync(modDir);
    copyFileSync(join(swiftDir, "native.h"), join(modDir, "native.h"));
    writeFileSync(join(modDir, "module.modulemap"), 'module NativeC {\n  header "native.h"\n  export *\n}\n');
    const modExe = join(swiftDir, "swift_modmap");
    execute(swiftc, ["-swift-version", "6", "-warnings-as-errors", "-I", modDir, join(swiftDir, "native.swift"), swiftTest, join(swiftDir, `${libPrefix}native.${extension}`), ...rpathArgs, "-o", modExe]);
    execute(modExe, []);

    // `--trap-mode return` throws `NativeTrap.TrapError` and recovers cleanly.
    const trapArgs = ["-swift-version", "6", "-warnings-as-errors", "-DTRAP_MODE", ...(supportsMainActorDefault ? ["-default-isolation", "MainActor"] : []), "-import-objc-header", join(swiftDir, "native_trap.h"), join(swiftDir, "native_trap.swift"), swiftTest, join(swiftDir, `${libPrefix}native_trap.${extension}`), ...rpathArgs, "-o", join(swiftDir, "swift_trap")];
    execute(swiftc, trapArgs);
    execute(join(swiftDir, "swift_trap"), []);

    // NS02 Optional (`Maybe<H>`, `Maybe<ref R>`) and NC12 numeric slice (`[f32]`, `[i16]`) round-trip in Swift.
    const optDir = join(swiftDir, "optional");
    mkdirSync(optDir);
    writeFileSync(
      join(optDir, "Main.tz"),
      [
        "extern type Token",
        "record Boxed { count: i64 }",
        "export def keep_token :: own Maybe<Token> -> Maybe<ref Boxed> -> Maybe<Token>",
        "fn keep_token tok boxed = match boxed with",
        "    | Maybe.Some b -> if b.count > 0 then tok else Maybe.None",
        "    | Maybe.None -> Maybe.None",
        "export def dot_f32 :: ref [f32] -> ref [i16] -> f32",
        "fn dot_f32 xs ys =",
        "    let mut acc: f32 = 0.0f32",
        "    for i in 0 ..< xs.length do",
        "        acc = acc + xs[i] * (ys[i] as f32)",
        "    acc",
        "",
      ].join("\n"),
    );
    execute(compiler, ["build", optDir, "--emit", "header", "-o", join(optDir, "opt.h")]);
    execute(compiler, ["build", optDir, "--emit", "bindings-swift", "-o", join(optDir, "opt.swift")]);
    execute(compiler, ["build", optDir, "--emit", "object", "-o", join(optDir, "opt.o")]);
    writeFileSync(
      join(optDir, "main.swift"),
      [
        'let tok = Opt.Token(raw: OpaquePointer(bitPattern: 0x5678)!)',
        'assert(Opt.keep_token(tok, tz_record_4Main_5Boxed(count: 3)) == tok)',
        'assert(Opt.keep_token(tok, tz_record_4Main_5Boxed(count: 0)) == nil)',
        'assert(Opt.keep_token(tok, nil) == nil)',
        'assert(Opt.keep_token(nil, tz_record_4Main_5Boxed(count: 3)) == nil)',
        'assert(Opt.dot_f32([1.5, 2.0], [2, -3]) == -3.0)',
        "",
      ].join("\n"),
    );
    const optExe = join(optDir, "opt_swift");
    execute(swiftc, ["-swift-version", "6", "-warnings-as-errors", "-import-objc-header", join(optDir, "opt.h"), join(optDir, "opt.swift"), join(optDir, "main.swift"), join(optDir, "opt.o"), "-o", optExe]);
    execute(optExe, []);
    console.log(`host bindings: Swift passed (${swiftVersion})`);
  } else if (process.platform === "darwin") {
    console.log("host bindings: Swift skipped (no swiftc)");
  }

  // The build cache: a library records its file name as its install name (soname / import-library DLL name), so a build to
  // another name does not restore the cached library; the same name in another directory does.
  const cacheable = join(root, "cacheable");
  mkdirSync(cacheable);
  writeFileSync(join(cacheable, "Main.tz"), "export def add :: i64 -> i64 -> i64 = \\left right ->\n    left + right\n");
  const cache = join(root, "cache");
  const installName = (library) => {
    if (isWindows) {
      return /File:\s*(.+?)\r?\nFormat:\s*COFF-import-file-/.exec(execute(readobjTool, [library.replace(/\.dll$/i, ".lib")]).stdout)?.[1];
    }
    return process.platform === "darwin"
      ? execute("otool", ["-D", library]).stdout.trim().split("\n").at(-1)
      : /\(SONAME\)\s+Library soname: \[(.+)\]/.exec(execute("readelf", ["-d", library]).stdout)?.[1];
  };
  for (const [directory, file, entries] of [["first", `${libPrefix}foo.${extension}`, 1], ["second", `${libPrefix}bar.${extension}`, 2], ["third", `${libPrefix}foo.${extension}`, 2]]) {
    const library = join(root, directory, file);
    execute(compiler, ["build", cacheable, "--emit", "shared", "-o", library], { env: { ...process.env, TSUZURI_CACHE_DIR: cache } });
    assert.equal(installName(library), process.platform === "darwin" ? `@rpath/${file}` : file, `${directory}/${file}`);
    assert.equal(readdirSync(cache).filter((name) => /^[0-9a-f]{64}$/.test(name)).length, entries, `cache entries after ${directory}/${file}`);
  }
  console.log("host bindings: shared library cache passed");

  // The command line.
  const out = join(root, "rejected");
  rejected(["build", fixture, "--emit", "shared", "--target", "wasm32", "-o", `${out}.${extension}`], "E2000", 2, "'--emit shared' requires '--target native'");
  if (isWindows) {
    rejected(["build", fixture, "--emit", "shared", "-o", `${out}.so`], "E2000", 2, "a Windows shared library must end with '.dll'");
  }
  rejected(["build", fixture, "--emit", "bindings-cs", "--target", "wasm32", "-o", `${out}.cs`], "E2000", 2, "'--emit bindings-cs' requires '--target native'");
  rejected(["build", fixture, "--emit", "bindings-py", "-o", `${out}.txt`], "E2000", 2, "bindings output must end with '.py'; its file name, without the extension, names the shared library");
  rejected(["build", fixture, "--emit", "bindings-cpp", "-o", `${out}.h`], "E2000", 2, "bindings output must end with '.hpp'");
  rejected(["build", fixture, "--emit", "bindings-swift", "-o", `${out}.h`], "E2000", 2, "bindings output must end with '.swift'");
  rejected(["build", fixture, "--emit", "bindings-swift", "--trap-info", "-o", `${out}.swift`], "E2000", 2, "--trap-info is not valid for bindings output; pass it when building the shared library");
  rejected(["build", fixture, "--emit", "bindings-cpp", "--trap-info", "-o", `${out}.hpp`], "E2000", 2, "--trap-info is not valid for bindings output; pass it when building the shared library");
  rejected(["build", fixture, "--emit", "bindings-cs", "--allocator", "counting", "-o", `${out}.cs`], "E2000", 2, "--allocator is not valid for bindings output; pass it when building the shared library");
  rejected(["build", fixture, "--emit", "shared", "--allocator", "host", "-o", `${out}.${extension}`], "E2000", 2, "--allocator host cannot be combined with --emit shared");
  rejected(["build", fixture, "--emit", "bindings-py", "--cpu", "native", "-o", `${out}.py`], "E2000", 2, "'--cpu native' requires native executable or object output");
  // The extern imports of a shared library resolve when it is linked, as for an executable.
  rejected(["build", fixture, "--emit", "shared", "-o", `${out}.${extension}`], "E2002", 1);
  const empty = join(root, "empty");
  mkdirSync(empty);
  writeFileSync(join(empty, "Lib.tz"), "def one :: i64\nfn one = 1\n");
  rejected(["build", join(empty, "Lib.tz"), "--emit", "shared", "-o", `${out}.${extension}`], "E2004", 1, "a shared library needs at least one 'export def' entry point");
  rejected(["build", join(empty, "Lib.tz"), "--emit", "bindings-cs", "-o", `${out}.cs`], "E2004", 1, "bindings need at least one 'export def' entry point");
  for (const suffix of [`.${extension}`, ".lib", ".so", ".cs", ".py", ".hpp", ".swift", ".txt", ".h"]) assert.ok(!existsSync(`${out}${suffix}`));
  console.log("host bindings: command line checks passed");

  // NS02: nullable `Maybe<H>`, `Maybe<ref H>`, and `Maybe<ref R>` in `export def` across C, C++, Python, and C# (normal and --trap-mode return where supported).
  const ns02Dir = join(root, "ns02");
  const ns02Out = join(ns02Dir, "out");
  mkdirSync(ns02Out, { recursive: true });
  const ns02HostC = join(ns02Dir, "ns02_host.c");
  const ns02HostObj = join(ns02Dir, `ns02_host.${objExt}`);
  writeFileSync(ns02HostC, [
    "#include <stdint.h>",
    "#include <stdlib.h>",
    "typedef struct { int64_t id; } ns02_item;",
    "void *ns02_item_new(int64_t id) { ns02_item *p = malloc(sizeof(ns02_item)); p->id = id; return p; }",
    "int64_t ns02_item_id(const void *p) { return ((const ns02_item *)p)->id; }",
    "void ns02_item_free(void *p) { free(p); }",
    "",
  ].join("\n"));
  execute(clang, [...winTargetArgs, "-c", ...picFlags, "-O2", ns02HostC, "-o", ns02HostObj]);
  writeFileSync(join(ns02Dir, "Main.tz"), [
    "extern type Item",
    "record Filter { min_id: i64, divisor: i64 }",
    'extern "ns02_item_new" def item_new :: i64 -> Item',
    'extern "ns02_item_id" def item_id :: ref Item -> i64',
    'extern "ns02_item_free" def item_free :: Item -> unit',
    "export def make_if_positive :: i64 -> Maybe<Item>",
    "fn make_if_positive n = if n > 0 then Some (item_new n) else None",
    "export def peek_or :: Maybe<ref Item> -> i64 -> i64",
    "fn peek_or m fallback = match m with | Some h -> item_id h | None -> fallback",
    "export def consume_filtered :: Maybe<Item> -> Maybe<ref Filter> -> i64",
    "fn consume_filtered m mf =",
    "    let bonus = match mf with | Some f -> f.min_id / f.divisor | None -> 0",
    "    match m with",
    "    | Some h ->",
    "        let v = item_id (ref h)",
    "        item_free h",
    "        v + bonus",
    "    | None -> -1 + bonus",
    "",
  ].join("\n"));
  const ns02Lib = join(ns02Out, `${libPrefix}ns02.${extension}`);
  const ns02TrapLib = join(ns02Out, `${libPrefix}ns02_trap.${extension}`);
  execute(compiler, ["build", ns02Dir, "--emit", "shared", "--allocator", "counting", "--link", ns02HostObj, "-O2", "-o", ns02Lib]);
  if (supportsTrapReturn) {
    execute(compiler, ["build", ns02Dir, "--emit", "shared", "--trap-mode", "return", "--link", ns02HostObj, "-O2", "-o", ns02TrapLib]);
  }
  execute(compiler, ["build", ns02Dir, "--emit", "header", "--allocator", "counting", "-o", join(ns02Out, "ns02.h")]);
  execute(compiler, ["build", ns02Dir, "--emit", "header", "--trap-mode", "return", "-o", join(ns02Out, "ns02_trap.h")]);
  for (const kind of ["py", "cpp", "cs"]) {
    const ext = kind === "py" ? "py" : kind === "cpp" ? "hpp" : "cs";
    execute(compiler, ["build", ns02Dir, "--emit", `bindings-${kind}`, "-o", join(ns02Out, `ns02.${ext}`)]);
    execute(compiler, ["build", ns02Dir, "--emit", `bindings-${kind}`, "--trap-mode", "return", "-o", join(ns02Out, `ns02_trap.${ext}`)]);
  }
  rejected(["build", ns02Dir, "--target", "wasm32", "-o", join(ns02Out, "ns02.wasm")], "E1008", 1);
  rejected(["build", ns02Dir, "--target", "wasm32", "--emit", "bindings-js", "-o", join(ns02Out, "ns02.mjs")], "E1008", 1);

  if (supportsTrapReturn) {
    // Misaligned non-NULL Maybe<ref Filter> pointer from C traps cleanly (status == 1 in --trap-mode return).
    const ns02AlignC = join(ns02Dir, "ns02_align.c");
    writeFileSync(ns02AlignC, [
      "#undef NDEBUG",
      "#include <assert.h>",
      "#include <stdint.h>",
      '#include "ns02_trap.h"',
      "int main(void) {",
      "  uint64_t raw[4] = {0};",
      "  const tz_record_4Main_6Filter *misaligned = (const tz_record_4Main_6Filter *)((const char *)raw + 1);",
      "  tsuzuri_trap_info trap = {0, 0}; int64_t out = 0;",
      "  assert(tsuzuri_try_consume_filtered(&trap, &out, 0, misaligned) == 1);",
      "  assert(tsuzuri_try_consume_filtered(&trap, &out, 0, 0) == 0 && out == -1);",
      "  return 0;",
      "}",
      "",
    ].join("\n"));
    const ns02AlignBin = join(ns02Out, `ns02_align${exeExt}`);
    execute(clang, [...winTargetArgs, "-std=c11", "-O2", "-I", ns02Out, ns02AlignC, ...linkLibraryArgs(ns02TrapLib, ns02Out), "-o", ns02AlignBin]);
    execute(ns02AlignBin, []);
  }

  if (pythonVersion) {
    const ns02PyTest = join(ns02Dir, "test_ns02.py");
    writeFileSync(ns02PyTest, [
      "import sys",
      `sys.path.insert(0, ${JSON.stringify(ns02Out)})`,
      supportsTrapReturn ? "import ns02, ns02_trap" : "import ns02",
      supportsTrapReturn ? "for mod, is_trap in ((ns02, False), (ns02_trap, True)):" : "for mod, is_trap in ((ns02, False),):",
      "    lib = mod.load()",
      "    assert lib.make_if_positive(0) is None",
      "    h = lib.make_if_positive(40)",
      "    assert h is not None",
      "    assert lib.peek_or(None, 99) == 99",
      "    assert lib.peek_or(h, 99) == 40",
      "    assert lib.consume_filtered(None, None) == -1",
      "    assert lib.consume_filtered(None, mod.tz_record_4Main_6Filter(10, 5)) == 1",
      "    assert lib.consume_filtered(h, mod.tz_record_4Main_6Filter(10, 5)) == 42",
      "    try:",
      "        lib.peek_or(0, 1)",
      "        assert False",
      "    except TypeError:",
      "        pass",
      "    if is_trap:",
      "        try:",
      "            lib.consume_filtered(None, mod.tz_record_4Main_6Filter(10, 0))",
      "            assert False",
      "        except mod.TsuzuriTrap:",
      "            pass",
      "",
    ].join("\n"));
    execute(python, [ns02PyTest]);
  }

  if (clangxxVersion) {
    const ns02CppTest = join(ns02Dir, "test_ns02.cpp");
    writeFileSync(ns02CppTest, [
      "#undef NDEBUG",
      "#include <cassert>",
      "#include <stdexcept>",
      "#ifdef TRAP_MODE",
      '#include "ns02_trap.hpp"',
      "namespace api = tsuzuri::ns02_trap;",
      "#else",
      '#include "ns02.hpp"',
      "namespace api = tsuzuri::ns02;",
      "#endif",
      "int main() {",
      "  assert(!api::make_if_positive(0).has_value());",
      "  auto h = api::make_if_positive(40);",
      "  assert(h.has_value());",
      "  assert(api::peek_or(std::nullopt, 99) == 99);",
      "  assert(api::peek_or(h, 99) == 40);",
      "  assert(api::consume_filtered(std::nullopt, std::nullopt) == -1);",
      "  tz_record_4Main_6Filter f{10, 5};",
      "  assert(api::consume_filtered(std::nullopt, f) == 1);",
      "  assert(api::consume_filtered(h, f) == 42);",
      "  bool rejected_null_some = false;",
      "  try { (void)api::peek_or(std::optional<tz_handle_4Main_4Item>(nullptr), 0); } catch (const std::invalid_argument &) { rejected_null_some = true; }",
      "  assert(rejected_null_some);",
      "#ifdef TRAP_MODE",
      "  bool caught_trap = false;",
      "  tz_record_4Main_6Filter bad{10, 0};",
      "  try { (void)api::consume_filtered(std::nullopt, bad); } catch (const api::trap_error &) { caught_trap = true; }",
      "  assert(caught_trap);",
      "#else",
      "  tsuzuri_allocation_stats stats{};",
      "  tsuzuri_alloc_stats(&stats);",
      "  assert(stats.live_bytes == 0);",
      "#endif",
      "  return 0;",
      "}",
      "",
    ].join("\n"));
    const ns02CppPlain = join(ns02Out, `ns02_cpp_plain${exeExt}`);
    execute(clangxx, [...winTargetArgs, "-std=c++20", "-Wall", "-Wextra", "-Werror", "-O2", ns02CppTest, "-I", ns02Out, ...linkLibraryArgs(ns02Lib, ns02Out), "-o", ns02CppPlain]);
    execute(ns02CppPlain, []);
    if (supportsTrapReturn) {
      const ns02CppTrap = join(ns02Out, `ns02_cpp_trap${exeExt}`);
      execute(clangxx, [...winTargetArgs, "-std=c++20", "-Wall", "-Wextra", "-Werror", "-O2", "-DTRAP_MODE", ns02CppTest, "-I", ns02Out, ...linkLibraryArgs(ns02TrapLib, ns02Out), "-o", ns02CppTrap]);
      execute(ns02CppTrap, []);
    }
  }

  if (major >= 8) {
    const ns02CsProj = join(ns02Dir, "cs");
    mkdirSync(ns02CsProj, { recursive: true });
    copyFileSync(join(ns02Out, "ns02.cs"), join(ns02CsProj, "ns02.cs"));
    copyFileSync(join(ns02Out, "ns02_trap.cs"), join(ns02CsProj, "ns02_trap.cs"));
    writeFileSync(join(ns02CsProj, "ns02.csproj"), `<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net${major}.0</TargetFramework>
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
    <Nullable>enable</Nullable>
    <ImplicitUsings>disable</ImplicitUsings>
    <TreatWarningsAsErrors>true</TreatWarningsAsErrors>
  </PropertyGroup>
</Project>
`);
    writeFileSync(join(ns02CsProj, "Program.cs"), [
      "using System;",
      "using System.Runtime.InteropServices;",
      "using Tsuzuri.Bindings;",
      "internal static class Program {",
      "  private static void Check(bool ok, string msg) { if (!ok) throw new InvalidOperationException(msg); }",
      "  public static void Main(string[] args) {",
      "    NativeLibrary.SetDllImportResolver(typeof(Ns02).Assembly, (name, _, _) => name switch {",
      "      Ns02.LibraryName => NativeLibrary.Load(args[0]),",
      "      Ns02Trap.LibraryName when args.Length > 1 => NativeLibrary.Load(args[1]),",
      "      _ => IntPtr.Zero,",
      "    });",
      "    Check(Ns02.make_if_positive(0) is null, \"None return\");",
      "    var h = Ns02.make_if_positive(40);",
      "    Check(h is not null, \"Some return\");",
      "    Check(Ns02.peek_or(null, 99) == 99, \"None borrow\");",
      "    Check(Ns02.peek_or(h, 99) == 40, \"Some borrow\");",
      "    Check(Ns02.consume_filtered(null, null) == -1, \"None owned + None record\");",
      "    Ns02.tz_record_4Main_6Filter? f = new Ns02.tz_record_4Main_6Filter { min_id = 10, divisor = 5 };",
      "    Check(Ns02.consume_filtered(null, in f) == 1, \"Some record\");",
      "    Check(Ns02.consume_filtered(h, in f) == 42, \"Some owned + Some record\");",
      "    bool badSome = false;",
      "    try { Ns02.peek_or(new Ns02.tz_handle_4Main_4Item(0), 1); } catch (ArgumentException) { badSome = true; }",
      "    Check(badSome, \"Some(0) rejected\");",
      "    if (args.Length > 1) {",
      "      var ht = Ns02Trap.make_if_positive(40);",
      "      Check(ht is not null, \"trap mode Some return\");",
      "      Ns02Trap.tz_record_4Main_6Filter? ft = new Ns02Trap.tz_record_4Main_6Filter { min_id = 10, divisor = 5 };",
      "      Check(Ns02Trap.consume_filtered(ht, in ft) == 42, \"trap mode Some owned + record\");",
      "      bool trapped = false;",
      "      Ns02Trap.tz_record_4Main_6Filter? bad = new Ns02Trap.tz_record_4Main_6Filter { min_id = 10, divisor = 0 };",
      "      try { Ns02Trap.consume_filtered(null, in bad); } catch (Ns02Trap.TsuzuriTrapException) { trapped = true; }",
      "      Check(trapped, \"trap caught\");",
      "    }",
      "  }",
      "}",
      "",
    ].join("\n"));
    const ns02CsOut = join(ns02CsProj, "out");
    const environment = { ...process.env, DOTNET_CLI_TELEMETRY_OPTOUT: "1", DOTNET_NOLOGO: "1", DOTNET_SKIP_FIRST_TIME_EXPERIENCE: "1" };
    delete environment.Platform;
    execute("dotnet", ["build", "-c", "Release", "-o", ns02CsOut, "-nologo", "-v", "q"], { cwd: ns02CsProj, env: environment });
    execute("dotnet", [join(ns02CsOut, "ns02.dll"), ns02Lib, ...(supportsTrapReturn ? [ns02TrapLib] : [])], { env: environment });
  }
  console.log("host bindings: NS02 nullable exports and host bindings passed");

  // NC12: an export takes shared arrays of the 8-bit to 64-bit integers, f32 and f64 on native targets; C, Python, C++ and C# pass them
  // without a conversion of the element type. The expected values come from JavaScript, not from Tsuzuri.
  const nc12Dir = join(root, "nc12");
  const nc12Out = join(nc12Dir, "out");
  mkdirSync(nc12Out, { recursive: true });
  writeFileSync(join(nc12Dir, "Main.tz"), [
    "export def sum_f32 :: ref [f32] -> f32",
    "fn sum_f32 xs = Array.fold (\\acc x -> acc + x) 0.0f32 xs",
    "export def weigh :: ref [i8] -> ref [i16] -> ref [i32] -> ref [i16u] -> ref [i32u] -> ref [i64u] -> i64",
    "fn weigh a b c d e f =",
    "    let sa = Array.fold (\\acc x -> acc + (x as i64)) 0 a",
    "    let sb = Array.fold (\\acc x -> acc + (x as i64)) 0 b",
    "    let sc = Array.fold (\\acc x -> acc + (x as i64)) 0 c",
    "    let sd = Array.fold (\\acc x -> acc + (x as i64)) 0 d",
    "    let se = Array.fold (\\acc x -> acc + (x as i64)) 0 e",
    "    let sf = Array.fold (\\acc x -> acc + ((x / 1152921504606846976i64u) as i64)) 0 f",
    "    sa + 10 * sb + 100 * sc + sd + se + sf",
    "export def doubled :: ref [f32] -> [f64]",
    "fn doubled xs = Array.map (\\x -> (x as f64) * 2.0) xs",
    "",
  ].join("\n"));
  const nc12Lists = {
    a: [-128n, 127n, 5n],
    b: [-32768n, 300n],
    c: [-2147483648n, 7n],
    d: [65535n, 1n],
    e: [4294967295n, 2n],
    f: [18446744073709551615n, 9223372036854775808n],
  };
  const nc12Sum = (items) => items.reduce((left, right) => left + right, 0n);
  const nc12Weight = nc12Sum(nc12Lists.a) + 10n * nc12Sum(nc12Lists.b) + 100n * nc12Sum(nc12Lists.c) + nc12Sum(nc12Lists.d)
    + nc12Sum(nc12Lists.e) + nc12Sum(nc12Lists.f.map((item) => item >> 60n));
  // 1.5 + 2.25 - 0.75 is exact in binary32.
  const nc12Floats = [1.5, 2.25, -0.75];
  const nc12Lib = join(nc12Out, `${libPrefix}nc12.${extension}`);
  execute(compiler, ["build", nc12Dir, "--emit", "shared", "--allocator", "counting", "-O2", "-o", nc12Lib]);
  execute(compiler, ["build", nc12Dir, "--emit", "header", "--allocator", "counting", "-o", join(nc12Out, "nc12.h")]);
  for (const kind of ["py", "cpp", "cs"]) {
    const ext = kind === "py" ? "py" : kind === "cpp" ? "hpp" : "cs";
    execute(compiler, ["build", nc12Dir, "--emit", `bindings-${kind}`, "-o", join(nc12Out, `nc12.${ext}`)]);
  }
  rejected(["build", nc12Dir, "--target", "wasm32", "-o", join(nc12Out, "nc12.wasm")], "E1008", 1);
  rejected(["build", nc12Dir, "--target", "wasm32", "--emit", "bindings-js", "-o", join(nc12Out, "nc12.mjs")], "E1008", 1);
  const nc12C = (items, suffix = "") => items.map((item) => `${item}${suffix}`).join(", ");
  // INT32_MIN and INT8_MIN have no literal of their own type in C and C++.
  const nc12Signed = (items, type) => items.map((item) => `(${type})(${item}LL)`).join(", ");

  const nc12HostC = join(nc12Dir, "nc12_host.c");
  writeFileSync(nc12HostC, [
    "#undef NDEBUG",
    "#include <assert.h>",
    "#include <stdint.h>",
    '#include "nc12.h"',
    "int main(void) {",
    `  const float floats[] = { ${nc12C(nc12Floats, "f")} };`,
    "  assert(tz_sum_f32(floats, 3) == 3.0f);",
    "  assert(tz_sum_f32(0, 0) == 0.0f);",
    `  const int8_t a[] = { ${nc12Signed(nc12Lists.a, "int8_t")} };`,
    `  const int16_t b[] = { ${nc12Signed(nc12Lists.b, "int16_t")} };`,
    `  const int32_t c[] = { ${nc12Signed(nc12Lists.c, "int32_t")} };`,
    `  const uint16_t d[] = { ${nc12C(nc12Lists.d, "u")} };`,
    `  const uint32_t e[] = { ${nc12C(nc12Lists.e, "u")} };`,
    `  const uint64_t f[] = { ${nc12C(nc12Lists.f, "ull")} };`,
    `  assert(tz_weigh(a, 3, b, 2, c, 2, d, 2, e, 2, f, 2) == ${nc12Weight}LL);`,
    "  tsuzuri_f64_buffer out = { 0, 0 };",
    "  tz_doubled(&out, floats, 3);",
    "  assert(out.len == 3 && out.ptr[0] == 3.0 && out.ptr[1] == 4.5 && out.ptr[2] == -1.5);",
    "  tsuzuri_free(out.ptr);",
    "  return 0;",
    "}",
    "",
  ].join("\n"));
  const nc12HostBin = join(nc12Out, `nc12_host${exeExt}`);
  execute(clang, [...winTargetArgs, "-std=c11", "-Wall", "-Wextra", "-Werror", "-O2", "-I", nc12Out, nc12HostC, ...linkLibraryArgs(nc12Lib, nc12Out), "-o", nc12HostBin]);
  execute(nc12HostBin, [], isWindows ? { env: { ...process.env, PATH: `${nc12Out};${process.env.PATH}` } } : {});

  if (pythonVersion) {
    const nc12PyTest = join(nc12Dir, "test_nc12.py");
    writeFileSync(nc12PyTest, [
      "import array, sys",
      `sys.path.insert(0, ${JSON.stringify(nc12Out)})`,
      "import nc12",
      "lib = nc12.load()",
      `floats = [${nc12Floats.join(", ")}]`,
      "assert lib.sum_f32(floats) == 3.0",
      "assert lib.sum_f32([]) == 0.0",
      // A buffer of binary32 items passes as it is; one of binary64 items is not converted.
      "assert lib.sum_f32(array.array('f', floats)) == 3.0",
      "try:",
      "    lib.sum_f32(array.array('d', floats))",
      "    assert False",
      "except TypeError:",
      "    pass",
      `lists = [${Object.values(nc12Lists).map((items) => `[${items.join(", ")}]`).join(", ")}]`,
      `assert lib.weigh(*lists) == ${nc12Weight}`,
      "typed = [array.array(code, items) for code, items in zip('bhiHIQ', lists)]",
      `assert lib.weigh(*typed) == ${nc12Weight}`,
      // An element outside the range of the element type is an error, not a wrapped value.
      "for index, value in ((0, 128), (1, -32769), (2, 2147483648), (3, -1), (4, 4294967296), (5, 18446744073709551616)):",
      "    bad = [list(items) for items in lists]",
      "    bad[index][0] = value",
      "    try:",
      "        lib.weigh(*bad)",
      "        assert False, index",
      "    except OverflowError:",
      "        pass",
      "assert list(lib.doubled(floats)) == [3.0, 4.5, -1.5]",
      "",
    ].join("\n"));
    execute(python, [nc12PyTest]);
  }

  if (clangxxVersion) {
    const nc12CppTest = join(nc12Dir, "test_nc12.cpp");
    writeFileSync(nc12CppTest, [
      "#undef NDEBUG",
      "#include <array>",
      "#include <cassert>",
      "#include <cstdint>",
      "#include <vector>",
      '#include "nc12.hpp"',
      "namespace api = tsuzuri::nc12;",
      "int main() {",
      `  const std::array<float, 3> floats{${nc12C(nc12Floats, "f")}};`,
      "  assert(api::sum_f32(floats) == 3.0f);",
      "  assert(api::sum_f32({}) == 0.0f);",
      `  const std::vector<std::int8_t> a{${nc12Signed(nc12Lists.a, "std::int8_t")}};`,
      `  const std::vector<std::int16_t> b{${nc12Signed(nc12Lists.b, "std::int16_t")}};`,
      `  const std::vector<std::int32_t> c{${nc12Signed(nc12Lists.c, "std::int32_t")}};`,
      `  const std::vector<std::uint16_t> d{${nc12C(nc12Lists.d, "u")}};`,
      `  const std::vector<std::uint32_t> e{${nc12C(nc12Lists.e, "u")}};`,
      `  const std::vector<std::uint64_t> f{${nc12C(nc12Lists.f, "ull")}};`,
      `  assert(api::weigh(a, b, c, d, e, f) == ${nc12Weight}LL);`,
      "  {",
      "    auto result = api::doubled(floats);",
      "    auto values = result.span();",
      "    assert(values.size() == 3 && values[0] == 3.0 && values[1] == 4.5 && values[2] == -1.5);",
      "  }",
      "  tsuzuri_allocation_stats stats{};",
      "  tsuzuri_alloc_stats(&stats);",
      "  assert(stats.live_bytes == 0);",
      "  return 0;",
      "}",
      "",
    ].join("\n"));
    const nc12CppBin = join(nc12Out, `nc12_cpp${exeExt}`);
    execute(clangxx, [...winTargetArgs, "-std=c++20", "-Wall", "-Wextra", "-Werror", "-O2", nc12CppTest, "-I", nc12Out, ...linkLibraryArgs(nc12Lib, nc12Out), "-o", nc12CppBin]);
    execute(nc12CppBin, [], isWindows ? { env: { ...process.env, PATH: `${nc12Out};${process.env.PATH}` } } : {});
  }

  if (major >= 8) {
    const nc12CsProj = join(nc12Dir, "cs");
    mkdirSync(nc12CsProj, { recursive: true });
    copyFileSync(join(nc12Out, "nc12.cs"), join(nc12CsProj, "nc12.cs"));
    writeFileSync(join(nc12CsProj, "nc12.csproj"), `<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net${major}.0</TargetFramework>
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
    <Nullable>enable</Nullable>
    <ImplicitUsings>disable</ImplicitUsings>
    <TreatWarningsAsErrors>true</TreatWarningsAsErrors>
  </PropertyGroup>
</Project>
`);
    writeFileSync(join(nc12CsProj, "Program.cs"), [
      "using System;",
      "using System.Runtime.InteropServices;",
      "using Tsuzuri.Bindings;",
      "internal static class Program {",
      "  private static void Check(bool ok, string msg) { if (!ok) throw new InvalidOperationException(msg); }",
      "  public static void Main(string[] args) {",
      "    NativeLibrary.SetDllImportResolver(typeof(Nc12).Assembly, (name, _, _) => name == Nc12.LibraryName ? NativeLibrary.Load(args[0]) : IntPtr.Zero);",
      `    float[] floats = { ${nc12C(nc12Floats, "f")} };`,
      "    Check(Nc12.sum_f32(floats) == 3.0f, \"f32 array\");",
      "    Check(Nc12.sum_f32(ReadOnlySpan<float>.Empty) == 0.0f, \"empty f32 array\");",
      `    sbyte[] a = { ${nc12C(nc12Lists.a)} };`,
      `    short[] b = { ${nc12C(nc12Lists.b)} };`,
      `    int[] c = { ${nc12C(nc12Lists.c)} };`,
      `    ushort[] d = { ${nc12C(nc12Lists.d)} };`,
      `    uint[] e = { ${nc12C(nc12Lists.e, "u")} };`,
      `    ulong[] f = { ${nc12C(nc12Lists.f, "ul")} };`,
      `    Check(Nc12.weigh(a, b, c, d, e, f) == ${nc12Weight}L, "integer arrays");`,
      "    using (var result = Nc12.doubled(floats)) {",
      "      var values = result.Span;",
      "      Check(values.Length == 3 && values[0] == 3.0 && values[1] == 4.5 && values[2] == -1.5, \"f64 result\");",
      "    }",
      "  }",
      "}",
      "",
    ].join("\n"));
    const nc12CsOut = join(nc12CsProj, "out");
    const environment = { ...process.env, DOTNET_CLI_TELEMETRY_OPTOUT: "1", DOTNET_NOLOGO: "1", DOTNET_SKIP_FIRST_TIME_EXPERIENCE: "1" };
    delete environment.Platform;
    execute("dotnet", ["build", "-c", "Release", "-o", nc12CsOut, "-nologo", "-v", "q"], { cwd: nc12CsProj, env: environment });
    execute("dotnet", [join(nc12CsOut, "nc12.dll"), nc12Lib], { env: environment });
  }
  console.log("host bindings: NC12 numeric export buffers and host bindings passed");

  // NC14: zero-copy strided `ref Tensor.View<T>` inputs and owned `Tensor<T>` results across C, Python
  // `memoryview` (NumPy-free, read-only, negative-stride), NumPy (`__array_interface__`), and DLPack
  // (`__dlpack__` / `__dlpack_device__` / `from_dlpack`), with C ABI boundary checks and zero-leak verification.
  const nc14Dir = join(root, "nc14");
  const nc14Out = join(nc14Dir, "out");
  mkdirSync(nc14Out, { recursive: true });
  const nc14PtrC = join(nc14Dir, "nc14_ptr.c");
  const nc14PtrObj = join(nc14Dir, `nc14_ptr.${objExt}`);
  writeFileSync(nc14PtrC, [
    "#include <stdint.h>",
    "int64_t nc14_slice_addr(const double *ptr, int64_t len) { (void)len; return (int64_t)(uintptr_t)ptr; }",
    "",
  ].join("\n"));
  execute(clang, [...winTargetArgs, "-c", ...picFlags, "-O2", nc14PtrC, "-o", nc14PtrObj]);
  writeFileSync(join(nc14Dir, "Main.tz"), [
    'extern "nc14_slice_addr" def slice_addr :: ref [f64] -> i64',
    "export def element0_addr :: ref Tensor.View<f64> -> i64",
    "fn element0_addr v =",
    "    if Tensor.count v == 0 then 0",
    "    else slice_addr (Tensor.data v) + (Tensor.offset v) * 8",
    "export def scale_add :: ref Tensor.View<f64> -> ref Tensor.View<f64> -> f64 -> Tensor<f64>",
    "fn scale_add a b scale =",
    "    match Tensor.map2 (\\x y -> x * scale + y) a b with",
    "    | Ok out -> out",
    "    | Error _ ->",
    "        assert false",
    "        Tensor.zeros [0]",
    "export def sum_f32_3d :: ref Tensor.View<f32> -> f32",
    "fn sum_f32_3d v = Tensor.fold (\\acc x -> acc + x) 0.0f32 v",
    "export def sum_i16 :: ref Tensor.View<i16> -> i64",
    "fn sum_i16 v = Tensor.fold (\\acc x -> acc + (x as i64)) 0 v",
    "export def mask_not :: ref Tensor.View<bool> -> Tensor<bool>",
    "fn mask_not v = Tensor.map (\\b -> !b) v",
    "export def conj_c64 :: ref Tensor.View<Complex<f64>> -> Tensor<Complex<f64>>",
    "fn conj_c64 v = Tensor.map (\\z -> Complex.of z.re (0.0 - z.im)) v",
    "",
  ].join("\n"));
  const nc14Lib = join(nc14Out, `${libPrefix}nc14.${extension}`);
  execute(compiler, ["build", nc14Dir, "--emit", "shared", "--allocator", "counting", "-O2", "--link", nc14PtrObj, "-o", nc14Lib]);
  execute(compiler, ["build", nc14Dir, "--emit", "header", "--allocator", "counting", "-o", join(nc14Out, "nc14.h")]);
  execute(compiler, ["build", nc14Dir, "--emit", "bindings-py", "-o", join(nc14Out, "nc14.py")]);
  const nc14TrapLib = join(nc14Out, `${libPrefix}nc14_trap.${extension}`);
  if (supportsTrapReturn) {
    execute(compiler, ["build", nc14Dir, "--emit", "shared", "--trap-mode", "return", "-O2", "--link", nc14PtrObj, "-o", nc14TrapLib]);
    execute(compiler, ["build", nc14Dir, "--emit", "header", "--trap-mode", "return", "-o", join(nc14Out, "nc14_trap.h")]);
    execute(compiler, ["build", nc14Dir, "--emit", "bindings-py", "--trap-mode", "return", "-o", join(nc14Out, "nc14_trap.py")]);
  }
  rejected(["build", nc14Dir, "--target", "wasm32", "-o", join(nc14Out, "nc14.wasm")], "E1008", 1);
  rejected(["build", nc14Dir, "--target", "wasm32", "--emit", "bindings-js", "-o", join(nc14Out, "nc14.mjs")], "E1008", 1);
  rejected(["build", nc14Dir, "--emit", "bindings-cs", "-o", join(nc14Out, "nc14.cs")], "E1008", 1);
  rejected(["build", nc14Dir, "--emit", "bindings-cpp", "-o", join(nc14Out, "nc14.hpp")], "E1008", 1);
  rejected(["build", nc14Dir, "--emit", "bindings-swift", "-o", join(nc14Out, "nc14.swift")], "E1008", 1);

  const nc14HostC = join(nc14Dir, "nc14_host.c");
  writeFileSync(nc14HostC, [
    "#undef NDEBUG",
    "#include <assert.h>",
    "#include <limits.h>",
    "#include <stdint.h>",
    supportsTrapReturn ? '#include "nc14_trap.h"' : '#include "nc14.h"',
    "int main(void) {",
    "  const double buf_a[6] = { 1.0, 2.0, 3.0, 4.0, 5.0, 6.0 };",
    "  const double buf_b[6] = { 10.0, 20.0, 30.0, 40.0, 50.0, 60.0 };",
    "  const int64_t shape[2] = { 2, 3 };",
    "  const int64_t strides_c[2] = { 3, 1 };",
    "  const int64_t strides_rev[2] = { -3, -1 };",
    "  tsuzuri_tensor_view_f64 va = { buf_a, 6, 0, 2, shape, strides_c };",
    "  tsuzuri_tensor_view_f64 vb = { buf_b, 6, 5, 2, shape, strides_rev };",
    "  tsuzuri_tensor_buffer_f64 out = { 0, 0, 0, 0 };",
    supportsTrapReturn
      ? "  tsuzuri_trap_info trap = { 0, 0 };\n  assert(tsuzuri_try_scale_add(&trap, &out, &va, &vb, 2.0) == 0);"
      : "  tz_scale_add(&out, &va, &vb, 2.0);",
    "  assert(out.rank == 2 && out.shape[0] == 2 && out.shape[1] == 3 && out.data_len == 6);",
    "  assert(out.data[0] == 62.0 && out.data[1] == 54.0 && out.data[5] == 22.0);",
    "  tsuzuri_free_tensor_f64(&out);",
    "  tsuzuri_free_tensor_f64(&out);",
    ...(supportsTrapReturn
      ? [
          "  int64_t dummy = 0;",
          "  tsuzuri_tensor_view_f64 bad_rank = { buf_a, 6, 0, -1, shape, strides_c };",
          "  assert(tsuzuri_try_element0_addr(&trap, &dummy, &bad_rank) == 1);",
          "  tsuzuri_tensor_view_f64 bad_off = { buf_a, 6, 6, 2, shape, strides_c };",
          "  assert(tsuzuri_try_element0_addr(&trap, &dummy, &bad_off) == 1);",
          "  tsuzuri_tensor_view_f64 bad_neg = { buf_a, 6, 0, 2, shape, strides_rev };",
          "  assert(tsuzuri_try_element0_addr(&trap, &dummy, &bad_neg) == 1);",
          "  tsuzuri_tensor_view_f64 bad_align = { (const double *)((const char *)buf_a + 1), 5, 0, 1, shape, &strides_c[1] };",
          "  assert(tsuzuri_try_element0_addr(&trap, &dummy, &bad_align) == 1);",
          "  const int64_t huge_stride[2] = { INT64_MAX, 1 };",
          "  tsuzuri_tensor_view_f64 bad_ovf = { buf_a, 6, 0, 2, shape, huge_stride };",
          "  assert(tsuzuri_try_element0_addr(&trap, &dummy, &bad_ovf) == 1);",
          "  const uint8_t bad_bool_bytes[2] = { 1, 2 };",
          "  const int64_t shape1[1] = { 2 };",
          "  const int64_t stride1[1] = { 1 };",
          "  tsuzuri_tensor_view_bool bad_bool = { bad_bool_bytes, 2, 0, 1, shape1, stride1 };",
          "  tsuzuri_tensor_buffer_bool bool_out = { 0, 0, 0, 0 };",
          "  assert(tsuzuri_try_mask_not(&trap, &bool_out, &bad_bool) == 1);",
        ]
      : [
          "  tsuzuri_allocation_stats stats = { 0, 0, 0 };",
          "  tsuzuri_alloc_stats(&stats);",
          "  assert(stats.live_bytes == 0);",
        ]),
    "  return 0;",
    "}",
    "",
  ].join("\n"));
  const nc14HostBin = join(nc14Out, `nc14_host${exeExt}`);
  const nc14TargetLib = supportsTrapReturn ? nc14TrapLib : nc14Lib;
  execute(clang, [...winTargetArgs, "-std=c11", "-Wall", "-Wextra", "-Werror", "-O2", "-I", nc14Out, nc14HostC, ...linkLibraryArgs(nc14TargetLib, nc14Out), "-o", nc14HostBin]);
  execute(nc14HostBin, [], isWindows ? { env: { ...process.env, PATH: `${nc14Out};${process.env.PATH}` } } : {});

  if (pythonVersion) {
    const nc14PyTest = join(nc14Dir, "test_nc14.py");
    writeFileSync(nc14PyTest, [
      "import array, ctypes, gc, struct, sys",
      `sys.path.insert(0, ${JSON.stringify(nc14Out)})`,
      `lib_path = ${JSON.stringify(nc14Lib)}`,
      `trap_lib_path = ${JSON.stringify(supportsTrapReturn ? nc14TrapLib : "")}`,
      "",
      "class _AllocStats(ctypes.Structure):",
      "    _fields_ = [('allocations', ctypes.c_uint64), ('frees', ctypes.c_uint64), ('live_bytes', ctypes.c_uint64)]",
      "",
      "def live_bytes(cdll):",
      "    fn = cdll.tsuzuri_alloc_stats",
      "    fn.argtypes = (ctypes.POINTER(_AllocStats),)",
      "    fn.restype = None",
      "    st = _AllocStats()",
      "    fn(ctypes.byref(st))",
      "    return st.live_bytes",
      "",
      "# --- Part 1: NumPy-free mode (pure ctypes + memoryview, read-only & negative-stride) ---",
      "saved_np = sys.modules.get('numpy', ...)",
      "sys.modules['numpy'] = None",
      "try:",
      "    import nc14",
      "    lib = nc14.load(lib_path)",
      "    raw_a = array.array('d', [1.0, 2.0, 3.0, 4.0, 5.0, 6.0])",
      "    mv_a = memoryview(raw_a).cast('B').cast('d', shape=(2, 3))",
      "    assert lib.element0_addr(mv_a) == raw_a.buffer_info()[0]",
      "    # Read-only bytes buffer: ctypes.from_buffer would raise TypeError, PyObject_GetBuffer succeeds zero-copy!",
      "    ro_bytes = struct.pack('<6d', 10.0, 20.0, 30.0, 40.0, 50.0, 60.0)",
      "    ro_ptr = ctypes.cast(ctypes.c_char_p(ro_bytes), ctypes.c_void_p).value",
      "    mv_ro = memoryview(ro_bytes).cast('d', shape=(2, 3))",
      "    assert mv_ro.readonly",
      "    assert lib.element0_addr(mv_ro) == ro_ptr",
      "    mv_rev = mv_ro[::-1]",
      "    assert mv_rev.strides[0] < 0 and mv_rev.readonly",
      "    assert lib.element0_addr(mv_rev) == ro_ptr + 3 * 8",
      "    tb = lib.scale_add(mv_a, mv_rev, 2.0)",
      "    assert isinstance(tb, nc14.TensorBuffer) and tb.shape == (2, 3)",
      "    mv_out = tb.memoryview()",
      "    assert mv_out.tolist() == [[42.0, 54.0, 66.0], [18.0, 30.0, 42.0]]",
      "    # mv_out keeps TensorBuffer alive even after dropping local `tb`.",
      "    del tb; gc.collect()",
      "    assert mv_out[0, 2] == 66.0",
      "    del mv_out; gc.collect()",
      "    # Dtype mismatch on memoryview raises TypeError (no implicit conversion).",
      "    for bad_mv in (memoryview(array.array('f', [1.0, 2.0])), memoryview(b'\\x00' * 16).cast('B')):",
      "        try:",
      "            lib.element0_addr(bad_mv)",
      "            assert False, 'expected TypeError'",
      "        except TypeError:",
      "            pass",
      "finally:",
      "    if saved_np is ...:",
      "        sys.modules.pop('numpy', None)",
      "    else:",
      "        sys.modules['numpy'] = saved_np",
      "",
      "# --- Part 2: NumPy (__array_interface__) + DLPack (__dlpack__ / from_dlpack) zero-copy ---",
      "try:",
      "    import numpy as np",
      "except ImportError:",
      "    np = None",
      "",
      "if np is not None:",
      "    import nc14",
      "    lib = nc14.load(lib_path)",
      "    # 0D, 1D, 2D, 3D, transposed, negative-stride, sliced, and writeable=False zero-copy checks",
      "    s0 = np.array(7.5, dtype=np.float64)",
      "    assert lib.element0_addr(s0) == s0.__array_interface__['data'][0]",
      "    out0 = lib.scale_add(s0, np.array(2.5, dtype=np.float64), 2.0)",
      "    assert out0.shape == () and float(out0) == 17.5",
      "    assert out0.__array_interface__['data'][0] == out0.base.data_ptr",
      "    del out0",
      "",
      "    base2d = np.arange(1, 13, dtype=np.float64).reshape(3, 4)",
      "    views = [",
      "        base2d,",
      "        base2d.T,",
      "        base2d[::-1],",
      "        base2d[:, ::-1],",
      "        base2d[::-2, 1::2],",
      "    ]",
      "    ro2d = base2d.copy()",
      "    ro2d.flags.writeable = False",
      "    views.append(ro2d)",
      "    views.append(ro2d[::-1, ::-1])",
      "    for v in views:",
      "        assert lib.element0_addr(v) == v.__array_interface__['data'][0], f'copied on {v.shape}/{v.strides}'",
      "        partner = np.ones(v.shape, dtype=np.float64)[::-1]",
      "        res = lib.scale_add(v, partner, 3.0)",
      "        assert isinstance(res, np.ndarray)",
      "        assert res.__array_interface__['data'][0] == res.base.data_ptr",
      "        assert np.array_equal(res, v * 3.0 + partner)",
      "        del res",
      "",
      "    # 3D f32, i16, bool, and Complex<f64> views",
      "    t3d = np.arange(24, dtype=np.float32).reshape(2, 3, 4).transpose(2, 0, 1)[::-1]",
      "    assert lib.sum_f32_3d(t3d) == float(t3d.sum())",
      "    i16_arr = np.array([[-300, 1000], [42, -7]], dtype=np.int16)[:, ::-1]",
      "    assert lib.sum_i16(i16_arr) == int(i16_arr.sum())",
      "    b_arr = np.array([[True, False, True], [False, False, True]], dtype=np.bool_)[::-1]",
      "    b_out = lib.mask_not(b_arr)",
      "    assert np.array_equal(b_out, ~b_arr)",
      "    c_arr = np.array([1.5 + 2.0j, -3.25 + 0.5j, 0.0 - 4.0j], dtype=np.complex128)[::-1]",
      "    c_out = lib.conj_c64(c_arr)",
      "    assert np.array_equal(c_out, np.conj(c_arr))",
      "    del b_out, c_out",
      "",
      "    # Phase 2 DLPack: export TensorBuffer -> np.from_dlpack zero-copy",
      "    owned_np = lib.scale_add(base2d, base2d, 1.0)",
      "    tb_owner = owned_np.base",
      "    assert tb_owner.__dlpack_device__() == (1, 0)",
      "    dl_imported = np.from_dlpack(tb_owner)",
      "    assert dl_imported.__array_interface__['data'][0] == tb_owner.data_ptr",
      "    assert np.array_equal(dl_imported, base2d * 2.0)",
      "    try:",
      "        tb_owner.__dlpack__(dl_device=(2, 0))",
      "        assert False",
      "    except BufferError:",
      "        pass",
      "    del dl_imported, owned_np, tb_owner",
      "",
      "    # Phase 2 DLPack: import DLPack-only producer, negative-stride DLPack, and raw capsule via from_dlpack",
      "    class OnlyDLPack:",
      "        def __init__(self, arr): self._arr = arr",
      "        def __dlpack__(self, **kw): return self._arr.__dlpack__(**kw)",
      "        def __dlpack_device__(self): return self._arr.__dlpack_device__()",
      "",
      "    rev_src = base2d[::-1, ::2]",
      "    assert lib.element0_addr(OnlyDLPack(rev_src)) == rev_src.__array_interface__['data'][0]",
      "    dl_res = lib.scale_add(OnlyDLPack(rev_src), rev_src, 2.0)",
      "    assert np.array_equal(dl_res, rev_src * 3.0)",
      "    cap = rev_src.__dlpack__()",
      "    wrapped_dl = nc14.from_dlpack(cap)",
      "    assert wrapped_dl.data_ptr == rev_src.__array_interface__['data'][0]",
      "    assert lib.element0_addr(wrapped_dl) == rev_src.__array_interface__['data'][0]",
      "    try:",
      "        nc14.from_dlpack(cap)",
      "        assert False, 'consumed capsule must be rejected'",
      "    except TypeError:",
      "        pass",
      "    del dl_res, wrapped_dl",
      "",
      "    # Dtype / endianness / unaligned-stride rejection",
      "    for bad in (np.ones((2, 2), dtype=np.float32), np.ones((2, 2), dtype='>f8')):",
      "        try:",
      "            lib.element0_addr(bad)",
      "            assert False",
      "        except TypeError:",
      "            pass",
      "",
      "    # Stress round-trips + leak check",
      "    for _ in range(300):",
      "        r = lib.scale_add(base2d.T, base2d.T[::-1], 0.5)",
      "        d = np.from_dlpack(r.base)",
      "        _ = lib.element0_addr(OnlyDLPack(d))",
      "        del d, r",
      "",
      "if trap_lib_path:",
      "    import nc14_trap",
      "    tlib = nc14_trap.load(trap_lib_path)",
      "    # Crafted __array_interface__ with invalid bool value 2 triggers C ABI bool validation trap -> TsuzuriTrap",
      "    bad_byte = (ctypes.c_uint8 * 2)(1, 2)",
      "    class FakeBool:",
      "        __array_interface__ = {",
      "            'version': 3, 'shape': (2,), 'strides': (1,), 'typestr': '|b1',",
      "            'data': (ctypes.addressof(bad_byte), True),",
      "        }",
      "    try:",
      "        tlib.mask_not(FakeBool())",
      "        assert False, 'expected TsuzuriTrap'",
      "    except nc14_trap.TsuzuriTrap:",
      "        pass",
      "",
      "gc.collect()",
      "assert live_bytes(ctypes.CDLL(lib_path)) == 0",
      "",
    ].join("\n"));
    execute(python, [nc14PyTest]);
  }
  console.log("host bindings: NC14 zero-copy Tensor/Tensor.View C ABI, Python buffer protocol, NumPy, and DLPack passed");

  // GC81: each shared library defines `tsuzuri_alloc` / `tsuzuri_free` strongly (with `-Wl,-Bsymbolic`
  // on ELF) so its internal runtime never resolves to the host executable's or another library's allocator.
  if (!isWindows) {
    const gc81 = join(root, "gc81");
    for (const sub of ["size", "app", "one", "two", "tone", "ttwo", "cross"]) {
      mkdirSync(join(gc81, sub), { recursive: true });
    }
    const noteFile = join(gc81, "note.txt");
    writeFileSync(noteFile, "hello\n");
    const bigFile = join(gc81, "big.txt");
    writeFileSync(bigFile, "a".repeat(20000));
    const noteEsc = noteFile.replaceAll("\\", "\\\\").replaceAll('"', '\\"');
    const bigEsc = bigFile.replaceAll("\\", "\\\\").replaceAll('"', '\\"');
    const sizeSrc = `export def size :: ref string -> i64
fn size path =
    let! read = File.read_all (strdup path)
    match read with
    | Result.Ok bytes -> bytes.length
    | Result.Error _ -> -1
`;
    writeFileSync(join(gc81, "size", "Main.tz"), sizeSrc);
    writeFileSync(join(gc81, "app", "Main.tz"), `extern "file_size" def file_size :: ref string -> i64

def main :: unit -> i32 = \\() ->
    let! read = File.read_all "${noteEsc}"
    let own = match read with
        | Result.Ok bytes -> bytes.length
        | Result.Error _ -> -1
    for i in 0 ..< 5 do
        do! IO.puts $"call {i}: library {file_size "${noteEsc}"}, program {own}"
    0
`);
    const glueC = join(gc81, "glue.c");
    const glueObj = join(gc81, "glue.o");
    writeFileSync(glueC, `long long tz_size(const unsigned short *path, long long length);
long long file_size(const unsigned short *path, long long length) { return tz_size(path, length); }
`);
    execute(clang, ["-std=c11", "-O1", "-c", glueC, "-o", glueObj]);
    const rpathArgs = process.platform === "darwin" ? ["--rpath", "@executable_path/"] : [];
    const appRunOptions = process.platform === "darwin"
      ? {}
      : {
          env: {
            ...process.env,
            LD_LIBRARY_PATH: process.env.LD_LIBRARY_PATH ? `${gc81}:${process.env.LD_LIBRARY_PATH}` : gc81,
          },
        };
    const expectedApp = [0, 1, 2, 3, 4].map((i) => `call ${i}: library 6, program 6`).join("\n") + "\n";
    for (const libOpt of ["-O0", "-O3"]) {
      const sizeLib = join(gc81, `${libPrefix}size.${extension}`);
      execute(compiler, ["build", join(gc81, "size"), "--emit", "shared", libOpt, "--no-cache", "-o", sizeLib]);
      if (process.platform === "darwin") {
        const fixups = execute("dyld_info", ["-fixups", sizeLib]).stdout;
        assert.doesNotMatch(fixups, /weak-def-coalesce>\/_tsuzuri_/, fixups);
      } else if (process.platform === "linux") {
        const relocs = execute("readelf", ["-r", sizeLib]).stdout;
        assert.doesNotMatch(relocs, /tsuzuri_(alloc|free)\b/, relocs);
      }
      for (const appFlags of [["-O0"], ["-O3"], ["--backend", "fast"]]) {
        const appBin = join(gc81, `app-${libOpt}-${appFlags.join("")}`);
        const built = execute(compiler, ["build", join(gc81, "app"), ...appFlags, "--link", glueObj, "-l", "size", "-L", gc81, ...rpathArgs, "--no-cache", "-o", appBin], { allowFailure: true });
        if (appFlags[0] === "--backend" && /built without the fast backend|not available on/.test(built.stderr)) continue;
        assert.equal(built.status, 0, built.stderr);
        assert.equal(execute(appBin, [], appRunOptions).stdout, expectedApp, `app ${libOpt} ${appFlags.join(" ")}`);
      }
    }

    // Two libraries reading files with different allocators, in both link orders.
    writeFileSync(join(gc81, "one", "Main.tz"), `export def one_size :: ref string -> i64\nfn one_size path =\n    let! read = File.read_all (strdup path)\n    match read with\n    | Result.Ok bytes -> bytes.length\n    | Result.Error _ -> -1\n`);
    writeFileSync(join(gc81, "two", "Main.tz"), `export def two_size :: ref string -> i64\nfn two_size path =\n    let! read = File.read_all (strdup path)\n    match read with\n    | Result.Ok bytes -> bytes.length\n    | Result.Error _ -> -1\n`);
    const oneTwoHost = join(gc81, "one_two.c");
    writeFileSync(oneTwoHost, `#include <stdint.h>
#include <stdio.h>
extern int64_t tz_one_size(const uint16_t *, int64_t);
extern int64_t tz_two_size(const uint16_t *, int64_t);
int main(void) {
    static const uint16_t path[] = u"${noteEsc}";
    int64_t len = (int64_t)(sizeof(path) / sizeof(path[0]) - 1);
    printf("one %lld\\ntwo %lld\\n", (long long)tz_one_size(path, len), (long long)tz_two_size(path, len));
    return 0;
}
`);
    const twoLib = join(gc81, `${libPrefix}two.${extension}`);
    execute(compiler, ["build", join(gc81, "two"), "--emit", "shared", "--no-cache", "-o", twoLib]);
    for (const alloc of ["system", "small", "counting"]) {
      const oneLib = join(gc81, `${libPrefix}one_${alloc}.${extension}`);
      execute(compiler, ["build", join(gc81, "one"), "--emit", "shared", "--allocator", alloc, "--no-cache", "-o", oneLib]);
      for (const [order, libs] of [["one-two", [oneLib, twoLib]], ["two-one", [twoLib, oneLib]]]) {
        const exe = join(gc81, `one-two-${alloc}-${order}`);
        execute(clang, ["-std=c11", "-O1", oneTwoHost, ...libs, `-Wl,-rpath,${gc81}`, "-o", exe]);
        assert.equal(execute(exe, []).stdout, "one 6\ntwo 6\n", `${alloc} ${order}`);
      }
    }

    // Two `--trap-mode return` libraries trapping 1,000 times each after reading a 20,000-byte file.
    writeFileSync(join(gc81, "tone", "Main.tz"), `export def tone_size :: ref string -> i64 -> i64\nfn tone_size path divisor =\n    let! read = File.read_all (strdup path)\n    match read with\n    | Result.Ok bytes -> bytes.length / divisor\n    | Result.Error _ -> -1\n`);
    writeFileSync(join(gc81, "ttwo", "Main.tz"), `export def ttwo_size :: ref string -> i64 -> i64\nfn ttwo_size path divisor =\n    let! read = File.read_all (strdup path)\n    match read with\n    | Result.Ok bytes -> bytes.length / divisor\n    | Result.Error _ -> -1\n`);
    const toneLib = join(gc81, `${libPrefix}tone.${extension}`);
    const ttwoLib = join(gc81, `${libPrefix}ttwo.${extension}`);
    execute(compiler, ["build", join(gc81, "tone"), "--emit", "shared", "--trap-mode", "return", "--no-cache", "-o", toneLib]);
    execute(compiler, ["build", join(gc81, "ttwo"), "--emit", "shared", "--trap-mode", "return", "--no-cache", "-o", ttwoLib]);
    const trapTwoHost = join(gc81, "trap_two.c");
    writeFileSync(trapTwoHost, `#undef NDEBUG
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#if defined(__APPLE__)
#include <malloc/malloc.h>
#elif defined(__linux__)
#include <malloc.h>
#endif
typedef struct { uint32_t site; uint32_t kind; } tsuzuri_trap_info;
extern int32_t tsuzuri_try_tone_size(tsuzuri_trap_info *, int64_t *, const uint16_t *, int64_t, int64_t);
extern int32_t tsuzuri_try_ttwo_size(tsuzuri_trap_info *, int64_t *, const uint16_t *, int64_t, int64_t);
static size_t used_heap(void) {
#if defined(__APPLE__)
    malloc_statistics_t st;
    malloc_zone_statistics(NULL, &st);
    return st.size_in_use;
#elif defined(__linux__) && defined(__GLIBC__)
    return (size_t)mallinfo2().uordblks;
#else
    return 0;
#endif
}
int main(void) {
    static const uint16_t path[] = u"${bigEsc}";
    int64_t len = (int64_t)(sizeof(path) / sizeof(path[0]) - 1);
    tsuzuri_trap_info trap = { 0, 0 };
    int64_t out = 0;
    for (int i = 0; i < 10; ++i) {
        assert(tsuzuri_try_tone_size(&trap, &out, path, len, 0) == 1);
        assert(tsuzuri_try_ttwo_size(&trap, &out, path, len, 0) == 1);
    }
    size_t before = used_heap();
    for (int i = 0; i < 1000; ++i) {
        assert(tsuzuri_try_tone_size(&trap, &out, path, len, 0) == 1);
        assert(tsuzuri_try_ttwo_size(&trap, &out, path, len, 0) == 1);
    }
    size_t after = used_heap();
    size_t delta = after > before ? after - before : 0;
    assert(delta < 100 * 1024);
    printf("delta %zu\\n", delta);
    return 0;
}
`);
    for (const [order, libs] of [["tone-ttwo", [toneLib, ttwoLib]], ["ttwo-tone", [ttwoLib, toneLib]]]) {
      const exe = join(gc81, `trap-two-${order}`);
      execute(clang, ["-std=c11", "-O1", trapTwoHost, ...libs, `-Wl,-rpath,${gc81}`, "-o", exe]);
      assert.match(execute(exe, []).stdout, /^delta \d+\n$/, order);
    }

    // Trap-return library exporting a string (so `tsuzuri_alloc` is emitted) calling another library's `size`.
    writeFileSync(join(gc81, "cross", "Main.tz"), `extern "call_other" def call_other :: ref string -> i64
export def label :: i64 -> string
fn label n = "n=" + str n
export def bounce :: ref string -> i64 -> i64
fn bounce path divisor = call_other path / divisor
`);
    const callOtherC = join(gc81, "call_other.c");
    const callOtherObj = join(gc81, "call_other.o");
    writeFileSync(callOtherC, `#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <dlfcn.h>
#include <stdint.h>
int64_t call_other(const uint16_t *path, int64_t len) {
    int64_t (*fn)(const uint16_t *, int64_t) = (int64_t (*)(const uint16_t *, int64_t))dlsym(RTLD_DEFAULT, "tz_size");
    return fn(path, len);
}
`);
    execute(clang, ["-std=c11", "-O1", "-fPIC", "-c", callOtherC, "-o", callOtherObj]);
    const crossLib = join(gc81, `${libPrefix}cross.${extension}`);
    execute(compiler, ["build", join(gc81, "cross"), "--emit", "shared", "--trap-mode", "return", "--link", callOtherObj, ...(process.platform === "linux" ? ["-l", "dl"] : []), "--no-cache", "-o", crossLib]);
    const crossHost = join(gc81, "cross_host.c");
    writeFileSync(crossHost, `#undef NDEBUG
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
typedef struct { uint32_t site; uint32_t kind; } tsuzuri_trap_info;
extern int32_t tsuzuri_try_bounce(tsuzuri_trap_info *, int64_t *, const uint16_t *, int64_t, int64_t);
int main(void) {
    static const uint16_t path[] = u"${noteEsc}";
    int64_t len = (int64_t)(sizeof(path) / sizeof(path[0]) - 1);
    tsuzuri_trap_info trap = { 0, 0 };
    int64_t out = 0;
    assert(tsuzuri_try_bounce(&trap, &out, path, len, 1) == 0 && out == 6);
    assert(tsuzuri_try_bounce(&trap, &out, path, len, 0) == 1);
    printf("cross ok\\n");
    return 0;
}
`);
    const sizeLib = join(gc81, `${libPrefix}size.${extension}`);
    for (const [order, libs] of [["cross-size", [crossLib, sizeLib]], ["size-cross", [sizeLib, crossLib]]]) {
      const exe = join(gc81, `cross-${order}`);
      execute(clang, ["-std=c11", "-O1", crossHost, ...libs, `-Wl,-rpath,${gc81}`, "-o", exe]);
      assert.equal(execute(exe, []).stdout, "cross ok\n", order);
    }
  }
} finally {
  rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
}
