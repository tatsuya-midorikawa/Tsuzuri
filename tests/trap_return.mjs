// E14 Phase 2: `--trap-mode return` for native objects. A C host calls the tsuzuri_try_<name> exports,
// a trap comes back as status 1 with a site of the .trap.json table, every block a call allocated is
// freed, nested boundaries answer status 2, and a trap in an item of Parallel (which runs every item on
// the calling thread inside the boundary, TZ12) reaches the call. Usage: node tests/trap_return.mjs [path/to/tsuzuri]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const isWindows = process.platform === "win32";
const exeExt = isWindows ? ".exe" : "";
const objExt = isWindows ? "obj" : "o";
const compiler = resolve(process.argv[2] ?? `target/release/tsuzuri${exeExt}`);
const clang = process.env.TSUZURI_CLANG ?? "clang";
const isBundledClang = /tsuzuri-clang(?:\.exe)?$/i.test(clang);
const hostCFlags = isWindows
  ? (isBundledClang
      ? ["-D_CRT_SECURE_NO_WARNINGS"]
      : [`--target=${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`, "-fuse-ld=lld", "-D_CRT_SECURE_NO_WARNINGS"])
  : ["-pthread"];
const tzroutineLibs = isWindows ? ["-lws2_32"] : [];
const fixture = join(repository, "tests/fixtures/trap_return");
const plainFixture = join(repository, "tests/fixtures/trap_return_plain");
const source = readFileSync(join(fixture, "Main.tz"), "utf8");
const plainSource = readFileSync(join(plainFixture, "Main.tz"), "utf8");
const trapKindCount = Number(
  readFileSync(join(repository, "crates/tsuzuri-diagnostics/src/trap.rs"), "utf8").match(/pub const ALL:\s*\[Self;\s*(\d+)\]/)?.[1],
);
assert.ok(Number.isInteger(trapKindCount) && trapKindCount >= 20, `unexpected TrapKind::ALL length: ${trapKindCount}`);
const root = mkdtempSync(join(tmpdir(), "tsuzuri-trap-return-"));
const rounds = 3000;

function execute(program, args, success = true) {
  const result = spawnSync(program, args, { cwd: repository, encoding: "utf8", timeout: 300_000, maxBuffer: 8 * 1024 * 1024 });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
const build = (target, flags, output, success = true) => execute(compiler, ["build", target, ...flags, "-o", output], success);

const lineOfIn = (text, needle) => {
  const index = text.split(/\r?\n/).findIndex((line) => line.includes(needle));
  assert.ok(index >= 0, needle);
  return index + 1;
};
const lineOf = (needle) => lineOfIn(source, needle);
const plainLineOf = (needle) => lineOfIn(plainSource, needle);
const expected = {
  div_zero: ["integer division by zero", lineOf("fn div a b")],
  div_overflow: ["integer division overflow", lineOf("fn div a b")],
  fill_div: ["integer division by zero", lineOf("values[count - 1] / divisor")],
  imported_div: ["integer division by zero", lineOf("numbers[count - 1] / divisor")],
  fused_pipeline_div: ["integer division by zero", lineOf("if x == 5 then x / divisor")],
  fused_law_pipeline_div: ["integer division by zero", lineOf("Array.count (\\x -> x % 2 == 0)")],
  make_negative: [/^allocation/, 0],
  label_div: ["integer division by zero", lineOf("fn label_div")],
  parallel_div: ["integer division by zero", lineOf("(scratch[1] + i) / (if i == 5")],
  mixed_trap_first: ["integer division by zero", lineOf("Result.Ok (1 / (index - trap_at))")],
  nested_div: ["integer division by zero", lineOf("100 / (i * 4 + j - trap_at)")],
  fixed_init_div: ["integer division by zero", lineOf("fixed-array-item-")],
};
const expectedPlain = {
  div_zero: ["integer division by zero", plainLineOf("fn div a b")],
  div_overflow: ["integer division overflow", plainLineOf("fn div a b")],
  fill_div: ["integer division by zero", plainLineOf("values[count - 1] / divisor")],
  imported_div: ["integer division by zero", plainLineOf("numbers[count - 1] / divisor")],
  fused_pipeline_div: ["integer division by zero", plainLineOf("if x == 5 then x / divisor")],
  make_negative: [/^allocation/, 0],
  label_div: ["integer division by zero", plainLineOf("fn label_div")],
};

function checkRun(result, table, spec = expected) {
  const lines = result.stdout.trim().split(/\r?\n/);
  assert.equal(lines.at(-1), `ok ${rounds}`);
  const { sites } = JSON.parse(readFileSync(table, "utf8"));
  const traps = new Map(lines.filter((line) => line.startsWith("trap ")).map((line) => {
    const [, name, site, kind] = line.split(" ");
    return [name, { site: Number(site), kind: Number(kind) }];
  }));
  assert.deepEqual([...traps.keys()], Object.keys(spec));
  for (const [name, [kind, line]] of Object.entries(spec)) {
    const { site, kind: number } = traps.get(name);
    // The host-visible kind is the kind encoded in the site id: one of the kinds of TrapKind::ALL.
    assert.equal((site - 1) % trapKindCount, number, name);
    const entry = sites.find((candidate) => candidate.id === site);
    assert.ok(entry, `${name}: site ${site} is not in the table`);
    if (typeof kind === "string") assert.equal(entry.kind, kind, name);
    else assert.match(entry.kind, kind, name);
    if (line) {
      assert.ok(entry.path.endsWith("Main.tz"), name);
      assert.equal(entry.span.line, line, name);
    }
  }
}

try {
  // The header gains the try_ prototypes only in trap mode. The trap record is one of the
  // declarations that every header of the host ABI shares behind one guard, so both have it.
  const plainHeader = join(root, "plain.h");
  build(fixture, ["--emit", "header"], plainHeader);
  const plainText = readFileSync(plainHeader, "utf8");
  assert.doesNotMatch(plainText, /tsuzuri_try_/);
  const headers = join(root, "include");
  mkdirSync(headers);
  const header = join(headers, "trap_return.h");
  build(fixture, ["--emit", "header", "--trap-mode", "return"], header);
  const text = readFileSync(header, "utf8");
  const trapRecord = /#ifndef TSUZURI_TRAP_INFO_DEFINED\n#define TSUZURI_TRAP_INFO_DEFINED\ntypedef struct tsuzuri_trap_info \{\n {4}uint32_t site;\n {4}uint32_t kind;\n\} tsuzuri_trap_info;\n#endif\n/;
  assert.match(text, trapRecord);
  assert.match(plainText, trapRecord);
  assert.match(text, /int32_t tsuzuri_try_div\(tsuzuri_trap_info \*trap, int64_t \*result, int64_t arg0, int64_t arg1\);/);
  assert.match(text, /int32_t tsuzuri_try_make\(tsuzuri_trap_info \*trap, tsuzuri_i64_buffer \*out, int64_t arg0\);/);
  assert.match(text, /int32_t tsuzuri_try_noop\(tsuzuri_trap_info \*trap, int64_t \*result\);/);
  assert.match(text, /int64_t tz_div\(int64_t arg0, int64_t arg1\);/);

  // Maybe errors.
  const refused = (flags, pattern, action = "build") => {
    const output = action === "build" ? ["-o", join(root, "refused.out")] : [];
    const result = execute(compiler, [action, fixture, ...flags, ...output], false);
    assert.equal(result.status, 2, flags.join(" "));
    assert.match(result.stderr, pattern, flags.join(" "));
  };
  refused(["--trap-mode", "return", "--target", "wasm32", "--emit", "object"], /E2000.*--trap-mode return is only valid for native object, llvm or header output/s);
  refused(["--trap-mode", "return", "--emit", "exe"], /E2000.*--trap-mode return is only valid/s);
  refused(["--trap-mode", "other", "--emit", "object"], /trap mode must be 'return'/);
  refused(["--trap-mode", "return", "--trap-mode", "return", "--emit", "object"], /trap mode specified more than once/);
  refused(["--trap-mode", "return"], /--trap-mode is only valid with build/, "run");
  const callbacks = execute(compiler, ["build", join(repository, "tests/fixtures/ffi_extensions"), "--emit", "llvm", "--trap-mode", "return", "-o", join(root, "callbacks.ll")], false);
  assert.equal(callbacks.status, 1);
  assert.match(callbacks.stderr, /E2000.*--trap-mode return cannot be combined with extern callbacks/s);

  const ordinary = join(root, "ordinary");
  mkdirSync(ordinary);
  writeFileSync(join(ordinary, "Main.tz"), isWindows ? `
export def ordinary_make :: i64 -> [i64]
fn ordinary_make count = new [i64](count, \\index -> index)
export def ordinary_sum :: ref [i64] -> i64
fn ordinary_sum values = Array.fold (\\acc x -> acc + x) 0 values
` : `
export def ordinary_make :: i64 -> [i64]
fn ordinary_make count = new [i64](count, \\index -> index)
export def ordinary_sum :: ref [i64] -> i64
fn ordinary_sum values = Array.sum values
export def ordinary_parallel :: i64 -> i64
fn ordinary_parallel count = Array.sum (ref (Parallel.init count (\\index -> index)))
`);

  if (isWindows) {
    // A Windows COFF object that also needs tzroutine (or CPU/IO/Net/OS) stays E2002 (W35 spec 2).
    const badObj = build(fixture, ["--emit", "object", "--trap-mode", "return", "--no-cache"], join(root, "bad.obj"), false);
    assert.equal(badObj.status, 1);
    assert.match(badObj.stderr, /E2002.*Windows COFF objects with embedded tzroutine, CPU, IO, Net, or operating-system runtime are not supported/s);

    // W35: trap-only COFF objects with named MSVC triple are deterministic across --no-cache runs.
    if (!isBundledClang) {
      const msvcTriple = `${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`;
      const det1 = join(root, "det1.obj"), det2 = join(root, "det2.obj");
      build(plainFixture, ["--target", msvcTriple, "--emit", "object", "--trap-mode", "return", "-O3", "--no-cache"], det1);
      build(plainFixture, ["--target", msvcTriple, "--emit", "object", "--trap-mode", "return", "-O3", "--no-cache"], det2);
      assert.deepEqual(readFileSync(det1), readFileSync(det2), "Windows MSVC trap-only COFF object is deterministic");
    }

    // Debug `-g` trap-only object builds, links and unwinds cleanly.
    const plainHeaders = join(root, "include-plain");
    mkdirSync(plainHeaders);
    build(plainFixture, ["--emit", "header", "--trap-mode", "return"], join(plainHeaders, "trap_return.h"));
    build(plainFixture, ["--emit", "header", "--trap-mode", "return"], join(plainHeaders, "trap_return_plain.h"));
    const dbgObj = join(root, "plain-dbg.obj");
    build(plainFixture, ["--emit", "object", "--trap-mode", "return", "-g", "-O0", "--no-cache"], dbgObj);
    const dbgExe = join(root, "plain-dbg.exe");
    execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1", ...hostCFlags, "-DPLAIN_ONLY", `-I${plainHeaders}`, "tests/trap_return_host.c", dbgObj, "-o", dbgExe]);
    checkRun(execute(dbgExe, [String(rounds)]), `${dbgObj}.trap.json`, expectedPlain);

    // Two trap-return objects in one Windows host report duplicate trap-runtime symbols (W35 spec 3 / D4).
    const secondTrapDir = join(root, "second-trap");
    mkdirSync(secondTrapDir);
    writeFileSync(join(secondTrapDir, "Main.tz"), "export def extra_div :: own i64 -> own i64 -> i64\nfn extra_div a b = a / b\n");
    const secondTrapObj = join(root, "second-trap.obj");
    build(secondTrapDir, ["--emit", "object", "--trap-mode", "return", "-O3", "--no-cache"], secondTrapObj);
    const dup = execute(clang, ["-std=c11", "-O1", ...hostCFlags, "-DPLAIN_ONLY", `-I${plainHeaders}`, "tests/trap_return_host.c", dbgObj, secondTrapObj, "-o", join(root, "dup.exe")], false);
    assert.notEqual(dup.status, 0, "linking two Windows trap-return objects must fail with duplicate symbols");
  }

  for (const optimization of ["-O0", "-O3"]) {
    // LLVM IR: the tracked heap and the raise call, deterministic, and no direct libc heap calls.
    const ir = join(root, `trap_return${optimization}.ll`);
    build(fixture, ["--emit", "llvm", "--trap-mode", "return", optimization], ir);
    const text = readFileSync(ir, "utf8");
    assert.match(text, /call void @tsuzuri_trap_raise\(i32 %site, i32 %kind\)/);
    assert.match(text, /define i32 @tsuzuri_try_div\(ptr %trap, ptr %result, i64 %arg0, i64 %arg1\)/);
    assert.match(text, /@tsuzuri_tracked_malloc/);
    assert.doesNotMatch(text, /@malloc\b|@realloc\b|@free\b/);
    const again = join(root, `again${optimization}.ll`);
    build(fixture, ["--emit", "llvm", "--trap-mode", "return", optimization], again);
    assert.equal(readFileSync(again, "utf8"), text);
    assert.ok(readFileSync(`${ir}.trap.json`, "utf8").includes('"sites"'));

    if (isWindows) {
      const plainHeaders = join(root, "include-plain");
      // 1. Trap-only COFF object (`tests/fixtures/trap_return_plain`).
      const object = join(root, `trap_return_plain${optimization}.${objExt}`);
      build(plainFixture, ["--emit", "object", "--trap-mode", "return", optimization, "--no-cache"], object);
      const plain = join(root, `plain${optimization}${exeExt}`);
      execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1", ...hostCFlags, "-DPLAIN_ONLY", `-I${plainHeaders}`, "tests/trap_return_host.c", object, "-o", plain]);
      checkRun(execute(plain, [String(rounds)]), `${object}.trap.json`, expectedPlain);

      // 2. Mixed ordinary COFF object + trap-return COFF object in both link orders (enabled by W39 + W35).
      const ordinaryObject = join(root, `ordinary${optimization}.${objExt}`);
      build(ordinary, ["--emit", "object", optimization, "--no-cache"], ordinaryObject);
      for (const [order, objects] of [["ordinary-first", [ordinaryObject, object]], ["boundary-first", [object, ordinaryObject]]]) {
        const mixed = join(root, `mixed-${order}${optimization}${exeExt}`);
        execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1", ...hostCFlags, "-DPLAIN_ONLY", "-DMIXED_OBJECTS",
          `-I${plainHeaders}`, "tests/trap_return_host.c", ...objects, "-o", mixed]);
        checkRun(execute(mixed, [String(rounds)]), `${object}.trap.json`, expectedPlain);
      }

      // 3. GUI WndProc (`WM_TIMER`) catching a trap via status 1 and continuing, plus raw trap outside boundary (`0xC000001D`).
      const guiExe = join(root, `gui-trap${optimization}${exeExt}`);
      execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", optimization, ...hostCFlags, `-I${plainHeaders}`,
        "tests/windows_trap_return_gui.c", object, "-luser32", "-o", guiExe]);
      const guiRes = execute(guiExe, [], false);
      assert.equal(guiRes.status, 7, `GUI trap-return ${optimization}: ${guiRes.stdout}\n${guiRes.stderr}`);
      const rawRes = execute(guiExe, ["--raw-trap"], false);
      assert.equal(rawRes.status >>> 0, 0xc000001d, `raw trap outside boundary ${optimization}: 0x${(rawRes.status >>> 0).toString(16)}`);

      // 4. Full fixture (`Parallel.init` + `tzroutine`) via `--emit llvm` with `trap.c` (`-DCOUNTING`) and `tzroutine.c`
      // compiled as separate translation units (verifying W35 D5 weak hook references and `tzr_trap_boundary`).
      assert.match(text, /^declare i32 @tsuzuri_tz_parallel\(ptr, ptr, i64\)/m);
      const hostObj = join(root, `host${optimization}.${objExt}`);
      const tzrObj = join(root, `tzr${optimization}.${objExt}`);
      execute(clang, ["-std=c11", "-c", optimization, ...hostCFlags, "-DCOUNTING", `-I${headers}`, "tests/trap_return_host.c", "-o", hostObj]);
      execute(clang, ["-std=c11", "-c", optimization, ...hostCFlags, "src/runtime/tzroutine.c", "-o", tzrObj]);
      const linked = join(root, `linked${optimization}${exeExt}`);
      execute(clang, [optimization, "-Wno-override-module", ...hostCFlags, hostObj, tzrObj, ir, ...tzroutineLibs, "-o", linked]);
      checkRun(execute(linked, [String(rounds)]), `${ir}.trap.json`);

      // 5. Full fixture via `--emit shared --trap-mode return` (`.dll` + `.lib`).
      const dllDir = join(root, `dll${optimization}`);
      mkdirSync(dllDir);
      const stubC = join(dllDir, "stubs.c");
      const stubObj = join(dllDir, `stubs.${objExt}`);
      writeFileSync(stubC, [
        "#undef NDEBUG",
        "#include <assert.h>",
        "#include <stdint.h>",
        '#include "trap_return.h"',
        "__declspec(dllexport) int32_t tz_test_get_reentered(void);",
        "static int32_t dll_reentered;",
        "int32_t tz_test_get_reentered(void) { int32_t v = dll_reentered; dll_reentered = 0; return v; }",
        "int64_t e14_reenter(int64_t value) {",
        "  tsuzuri_trap_info trap = { 7, 7 }; int64_t result = -1;",
        "  dll_reentered = tsuzuri_try_div(&trap, &result, value, 1);",
        "  assert(result == -1 && trap.site == 7 && trap.kind == 7);",
        "  return dll_reentered;",
        "}",
        "void e14_host_buffer(tsuzuri_i64_buffer *out, int64_t count) {",
        "  out->ptr = tsuzuri_alloc(count * (int64_t)sizeof *out->ptr);",
        "  out->len = count;",
        "  for (int64_t index = 0; index < count; ++index) out->ptr[index] = index * 3 + 1;",
        "}",
        "",
      ].join("\n"));
      execute(clang, ["-std=c11", "-c", optimization, ...hostCFlags, `-I${headers}`, stubC, "-o", stubObj]);
      const dllPath = join(dllDir, "trap_return.dll");
      build(fixture, ["--emit", "shared", "--trap-mode", "return", "--link", stubObj, optimization, "--no-cache"], dllPath);
      const dllHostC = join(dllDir, "dll_host.c");
      writeFileSync(dllHostC, [
        "#undef NDEBUG",
        "#include <assert.h>",
        "#include <stdint.h>",
        "#include <stdio.h>",
        "#include <stdlib.h>",
        '#include "trap_return.h"',
        "int main(int argc, char **argv) {",
        "  int r = argc > 1 ? atoi(argv[1]) : 3000;",
        "  tsuzuri_trap_info trap = {0, 0}; int64_t out = -1;",
        "  assert(tsuzuri_try_div(&trap, &out, 84, 2) == 0 && out == 42);",
        "  assert(tsuzuri_try_div(&trap, &out, 1, 0) == 1 && trap.site != 0);",
        "  assert(tsuzuri_try_call_host(&trap, &out, 5) == 0 && out == 3);",
        "  tsuzuri_i64_buffer nums = {0, 0};",
        "  assert(tsuzuri_try_make(&trap, &nums, 6) == 0 && nums.len == 6);",
        "  tsuzuri_free(nums.ptr);",
        "  for (int i = 0; i < r; ++i) {",
        "    if (i % 2 == 0) assert(tsuzuri_try_parallel_div(&trap, &out, 16, 1) == 0 && out == 256);",
        "    else assert(tsuzuri_try_parallel_div(&trap, &out, 16, 0) == 1 && trap.site != 0);",
        "  }",
        '  printf("dll ok %d\\n", r);',
        "  return 0;",
        "}",
        "",
      ].join("\n"));
      const dllHostExe = join(dllDir, `dll_host${exeExt}`);
      execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", optimization, ...hostCFlags, `-I${headers}`,
        dllHostC, join(dllDir, "trap_return.lib"), "-o", dllHostExe]);
      assert.match(execute(dllHostExe, ["200"]).stdout, /^dll ok 200\r?\n$/);
    } else {
      // The shipped object: its embedded runtime, then the same host over a counting allocator.
      const object = join(root, `trap_return${optimization}.o`);
      build(fixture, ["--emit", "object", "--trap-mode", "return", optimization], object);
      const plain = join(root, `plain${optimization}`);
      execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1", "-pthread", `-I${headers}`, "tests/trap_return_host.c", object, "-o", plain]);
      checkRun(execute(plain, [String(rounds)]), `${object}.trap.json`);
      const counting = join(root, `counting${optimization}`);
      execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1", "-pthread", "-DCOUNTING", `-I${headers}`, "tests/trap_return_host.c", object, "-o", counting]);
      checkRun(execute(counting, [String(rounds)]), `${object}.trap.json`);

      const ordinaryObject = join(root, `ordinary${optimization}.o`);
      build(ordinary, ["--emit", "object", optimization], ordinaryObject);
      for (const [order, objects] of [["ordinary-first", [ordinaryObject, object]], ["boundary-first", [object, ordinaryObject]]]) {
        for (const counted of [false, true]) {
          const mixed = join(root, `mixed-${order}-${counted}${optimization}`);
          execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1", "-pthread", "-DMIXED_OBJECTS", ...(counted ? ["-DCOUNTING"] : []),
            `-I${headers}`, "tests/trap_return_host.c", ...objects, "-o", mixed]);
          checkRun(execute(mixed, [String(rounds)]), `${object}.trap.json`);
        }
      }

      // A host that links the LLVM output supplies the trap runtime and the scheduler itself: the IR
      // declares the tzroutine runtime's Parallel, as every native Parallel does (TZ12).
      assert.match(text, /^declare i32 @tsuzuri_tz_parallel\(ptr, ptr, i64\)$/m);
      const linked = join(root, `linked${optimization}`);
      execute(clang, ["-std=c11", optimization, "-Wno-override-module", "-pthread", "-DCOUNTING", `-I${headers}`, "tests/trap_return_host.c", ir,
        "-x", "c", "src/runtime/tzroutine.c", "-o", linked]);
      checkRun(execute(linked, [String(rounds)]), `${ir}.trap.json`);
    }
  }

  // The runtime on its own: counted allocation, Parallel inside a boundary, nesting and concurrent hosts.
  const unit = (name, flags) => {
    const program = join(root, `${name}${exeExt}`);
    execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", ...flags, ...hostCFlags, "tests/trap_boundary_runtime.c", ...tzroutineLibs, "-o", program]);
    assert.match(execute(program, []).stdout, /^trap boundary runtime: \d+ checks passed\r?\n$/);
  };
  unit("unit-O0", ["-O0"]);
  unit("unit-O3", ["-O3"]);
  // TSUZURI_NO_SANITIZERS=1 leaves the sanitizer builds out, for a clang whose sanitizer runtime does not start (the
  // Homebrew LLVM of the macOS CI; tests/small_allocator.mjs does the same). The plain and -O3 builds always run.
  const sanitizers = !isWindows && process.env.TSUZURI_NO_SANITIZERS !== "1";
  if (sanitizers) {
    unit("unit-asan", ["-g", "-O1", "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined"]);
    unit("unit-tsan", ["-g", "-O1", "-fsanitize=thread"]);
  }
  // B10: the failure domains of Domain.run, nested in boundaries, items and one another.
  const domain = (name, flags) => {
    const program = join(root, `${name}${exeExt}`);
    execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", ...flags, ...hostCFlags, "tests/domain_runtime.c", "-o", program]);
    assert.match(execute(program, []).stdout, /^domain runtime: \d+ checks passed\r?\n$/);
  };
  domain("domain-O0", ["-O0"]);
  domain("domain-O3", ["-O3"]);
  if (sanitizers) {
    domain("domain-asan", ["-g", "-O1", "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined"]);
    domain("domain-tsan", ["-g", "-O1", "-fsanitize=thread"]);
  }

  // GA53 / GA28: on macOS, tsuzuri_tracked_realloc moves blocks of 1 MiB or more via malloc/memcpy/free
  // while keeping tracking ownership unchanged, so repeated Vec growth in --trap-mode return does not
  // retain freed pages. A bound on memory, not on time.
  if (process.platform === "darwin") {
    const cyclesDir = join(root, "cycles");
    mkdirSync(cyclesDir);
    writeFileSync(join(cyclesDir, "Main.tz"), `def grow :: own i64 -> i64 = \\count ->
    let mut v = Vec.empty()
    for i in 0 ..< count do Vec.push_mut i (ref mut v)
    Vec.len (ref v)

export def grow_cycles :: i64 -> i64 -> i64 = \\cycles count ->
    let mut total = 0
    for _ in 0 ..< cycles do total = total + grow count
    total
`);
    const cyclesHeader = join(cyclesDir, "cycles.h");
    const cyclesObject = join(cyclesDir, "cycles.o");
    const cyclesHost = join(cyclesDir, "cycles_host.c");
    const cyclesBin = join(cyclesDir, "cycles");
    build(cyclesDir, ["--emit", "header", "--trap-mode", "return"], cyclesHeader);
    build(cyclesDir, ["--emit", "object", "--trap-mode", "return", "-O3", "--no-cache"], cyclesObject);
    writeFileSync(cyclesHost, `#undef NDEBUG
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include "cycles.h"

int main(int argc, char **argv) {
    assert(argc == 3);
    int64_t cycles = atoll(argv[1]);
    int64_t count = atoll(argv[2]);
    tsuzuri_trap_info trap = { 0, 0 };
    int64_t total = 0;
    assert(tsuzuri_try_grow_cycles(&trap, &total, cycles, count) == 0);
    printf("%lld\\n", (long long)total);
    return 0;
}
`);
    execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1", "-pthread", `-I${cyclesDir}`, cyclesHost, cyclesObject, "-o", cyclesBin]);
    const footprint = (cycles) => {
      const result = execute("/usr/bin/time", ["-l", cyclesBin, String(cycles), "1000000"]);
      assert.equal(result.stdout.trim(), String(cycles * 1000000));
      const match = /(\d+)\s+peak memory footprint/.exec(result.stderr);
      assert.ok(match, result.stderr);
      return Number(match[1]);
    };
    const five = footprint(5), twentyFive = footprint(25);
    assert.ok(twentyFive < 2 * five, `trap-return: peak memory footprint ${twentyFive} B after 25 cycles, ${five} B after 5`);
    console.log(`trap_return darwin footprint: 5 cycles=${five} B, 25 cycles=${twentyFive} B`);
  }

  // GC80: buffers returned through ordinary objects (`File.read_all`, `Vec.push_mut`, `extern`),
  // cross-thread `tsuzuri_free`, and cross-thread Tsuzuri `extern` results must be removed from the
  // boundary's tracking table so a later trap neither double-frees nor frees a reused host block.
  if (!isWindows) {
    const gc80Dir = join(root, "gc80");
    const gc80Lib = join(gc80Dir, "lib");
    const gc80Plain = join(gc80Dir, "plain");
    mkdirSync(gc80Lib, { recursive: true });
    mkdirSync(gc80Plain, { recursive: true });
    const limitFile = join(gc80Dir, "limit.txt");
    writeFileSync(limitFile, "x".repeat(64));
    writeFileSync(join(gc80Lib, "Main.tz"), `extern "limit" def limit :: i64 -> i64
extern "log_total" def log_total :: i64 -> unit
extern "give_bytes" def give_bytes :: i64 -> [i64]
extern "cross_take" def cross_take :: i64 -> i64

export def share :: i64 -> i64
fn share people = limit people / people

export def line :: i64 -> string
fn line total = "total " + str total

export def mean :: i64 -> i64 -> i64
fn mean total people =
    log_total total
    total / people

export def sum_given :: i64 -> i64
fn sum_given count = Array.sum (ref (give_bytes count))

export def cross_mean :: i64 -> i64 -> i64
fn cross_mean total people =
    let _ = cross_take total
    total / people
`);
    writeFileSync(join(gc80Plain, "Main.tz"), `extern "take_nums" def take_nums :: i64 -> [i64]

export def size :: ref string -> i64
fn size path =
    let! read = File.read_all (strdup path)
    match read with
    | Result.Ok bytes -> bytes.length
    | Result.Error _ -> -1

export def grown_size :: ref string -> i64
fn grown_size path =
    let! read = File.read_all (strdup path)
    match read with
    | Result.Ok bytes ->
        let mut v = Vec.of_array bytes
        for i in 0 ..< 128 do Vec.push_mut ((i % 256) as ubyte) (ref mut v)
        Vec.len (ref v)
    | Result.Error _ -> -1

export def plain_take_sum :: i64 -> i64
fn plain_take_sum count = Array.sum (ref (take_nums count))
`);
    const gc80LibHdr = join(gc80Dir, "lib.h");
    const gc80PlainHdr = join(gc80Dir, "plain.h");
    build(gc80Lib, ["--emit", "header", "--trap-mode", "return"], gc80LibHdr);
    build(gc80Plain, ["--emit", "header"], gc80PlainHdr);
    const gc80Host = join(gc80Dir, "host.c");
    const limitEscaped = limitFile.replaceAll("\\", "\\\\").replaceAll('"', '\\"');
    writeFileSync(gc80Host, `#undef NDEBUG
#include <assert.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "lib.h"
#include "plain.h"

static int g_mode = 0; /* 0: file, 1: vec, 2: extern */
static char *g_note = NULL;
static const uint16_t g_path[] = u"${limitEscaped}";
static const int64_t g_path_len = (int64_t)(sizeof(g_path) / sizeof(g_path[0]) - 1);

static void fill_nums(tsuzuri_i64_buffer *out, int64_t count) {
    out->ptr = tsuzuri_alloc((size_t)count * sizeof(int64_t));
    out->len = count;
    for (int64_t i = 0; i < count; ++i) out->ptr[i] = i + 1;
}

void take_nums(tsuzuri_i64_buffer *out, int64_t count) { fill_nums(out, count); }
void give_bytes(tsuzuri_i64_buffer *out, int64_t count) { fill_nums(out, count); }

int64_t limit(int64_t people) {
    (void)people;
    int64_t value = 0;
    if (g_mode == 0) value = tz_size(g_path, g_path_len);
    else if (g_mode == 1) value = tz_grown_size(g_path, g_path_len);
    else value = tz_plain_take_sum(16);
    g_note = malloc(64);
    assert(g_note);
    strcpy(g_note, "note of the host");
    return value;
}

static void *writer(void *arg) {
    tsuzuri_string_buffer *text = arg;
    assert(text->len == 8);
    tsuzuri_free(text->ptr);
    return NULL;
}

void log_total(int64_t total) {
    tsuzuri_string_buffer text = { NULL, 0 };
    pthread_t thread;
    tz_line(&text, total);
    assert(pthread_create(&thread, NULL, writer, &text) == 0);
    assert(pthread_join(thread, NULL) == 0);
}

static void *cross_consumer(void *arg) {
    (void)arg;
    int64_t out = tz_sum_given(16);
    assert(out == 136);
    return NULL;
}

int64_t cross_take(int64_t total) {
    (void)total;
    pthread_t thread;
    assert(pthread_create(&thread, NULL, cross_consumer, NULL) == 0);
    assert(pthread_join(thread, NULL) == 0);
    return 0;
}

int main(int argc, char **argv) {
    const char *which = argv[1];
    tsuzuri_trap_info trap = { 0, 0 };
    int64_t result = 0;
    if (!strcmp(which, "b")) {
        for (int64_t people = 1; people >= 0; --people) {
            int32_t status = tsuzuri_try_mean(&trap, &result, 60, people);
            printf("people %lld: status %d\\n", (long long)people, status);
        }
        return 0;
    }
    if (!strcmp(which, "cross")) {
        for (int64_t people = 1; people >= 0; --people) {
            int32_t status = tsuzuri_try_cross_mean(&trap, &result, 60, people);
            printf("people %lld: status %d\\n", (long long)people, status);
        }
        return 0;
    }
    g_mode = !strcmp(which, "file") ? 0 : !strcmp(which, "vec") ? 1 : 2;
    for (int64_t people = 1; people >= 0; --people) {
        int32_t status = tsuzuri_try_share(&trap, &result, people);
        printf("people %lld: status %d\\n%s\\n", (long long)people, status, g_note);
        free(g_note);
        g_note = NULL;
    }
    return 0;
}
`);
    const extraLink = process.platform === "darwin" ? ["-framework", "CoreFoundation"] : [];
    for (const [label, flags] of [["O0", ["-O0"]], ["O3", ["-O3"]], ["fast", ["--backend", "fast"]]]) {
      const libObj = join(gc80Dir, `lib-${label}.o`);
      const plainObj = join(gc80Dir, `plain-${label}.o`);
      build(gc80Lib, ["--emit", "object", "--trap-mode", "return", ...flags, "--no-cache"], libObj);
      build(gc80Plain, ["--emit", "object", ...flags, "--no-cache"], plainObj);
      for (const [order, objs] of [["lib-first", [libObj, plainObj]], ["plain-first", [plainObj, libObj]]]) {
        const exe = join(gc80Dir, `gc80-${label}-${order}`);
        execute(clang, ["-std=c11", "-O1", "-pthread", `-I${gc80Dir}`, gc80Host, ...objs, ...extraLink, "-o", exe]);
        for (const mode of ["file", "vec", "extern"]) {
          assert.equal(execute(exe, [mode]).stdout, "people 1: status 0\nnote of the host\npeople 0: status 1\nnote of the host\n", `${label} ${order} ${mode}`);
        }
        for (const mode of ["b", "cross"]) {
          assert.equal(execute(exe, [mode]).stdout, "people 1: status 0\npeople 0: status 1\n", `${label} ${order} ${mode}`);
        }
      }
    }
    if (sanitizers) {
      const libObj = join(gc80Dir, "lib-O3.o");
      const plainObj = join(gc80Dir, "plain-O3.o");
      const asanExe = join(gc80Dir, "gc80-asan");
      execute(clang, ["-std=c11", "-O1", "-g", "-fsanitize=address", "-pthread", `-I${gc80Dir}`, gc80Host, libObj, plainObj, ...extraLink, "-o", asanExe]);
      for (const mode of ["file", "vec", "extern", "b", "cross"]) {
        execute(asanExe, [mode]);
      }
    }
    // net_tzroutine keeps 5 of 6 sized tzroutine spawns (indirect call in `@tz.abi.take` resolved;
    // the heaviest routine `$once.90.3` legitimately exceeds 128 KiB after GB07/GB09 sound accounting).
    const netLl = join(gc80Dir, "net.ll");
    build(join(repository, "tests/fixtures/net_tzroutine"), ["--emit", "llvm", "-O3"], netLl);
    const sizedCalls = (readFileSync(netLl, "utf8").match(/call .*@tsuzuri_tz_spawn_sized\(/g) ?? []).length;
    assert.equal(sizedCalls, 5, `net_tzroutine tsuzuri_tz_spawn_sized calls: ${sizedCalls}`);
  }

  console.log(`trap_return: 2 optimization levels x (object, counted object, linked IR, both mixed link orders with/without counting), ${sanitizers ? "4" : "2 (no sanitizers)"} runtime builds, ${sanitizers ? "4" : "2"} domain runtime builds, option errors, header`);
} finally {
  rmSync(root, { recursive: true, force: true });
}
