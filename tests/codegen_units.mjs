// PB07: a native -O0 executable is built from codegen units. The IR that the emitter makes is cut into units (one per
// module, and 16 buckets for the rest), the objects of the units are cached by content under <cache>/units, the units that
// the cache misses are compiled by a few parallel Clang processes, and the objects are linked once.
//
// A wrapper around TSUZURI_CLANG logs the unit files (u00012.ll) that reach Clang, so the checks count what was really
// compiled. The synthetic project of benchmarks/build/generate.mjs and its independent BigInt reference give the values.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { expectedOutput, moduleFiles, writeProject } from "../benchmarks/build/generate.mjs";
import { artifactFingerprint } from "../benchmarks/metrics.mjs";

const compiler = resolve(process.argv[2] ?? (process.platform === "win32" ? "target/release/tsuzuri.exe" : "target/release/tsuzuri"));
const windows = process.platform === "win32";
const exeExt = windows ? ".exe" : "";
const root = mkdtempSync(join(tmpdir(), "tsuzuri-units-"));
const findTool = (name) => {
  if (name && existsSync(name)) return resolve(name);
  const found = spawnSync(windows ? "where.exe" : "which", [name], { encoding: "utf8" });
  return found.status === 0 ? found.stdout.split(/\r?\n/)[0].trim() || name : name;
};
const realClang = findTool(process.env.TSUZURI_CLANG ?? "clang");
const MODULES = 8;
const cases = [];
const test = (name, body) => cases.push([name, body]);
// The checks that need an LLVM tool skip where it is missing, unless a CI toolchain (LLVM_PREFIX) turns a skip into a failure.
const strict = process.env.TSUZURI_UNITS_STRICT === "1" || Boolean(process.env.LLVM_PREFIX);
const dwarfdump = process.env.TSUZURI_DWARFDUMP ?? "llvm-dwarfdump";
const available = (program) => spawnSync(program, ["--version"], { stdio: "ignore" }).status === 0;
function skip(what, program) {
  assert.ok(!strict, `${what}: ${program} is required`);
  console.log(`codegen units: skipping ${what} (no ${program})`);
}
// What makes the symbols of the units local in an object: nmedit of Xcode, or an objcopy on ELF (Windows COFF only splits executables).
const canLocalize = !windows && (process.platform === "darwin" || [process.env.TSUZURI_OBJCOPY, "llvm-objcopy", "objcopy"].some((program) => program && available(program)));

let windowsWrapperBase = null;
if (windows) {
  const src = join(root, "clang-wrapper-src.c");
  windowsWrapperBase = join(root, "clang-wrapper-base.exe");
  writeFileSync(src, `#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <wchar.h>

static void write_utf8_line(const wchar_t *path, const char *line) {
    size_t len = strlen(line);
    char *buf = (char *)HeapAlloc(GetProcessHeap(), 0, len + 2);
    if (!buf) return;
    memcpy(buf, line, len);
    buf[len] = '\\n';
    buf[len + 1] = 0;
    for (int attempt = 0; attempt < 200; attempt++) {
        HANDLE h = CreateFileW(path, FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
        if (h != INVALID_HANDLE_VALUE) {
            DWORD written = 0;
            WriteFile(h, buf, (DWORD)(len + 1), &written, NULL);
            CloseHandle(h);
            break;
        }
        Sleep(2);
    }
    HeapFree(GetProcessHeap(), 0, buf);
}

int wmain(int argc, wchar_t **argv) {
    wchar_t self[MAX_PATH * 4], cfg[MAX_PATH * 4];
    GetModuleFileNameW(NULL, self, MAX_PATH * 4);
    swprintf(cfg, MAX_PATH * 4, L"%ls.cfg", self);
    FILE *f = _wfopen(cfg, L"rb");
    if (!f) return 127;
    char buf[16384];
    size_t n = fread(buf, 1, sizeof(buf) - 1, f);
    fclose(f);
    buf[n] = 0;
    char *l1 = buf;
    char *nl1 = strchr(l1, '\\n'); if (!nl1) return 127; *nl1 = 0;
    char *l2 = nl1 + 1;
    char *nl2 = strchr(l2, '\\n'); if (!nl2) return 127; *nl2 = 0;
    char *l3 = nl2 + 1;
    char *nl3 = strchr(l3, '\\n'); if (nl3) *nl3 = 0;
    wchar_t real_clang[MAX_PATH * 4], units_log[MAX_PATH * 4], calls_log[MAX_PATH * 4];
    MultiByteToWideChar(CP_UTF8, 0, l1, -1, real_clang, MAX_PATH * 4);
    MultiByteToWideChar(CP_UTF8, 0, l2, -1, units_log, MAX_PATH * 4);
    MultiByteToWideChar(CP_UTF8, 0, l3, -1, calls_log, MAX_PATH * 4);

    wchar_t cap_dir[MAX_PATH * 4];
    DWORD cap_len = GetEnvironmentVariableW(L"TSUZURI_TEST_CAPTURE", cap_dir, MAX_PATH * 4);
    char json[32768]; int jp = 0;
    json[jp++] = '[';
    for (int i = 1; i < argc; i++) {
        char u8[4096];
        WideCharToMultiByte(CP_UTF8, 0, argv[i], -1, u8, sizeof(u8), NULL, NULL);
        size_t len = strlen(u8);
        if (len > 3 && strcmp(u8 + len - 3, ".ll") == 0) {
            const char *base = u8;
            for (const char *p = u8; *p; p++) if (*p == '/' || *p == '\\\\') base = p + 1;
            write_utf8_line(units_log, base);
            if (cap_len > 0 && base[0] == 'u' && strlen(base) == 9) {
                CreateDirectoryW(cap_dir, NULL);
                wchar_t bname[64], dst[MAX_PATH * 4];
                MultiByteToWideChar(CP_UTF8, 0, base, -1, bname, 64);
                swprintf(dst, MAX_PATH * 4, L"%ls\\\\%ls", cap_dir, bname);
                CopyFileW(argv[i], dst, FALSE);
            }
        }
        if (i > 1 && jp < 32000) json[jp++] = ',';
        if (jp < 32000) json[jp++] = '"';
        for (const char *p = u8; *p && jp < 32000; p++) {
            if (*p == '"' || *p == '\\\\') json[jp++] = '\\\\';
            json[jp++] = *p;
        }
        if (jp < 32000) json[jp++] = '"';
    }
    json[jp++] = ']'; json[jp] = 0;
    write_utf8_line(calls_log, json);

    const wchar_t *cmdline = GetCommandLineW();
    int in_q = 0;
    while (*cmdline) {
        if (*cmdline == L'"') in_q = !in_q;
        else if (!in_q && (*cmdline == L' ' || *cmdline == L'\\t')) break;
        cmdline++;
    }
    wchar_t full_cmd[32768];
    swprintf(full_cmd, 32768, L"\\"%ls\\"%ls", real_clang, cmdline);
    STARTUPINFOW si = { sizeof(si) };
    PROCESS_INFORMATION pi = { 0 };
    if (!CreateProcessW(real_clang, full_cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) return 126;
    WaitForSingleObject(pi.hProcess, INFINITE);
    DWORD code = 1;
    GetExitCodeProcess(pi.hProcess, &code);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return (int)code;
}
`);
  const built = spawnSync(realClang, ["-O1", src, "-o", windowsWrapperBase], { encoding: "utf8" });
  if (built.status !== 0) throw new Error(`failed to build Windows clang wrapper: ${built.stderr}\n${built.stdout}`);
}

function execute(program, args, { env = {}, input = "", success = true, cwd } = {}) {
  const result = spawnSync(program, args, { encoding: "utf8", timeout: 300_000, env: { ...process.env, ...env }, input, cwd, maxBuffer: 64 * 1024 * 1024 });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}

let sequence = 0;
// A fresh directory with a project of MODULES modules (or the given files), a cache, and a Clang wrapper that logs the
// units it compiles.
function workspace(modules = MODULES, files = null) {
  const directory = join(root, `case-${++sequence}`);
  mkdirSync(directory);
  const project = join(directory, "project");
  if (files) {
    mkdirSync(project);
    for (const [name, text] of Object.entries(files)) writeFileSync(join(project, name), text);
  } else {
    writeProject(project, modules);
  }
  const log = join(directory, "units.log");
  const callsLog = join(directory, "calls.log");
  const wrapper = join(directory, windows ? "clang-wrapper.exe" : "clang-wrapper.mjs");
  if (windows) {
    copyFileSync(windowsWrapperBase, wrapper);
    writeFileSync(`${wrapper}.cfg`, `${realClang}\n${log}\n${callsLog}\n`);
  } else {
    // The wrapper logs the .ll files and the command line of every run, and copies the units (u00012.ll) into the directory
    // that TSUZURI_TEST_CAPTURE names, when it is set.
    writeFileSync(wrapper, `#!${process.execPath}
import { appendFileSync, copyFileSync, mkdirSync } from "node:fs";
import { basename, join } from "node:path";
import { spawnSync } from "node:child_process";
const args = process.argv.slice(2);
for (const argument of args) if (/\\.ll$/.test(argument)) appendFileSync(${JSON.stringify(log)}, basename(argument) + "\\n");
appendFileSync(${JSON.stringify(callsLog)}, JSON.stringify(args) + "\\n");
const capture = process.env.TSUZURI_TEST_CAPTURE;
if (capture) {
  mkdirSync(capture, { recursive: true });
  for (const argument of args) if (/^u\\d{5}\\.ll$/.test(argument)) copyFileSync(argument, join(capture, argument));
}
const result = spawnSync(${JSON.stringify(realClang)}, args, { stdio: "inherit" });
process.exitCode = result.status ?? 1;
`);
    chmodSync(wrapper, 0o755);
  }
  const cache = join(directory, "cache");
  // The tests cut every build, however small; `auto` is tried by its own cases.
  const env = { TSUZURI_CACHE_DIR: cache, TSUZURI_CLANG: wrapper, TSUZURI_CODEGEN_UNITS: "split" };
  const space = {
    directory, project, cache, env, log, wrapper,
    // The unit files that Clang has compiled since the last call, and everything else it was given an .ll for.
    compiled() {
      const lines = existsSync(log) ? readFileSync(log, "utf8").split(/\r?\n/).filter(Boolean) : [];
      writeFileSync(log, "");
      return { units: lines.filter((line) => /^u\d{5}\.ll$/.test(line)), others: lines.filter((line) => !/^u\d{5}\.ll$/.test(line)) };
    },
    // The arguments of every Clang run since the last call.
    calls() {
      const lines = existsSync(callsLog) ? readFileSync(callsLog, "utf8").split(/\r?\n/).filter(Boolean) : [];
      writeFileSync(callsLog, "");
      return lines.map((line) => JSON.parse(line));
    },
    // The text of the units that the next build gives Clang (a build with the unit cache compiles only the units that miss it,
    // so the caller says --no-cache), in the order of the units.
    captured(build) {
      const capture = join(directory, `capture-${++sequence}`);
      const result = build(capture);
      const names = existsSync(capture) ? readdirSync(capture).filter((name) => /^u\d{5}\.ll$/.test(name)).sort() : [];
      return { result, units: names.map((name) => readFileSync(join(capture, name), "utf8")) };
    },
    build(args = [], { env: extra = {}, output = "program", success = true } = {}) {
      const file = windows && !output.includes(".") ? `${output}.exe` : output;
      const out = join(directory, file);
      const result = execute(compiler, ["build", project, "-O0", ...args, "-o", out], { env: { ...env, ...extra }, success });
      return { result, out };
    },
    unitEntries() {
      const units = join(cache, "units");
      return existsSync(units) ? readdirSync(units).filter((name) => /^[0-9a-f]{64}$/.test(name)).map((name) => join(units, name)) : [];
    },
  };
  space.compiled();
  space.calls();
  return space;
}

const run = (program, line) => {
  const res = execute(program, [], line === undefined ? {} : { input: `${line}\n` });
  return { ...res, stdout: res.stdout.replaceAll("\r\n", "\n") };
};
// Apple's linker writes a different UUID and signature into every executable, a single module included; every other byte is compared.
const sameBytes = (left, right) => assert.equal(artifactFingerprint(left), artifactFingerprint(right), `${left} and ${right} differ`);

// C1: the units and the single module give the same program, which gives the reference values.
test("C1 differential", () => {
  const space = workspace();
  const split = space.build(["--no-cache"], { output: "split" });
  const single = space.build(["--no-cache"], { output: "single", env: { TSUZURI_CODEGEN_UNITS: "single" } });
  const { units } = space.compiled();
  assert.ok(units.length > MODULES, `a build of ${MODULES} modules has more than ${MODULES} units: ${units.length}`);
  for (const line of ["12345", "", "綴り😀", "x".repeat(40)]) {
    const reference = expectedOutput(MODULES, line);
    for (const out of [split.out, single.out]) {
      const result = run(out, line);
      assert.equal(result.stdout, reference, `${out} ${JSON.stringify(line)}`);
    }
  }
});

// C2: two builds from units are the same bytes.
test("C2 determinism", () => {
  const space = workspace();
  const first = space.build(["--no-cache"], { output: "first" });
  const second = space.build(["--no-cache"], { output: "second" });
  sameBytes(first.out, second.out);
});

// C3: a build that takes most objects from the cache is the build that compiles everything.
test("C3 assembly from the cache", () => {
  const space = workspace();
  space.build([], { output: "cold" });
  const files = moduleFiles(3, { salt: 5 });
  for (const [name, text] of files) writeFileSync(join(space.project, name), text);
  const cached = space.build([], { output: "cached" });
  const fresh = space.build(["--no-cache"], { output: "fresh" });
  sameBytes(cached.out, fresh.out);
  assert.equal(run(cached.out, "12345").stdout, expectedOutput(MODULES, "12345", { index: 3, salt: 5 }));
});

// C4: only what an edit changes is compiled again.
test("C4 recompiled units", () => {
  const space = workspace();
  space.build([], { output: "cold" });
  const total = space.compiled().units.length;
  assert.ok(total > MODULES);
  // No change: the whole-build cache answers and no tool runs.
  space.build([], { output: "again" });
  assert.deepEqual(space.compiled(), { units: [], others: [] });
  // A different link and the same objects: the units come from the cache.
  space.build(["--strip"], { output: "stripped" });
  assert.deepEqual(space.compiled(), { units: [], others: [] });
  // The body of one function of one module: that module's unit alone.
  for (const [name, text] of moduleFiles(4, { salt: 1 })) writeFileSync(join(space.project, name), text);
  const edited = space.build([], { output: "edited" });
  assert.equal(space.compiled().units.length, 1);
  assert.equal(run(edited.out, "12345").stdout, expectedOutput(MODULES, "12345", { index: 4, salt: 1 }));
  // The body of a lambda: the lambda is defined in the unit of the module that uses it, so that unit alone.
  const file = join(space.project, "Module1.tz");
  const text = readFileSync(file, "utf8");
  assert.ok(text.includes("let add = \\value -> value + offset\n"));
  writeFileSync(file, text.replaceAll("let add = \\value -> value + offset\n", "let add = \\value -> value + offset + 0\n"));
  const lambda = space.build([], { output: "lambda" });
  assert.equal(space.compiled().units.length, 1, `of ${total} units for a lambda`);
  assert.equal(run(lambda.out, "12345").stdout, expectedOutput(MODULES, "12345", { index: 4, salt: 1 }));
});

// C5: a damaged entry of the unit cache is compiled again.
test("C5 damaged entry", () => {
  const space = workspace();
  space.build([], { output: "cold" });
  const total = space.compiled().units.length;
  const entries = space.unitEntries();
  assert.equal(entries.length, total, "one entry per unit");
  writeFileSync(join(entries[0], "artifact"), "corrupt");
  const rebuilt = space.build(["--strip"], { output: "rebuilt" });
  assert.equal(space.compiled().units.length, 1);
  assert.equal(run(rebuilt.out, "12345").stdout, expectedOutput(MODULES, "12345"));
  // The entry is whole again: with the whole-build entries gone, every unit comes from the cache.
  for (const name of readdirSync(space.cache)) if (/^[0-9a-f]{64}$/.test(name)) rmSync(join(space.cache, name), { recursive: true });
  const more = space.build([], { output: "again" });
  assert.deepEqual(space.compiled(), { units: [], others: [] });
  assert.equal(run(more.out, "12345").stdout, expectedOutput(MODULES, "12345"));
});

// C6: which builds are cut into units, and which options keep working.
test("C6 eligibility", () => {
  const space = workspace(3);
  const units = (args, env = {}) => {
    const { out } = space.build(["--no-cache", ...args], { env, output: "program" });
    const count = space.compiled().units.length;
    assert.equal(run(out, "12345").stdout, expectedOutput(3, "12345"), args.join(" "));
    return count;
  };
  assert.ok(units([]) > 3, "-O0 is split");
  assert.ok(units(["--strip"]) > 3, "--strip is split");
  assert.ok(units(["--cpu", "native"]) > 3, "--cpu native is split");
  assert.ok(units(["--allocator", "small"]) > 3, "--allocator small is split");
  assert.ok(units(["--trap-info"]) > 3, "--trap-info is split");
  assert.ok(units(["-g"]) > 3, "-g is split");
  assert.equal(units([], { TSUZURI_CODEGEN_UNITS: "single" }), 0, "TSUZURI_CODEGEN_UNITS=single");
  assert.equal(units([], { TSUZURI_CODEGEN_UNITS: "auto" }), 0, "a small program stays one unit under auto");
  // The default is one module: unset and empty (`env` overrides the `split` of the workspace; undefined removes it).
  assert.equal(units([], { TSUZURI_CODEGEN_UNITS: "" }), 0, "an empty TSUZURI_CODEGEN_UNITS is the default, one module");
  assert.equal(units([], { TSUZURI_CODEGEN_UNITS: undefined }), 0, "an unset TSUZURI_CODEGEN_UNITS is the default, one module");
  assert.ok(units([], { TSUZURI_CODEGEN_UNITS: "split" }) > 3, "TSUZURI_CODEGEN_UNITS=split");
  for (const optimization of ["-O1", "-O2", "-O3"]) {
    const out = join(space.directory, `optimized${exeExt}`);
    execute(compiler, ["build", space.project, optimization, "--no-cache", "-o", out], { env: space.env });
    assert.equal(space.compiled().units.length, 0, optimization);
    assert.equal(run(out, "12345").stdout, expectedOutput(3, "12345"));
  }
  // An object is cut where the machine can make symbols local again; the other outputs are one module.
  const objSpace = windows ? workspace(0, OBJECT_PROGRAMS.p1) : space;
  const object = join(objSpace.directory, "output.o");
  execute(compiler, ["build", objSpace.project, "-O0", "--emit", "object", "--no-cache", "-o", object], { env: objSpace.env });
  assert.equal(objSpace.compiled().units.length > 0, canLocalize, "--emit object is split where symbols can be made local");
  execute(compiler, ["build", objSpace.project, "-O3", "--emit", "object", "--no-cache", "-o", object], { env: objSpace.env });
  assert.equal(objSpace.compiled().units.length, 0, "--emit object -O3");
  for (const emit of ["llvm", "shared", ...(windows ? [] : ["bitcode"])]) {
    // A shared library and bitcode need an export, which this project has not.
    const exported = emit === "llvm" ? space : workspace(0, OBJECT_PROGRAMS.p1);
    const outExt = emit === "shared" ? (windows ? "dll" : process.platform === "darwin" ? "dylib" : "so") : emit;
    execute(compiler, ["build", exported.project, "-O0", "--emit", emit, "--no-cache", "-o", join(exported.directory, `output.${outExt}`)], { env: exported.env });
    assert.equal(exported.compiled().units.length, 0, `--emit ${emit}`);
  }
});

test("C6 invalid setting", () => {
  const space = workspace(2);
  for (const value of ["x", "Single", "1"]) {
    const result = space.build([], { env: { TSUZURI_CODEGEN_UNITS: value }, success: false }).result;
    assert.equal(result.status, 1, value);
    assert.match(result.stderr, /E2000/);
    assert.match(result.stderr, new RegExp(`invalid TSUZURI_CODEGEN_UNITS value '${value}'; use 'auto', 'single' or 'split'`));
  }
  assert.equal(space.build([], { env: { TSUZURI_CODEGEN_UNITS: "" } }).result.status, 0);
});

// `auto` cuts a build only when its IR is large enough for the units to pay: 16 MB (the first build of fewer modules is
// slower from units by more than an edit of one module saves within a few rebuilds). Unset and empty never cut.
test("C6 auto threshold", () => {
  const small = workspace(3);
  small.build(["--no-cache"], { env: { TSUZURI_CODEGEN_UNITS: "auto" } });
  assert.equal(small.compiled().units.length, 0);
  // 620 modules are 17.0 MB of IR (about 26.8 KB a module since PB33; 480 modules are 13.2 MB now).
  const large = workspace(620);
  const { out } = large.build(["--no-cache"], { env: { TSUZURI_CODEGEN_UNITS: "auto" } });
  assert.ok(large.compiled().units.length > 620, "a large program is cut under auto");
  assert.equal(run(out, "12345").stdout, expectedOutput(620, "12345"));
  const slightly = workspace(300);
  slightly.build(["--no-cache"], { env: { TSUZURI_CODEGEN_UNITS: "auto" } });
  assert.equal(slightly.compiled().units.length, 0, "a program below the threshold is one module under auto");
  for (const value of [undefined, ""]) {
    large.build(["--no-cache"], { env: { TSUZURI_CODEGEN_UNITS: value } });
    assert.equal(large.compiled().units.length, 0, `the default (${JSON.stringify(value)}) is one module, however large`);
  }
});

// C7: the public symbols of the executable are the same. A symbol is public when a link or a loader can see it: the global
// symbols of a Mach-O executable (ld64 makes the hidden ones local), and the global symbols with default visibility of an ELF
// executable (GNU ld keeps the units' hidden definitions in the symbol table as GLOBAL HIDDEN, and `strip` removes them).
test("C7 public symbols", () => {
  const space = workspace();
  const split = space.build(["--no-cache"], { output: "split" });
  const single = space.build(["--no-cache"], { output: "single", env: { TSUZURI_CODEGEN_UNITS: "single" } });
  if (windows) {
    const nm = findTool(process.env.TSUZURI_NM ?? "llvm-nm");
    if (!available(nm)) return skip("COFF symbol check", nm);
    // PE executables do not export non-dllexport COFF symbols; llvm-objdump verifies no unit symbol is exported.
    const objdump = findTool(process.env.TSUZURI_OBJDUMP ?? "llvm-objdump");
    if (available(objdump)) {
      for (const out of [split.out, single.out]) {
        const headers = execute(objdump, ["--private-headers", out]).stdout;
        assert.ok(!/tz\.(fn|unit|apply)/.test(headers), `${out} exports unit symbols: ${headers}`);
      }
    }
    return;
  }
  const symbols = (program, visibility = "DEFAULT") => {
    if (process.platform === "darwin") {
      const result = execute("nm", ["-gU", program]);
      return result.stdout.split("\n").filter(Boolean).map((line) => line.trim().split(/\s+/).at(-1)).sort();
    }
    return execute("readelf", ["-sW", program]).stdout.split("\n").map((line) => line.trim().split(/\s+/))
      .filter((fields) => /^\d+:$/.test(fields[0]) && fields[4] !== "LOCAL" && fields[6] !== "UND" && fields[5] === visibility && fields[7])
      .map((fields) => fields[7]).sort();
  };
  const expected = symbols(single.out);
  assert.ok(expected.length > 0);
  assert.deepEqual(symbols(split.out), expected);
  assert.ok(!symbols(split.out).some((name) => /tz\.(fn|unit|apply)/.test(name)), "no unit symbol is public");
  if (process.platform !== "darwin") {
    // What else the symbol table shows is hidden, and only what the units made global to the link.
    const before = symbols(single.out, "HIDDEN");
    const extra = symbols(split.out, "HIDDEN").filter((name) => !before.includes(name));
    assert.ok(extra.every((name) => /^tz\./.test(name)), extra.join(" "));
    assert.deepEqual(before.filter((name) => !symbols(split.out, "HIDDEN").includes(name)), []);
  }
});

// The objects of the units: a function is private to the program, a constant is local to its unit.
test("C7 object symbols", () => {
  const space = workspace(3);
  space.build([], { output: "program" });
  const entries = space.unitEntries();
  assert.ok(entries.length > 3);
  let functions = 0;
  for (const entry of entries) {
    const object = join(entry, "artifact");
    if (windows) {
      const nm = findTool(process.env.TSUZURI_NM ?? "llvm-nm");
      if (!available(nm)) return skip("COFF unit symbol check", nm);
      const lines = execute(nm, ["--defined-only", object]).stdout.split(/\r?\n/).filter(Boolean);
      for (const line of lines) {
        if (/tz\.fn\.Module/.test(line)) functions++;
        assert.ok(!/\btz\.unit\./.test(line) || /\b[dbtr]\b/.test(line), `${line} in ${object}`);
      }
    } else if (process.platform === "darwin") {
      const lines = execute("nm", ["-m", object]).stdout.split("\n").filter(Boolean);
      for (const line of lines) {
        const match = /(\S.*?) (_tz\.\S+)$/.exec(line);
        // An undefined symbol carries no visibility in a Mach-O object; the definition says whether it is hidden.
        if (!match || /\(undefined\)/.test(line)) continue;
        assert.ok(/private external|non-external/.test(match[1]), `${line} in ${object}`);
        if (/_tz\.fn\.Module/.test(line)) { functions++; assert.match(line, /private external/); }
      }
      assert.ok(!lines.some((line) => /\bweak external\b.*_tz\./.test(line)), `${object}`);
    } else {
      const lines = execute("readelf", ["-sW", object]).stdout.split("\n");
      for (const line of lines) {
        const fields = line.trim().split(/\s+/);
        // A symbol with a name of the program: a global one (not a section or a local of the unit) that the unit defines.
        if (!/^\d+:$/.test(fields[0]) || fields[4] === "LOCAL" || fields[3] === "SECTION" || fields[6] === "UND") continue;
        if (!/^tz\./.test(fields.at(-1) ?? "") || fields.at(-1).startsWith("tz.unit")) continue;
        assert.equal(fields[5], "HIDDEN", `${line} in ${object}`);
        functions++;
      }
    }
  }
  assert.ok(functions > 0);
});

// C8: builds that run at the same time on one cache all succeed and make the same program.
test("C8 concurrent builds", async () => {
  const space = workspace();
  const builds = Array.from({ length: 4 }, (_, index) => new Promise((done, fail) => {
    const out = join(space.directory, `race-${index}${exeExt}`);
    const child = spawn(compiler, ["build", space.project, "-O0", "-o", out], { env: { ...process.env, ...space.env }, stdio: ["ignore", "pipe", "pipe"] });
    let stderr = "";
    child.stderr.on("data", (chunk) => { stderr += chunk; });
    child.on("error", fail);
    child.on("exit", (code) => (code === 0 ? done(out) : fail(new Error(stderr))));
  }));
  const outputs = await Promise.all(builds);
  for (const out of outputs.slice(1)) sameBytes(outputs[0], out);
  assert.equal(run(outputs[0], "12345").stdout, expectedOutput(MODULES, "12345"));
});

// A program that traps in the module that its input names: a line of N characters makes `A.divide` divide by N,
// `B.divide` by N - 1 and `C.divide` by N - 2.
const TRAP_FILES = {
  "Main.tz": `def main :: unit -> i32 = \\() ->
    let! line = IO.gets ()
    let text = Maybe.or "" line
    let n = String.len text as i64
    do! IO.puts (str (A.divide 100 n))
    do! IO.puts (str (B.divide 100 (n - 1)))
    do! IO.puts (str (C.divide 100 (n - 2)))
    0
`,
  "A.tz": "def divide :: i64 -> i64 -> i64 = \\a b -> a / b\n",
  "B.tz": "def divide :: i64 -> i64 -> i64 = \\a b -> a / b\n",
  "C.tz": "def divide :: i64 -> i64 -> i64 = \\a b -> a / b\n",
};
const outcome = (program, line) => {
  const result = spawnSync(program, [], { encoding: "utf8", input: `${line}\n` });
  assert.ifError(result.error);
  return {
    stdout: result.stdout.replaceAll("\r\n", "\n"),
    stderr: result.stderr.replaceAll("\r\n", "\n"),
    status: result.status,
    signal: result.signal,
  };
};
const trapMessage = (module, line = 1, column = 43) => new RegExp(`^trap: integer division by zero at .*${module}\\.tz:${line}:${column}$`, "m");

// C9: `--trap-info` is built from units too, with the same behavior and the same sites, and the numbers of the sites of
// one file do not change when another file is edited.
test("C9 trap information", () => {
  const space = workspace(0, TRAP_FILES);
  const split = space.build(["--trap-info", "--no-cache"], { output: "split" });
  assert.ok(space.compiled().units.length > 3, "--trap-info is split");
  const single = space.build(["--trap-info", "--no-cache"], { output: "single", env: { TSUZURI_CODEGEN_UNITS: "single" } });
  assert.equal(space.compiled().units.length, 0);
  for (const [line, module] of [["", "A"], ["x", "B"], ["xy", "C"], ["xyz", null]]) {
    const left = outcome(split.out, line);
    assert.deepEqual(left, outcome(single.out, line), JSON.stringify(line));
    if (module) {
      assert.match(left.stderr, trapMessage(module));
      assert.ok(left.signal !== null || left.status !== 0, "a trap ends the program with a signal or non-zero NTSTATUS");
    } else {
      assert.equal(left.status, 0);
    }
  }
  // The side tables name the same sites; only their numbers differ.
  const table = (out) => JSON.parse(readFileSync(`${out}.trap.json`, "utf8")).sites;
  const key = (site) => `${site.path}|${site.span.start}|${site.span.end}|${site.kind}`;
  assert.deepEqual(table(split.out).map(key).sort(), table(single.out).map(key).sort());
  assert.equal(new Set(table(split.out).map((site) => site.id)).size, table(split.out).length);
  const repeated = space.build(["--trap-info", "--no-cache"], { output: "repeated" });
  sameBytes(split.out, repeated.out);
  assert.deepEqual(readFileSync(`${repeated.out}.trap.json`), readFileSync(`${split.out}.trap.json`));
});

test("C9 trap sites keep their numbers across edits", () => {
  const space = workspace(0, TRAP_FILES);
  space.build(["--trap-info"], { output: "cold" });
  assert.ok(space.compiled().units.length > 3);
  // A function above `divide` moves every site of B: B's unit alone is compiled again.
  writeFileSync(join(space.project, "B.tz"), `def twice :: i64 -> i64 = \\x -> x + x\n\n${TRAP_FILES["B.tz"]}`);
  const edited = space.build(["--trap-info"], { output: "edited" });
  assert.equal(space.compiled().units.length, 1);
  assert.match(outcome(edited.out, "x").stderr, trapMessage("B", 3));
  assert.match(outcome(edited.out, "").stderr, trapMessage("A"));
  // The same for the file that calls the others.
  writeFileSync(join(space.project, "Main.tz"), `\n${TRAP_FILES["Main.tz"]}`);
  const moved = space.build(["--trap-info"], { output: "moved" });
  assert.equal(space.compiled().units.length, 1);
  assert.match(outcome(moved.out, "xy").stderr, trapMessage("C"));
  // What the cache gave is what a build of everything gives.
  const fresh = space.build(["--trap-info", "--no-cache"], { output: "fresh" });
  sameBytes(moved.out, fresh.out);
});

test("C9 run -O0", () => {
  const space = workspace(0, TRAP_FILES);
  const run = (line, env = {}) => execute(compiler, ["run", space.project, "-O0"], { env: { ...space.env, ...env }, input: `${line}\n`, success: false });
  const split = run("xyz");
  assert.equal(split.status, 0, split.stderr);
  assert.equal(split.stdout.replaceAll("\r\n", "\n"), "33\n50\n100\n");
  assert.ok(space.compiled().units.length > 3, "run -O0 is split");
  const trapped = run("xy");
  assert.equal(trapped.status, 1);
  assert.match(trapped.stderr, trapMessage("C"));
  const reference = run("xy", { TSUZURI_CODEGEN_UNITS: "single" });
  assert.deepEqual({ status: trapped.status, stdout: trapped.stdout, stderr: trapped.stderr }, { status: reference.status, stdout: reference.stdout, stderr: reference.stderr });
});

// C10: `-g` is built from units too: every unit has the debug information of its functions, which together are the
// functions of the single module, and an edit changes one unit.
test("C10 debug information", () => {
  const space = workspace();
  const split = space.build(["-g", "--no-cache"], { output: "split" });
  assert.ok(space.compiled().units.length > MODULES, "-g is split");
  const single = space.build(["-g", "--no-cache"], { output: "single", env: { TSUZURI_CODEGEN_UNITS: "single" } });
  for (const out of [split.out, single.out]) assert.equal(run(out, "12345").stdout, expectedOutput(MODULES, "12345"));
  // macOS keeps the DWARF in the file beside the executable, Linux in the executable, and Windows MSVC emits a PDB.
  const symbols = (out) => (process.platform === "darwin" ? `${out}.dwarf` : out);
  if (windows) {
    const pdbOf = (out) => out.replace(/\.exe$/i, ".pdb");
    if (existsSync(pdbOf(single.out))) {
      assert.ok(existsSync(pdbOf(split.out)) && readFileSync(pdbOf(split.out)).length > 0, "Windows -g split build emits PDB");
    }
  } else if (available(dwarfdump)) {
    const functions = (out) => {
      const info = execute(dwarfdump, ["--debug-info", symbols(out)]).stdout;
      return [...new Set(info.split("DW_TAG_subprogram").slice(1).map((part) => /DW_AT_name\s+\("([^"]*)"\)/.exec(part)?.[1]).filter(Boolean))].sort();
    };
    for (const out of [split.out, single.out]) execute(dwarfdump, ["--verify", symbols(out)]);
    const names = functions(single.out);
    assert.ok(names.some((name) => name.startsWith("Module0.")) && names.includes("Main.main"), names.join(" "));
    assert.deepEqual(functions(split.out), names);
  } else {
    skip("DWARF verification", dwarfdump);
  }
  // The same debug information from the same text. (The UUID that Apple's linker gives an executable, and the PDB GUID on
  // Windows, follow each link, so byte equality is checked only on ELF without dwarfdump.)
  const again = space.build(["-g", "--no-cache"], { output: "again" });
  if (!windows && available(dwarfdump)) {
    // The first line of a dump names the file.
    const dump = (out) => execute(dwarfdump, ["--debug-info", "--debug-line", symbols(out)]).stdout.split("\n").slice(1).join("\n");
    assert.equal(dump(again.out), dump(split.out));
  } else if (process.platform !== "darwin" && !windows) {
    sameBytes(split.out, again.out);
  }
  // An edit of one module changes the unit of that module, with its debug information, and nothing else.
  const edited = workspace();
  edited.build(["-g"], { output: "cold" });
  edited.compiled();
  for (const [name, text] of moduleFiles(2, { salt: 1 })) writeFileSync(join(edited.project, name), text);
  const rebuilt = edited.build(["-g"], { output: "edited" });
  assert.equal(edited.compiled().units.length, 1);
  assert.equal(run(rebuilt.out, "12345").stdout, expectedOutput(MODULES, "12345", { index: 2, salt: 1 }));
});

// C19 (PB23): `--debug-map` builds a macOS `-g` executable from units whatever the mode, links their objects from the
// unit cache, and leaves the DWARF there: the debug map of the executable names the entries, no dsymutil runs and no
// `.dwarf` is written. The whole-build entry is used only while the entries are the files that the executable names.
test("C19 --debug-map", () => {
  const space = workspace();
  const mapped = (args = [], options = {}) => space.build(["-g", "--debug-map", ...args], { output: "mapped", env: { TSUZURI_CODEGEN_UNITS: "single" }, ...options });
  if (process.platform !== "darwin") {
    assert.match(mapped([], { success: false }).result.stderr, /--debug-map requires a macOS executable \(--emit exe\)/);
    return;
  }
  assert.match(space.build(["--debug-map"], { success: false }).result.stderr, /--debug-map requires --debug-info \(-g\)/);
  const dsymutil = process.env.TSUZURI_DSYMUTIL ?? "dsymutil";
  // The objects that the debug map of an executable names, as dsymutil prints its symbol table.
  const objects = (out) => [...execute(dsymutil, ["-s", out]).stdout.matchAll(/\(N_OSO\s*\).*'(.*)'$/gm)].map((match) => match[1]);
  // The debug map names the `.o` hard link of each artifact (PB26), which a linker that tells objects by their extension takes.
  const entries = () => space.unitEntries().map((entry) => join(realpathSync(entry), "artifact.o")).sort();
  const sidecar = (out) => existsSync(`${out}.dwarf`);
  // Every object that the debug map names is an entry of the unit cache (a unit without functions has no DWARF, and the
  // linker leaves it out of the map).
  const kept = (out) => {
    const all = new Set(entries());
    const named = objects(out);
    assert.ok(named.length > MODULES, `${named.length} objects in the debug map`);
    for (const object of named) assert.ok(all.has(object) && existsSync(object), `${object} is not an entry of the unit cache`);
    return named.sort();
  };
  // The link of the units reads the list of their objects.
  const relinked = () => space.calls().some((args) => args.some((argument) => argument.endsWith("objects.rsp")));
  space.compiled();
  space.calls();

  const first = mapped();
  assert.ok(space.compiled().units.length > MODULES, "--debug-map is built from units without TSUZURI_CODEGEN_UNITS");
  assert.ok(!sidecar(first.out), "no .dwarf beside the executable");
  assert.equal(run(first.out, "12345").stdout, expectedOutput(MODULES, "12345"));
  const named = kept(first.out);

  // The build with a `.dwarf` reads the same units, and its DWARF is the DWARF of the objects.
  space.calls();
  const classic = space.build(["-g"], { output: "classic" });
  assert.equal(space.compiled().units.length, 0);
  assert.ok(sidecar(classic.out));
  if (available(dwarfdump)) {
    const functions = (files) => {
      const names = new Set();
      for (const file of files) {
        for (const part of execute(dwarfdump, ["--debug-info", file]).stdout.split("DW_TAG_subprogram").slice(1)) {
          const name = /DW_AT_name\s+\("([^"]*)"\)/.exec(part)?.[1];
          if (name) names.add(name);
        }
      }
      return [...names].sort();
    };
    const names = functions([`${classic.out}.dwarf`]);
    assert.ok(names.includes("Main.main"), names.join(" "));
    assert.deepEqual(functions(entries()), names);
  } else {
    skip("the DWARF of the unit objects", dwarfdump);
  }

  // Unchanged, the build is the whole-build entry: nothing is compiled or linked, and the objects are the same files.
  space.calls();
  const warm = mapped();
  assert.ok(!relinked() && space.compiled().units.length === 0, "an unchanged build is read from the cache");
  assert.ok(!sidecar(warm.out));
  assert.deepEqual(kept(warm.out), named);

  // A `.dwarf` of an earlier build at the same output would describe another executable: it goes, and comes back
  // with the build that writes one.
  const swap = (args) => space.build(["-g", ...args], { output: "swap" });
  assert.ok(sidecar(swap([]).out));
  assert.ok(!sidecar(swap(["--debug-map"]).out));
  assert.ok(sidecar(swap([]).out));

  // An entry that the unit cache lost: the executable in the whole-build cache names a file that is gone, so the
  // build compiles that unit and links again, and the build after that is read from the cache again.
  rmSync(join(named[0], ".."), { recursive: true });
  space.compiled();
  space.calls();
  const rebuilt = mapped();
  assert.equal(space.compiled().units.length, 1, "the lost unit is compiled again");
  assert.deepEqual(kept(rebuilt.out), named);
  assert.equal(run(rebuilt.out, "12345").stdout, expectedOutput(MODULES, "12345"));
  space.calls();
  mapped();
  assert.ok(!relinked(), "the build after the repair is read from the cache");
  // The same object at another time is another file to LLDB, which compares the time in the debug map.
  utimesSync(named[1], new Date(1_000_000_000_000), new Date(1_000_000_000_000));
  mapped();
  assert.ok(relinked(), "an object with another modification time links again");
  assert.equal(space.compiled().units.length, 0);
  space.calls();
  mapped();
  assert.ok(!relinked());

  // An edit compiles one unit; the other objects stay the files that they were.
  for (const [name, text] of moduleFiles(2, { salt: 1 })) writeFileSync(join(space.project, name), text);
  const edited = mapped();
  assert.equal(space.compiled().units.length, 1);
  assert.equal(kept(edited.out).filter((object) => !named.includes(object)).length, 1);
  assert.ok(!sidecar(edited.out));
  assert.equal(run(edited.out, "12345").stdout, expectedOutput(MODULES, "12345", { index: 2, salt: 1 }));

  // `--trap-info` numbers the sites as a build from units does, so its executable has a debug map as well.
  const traps = mapped(["--trap-info"], { output: "traps" });
  assert.ok(!sidecar(traps.out) && existsSync(`${traps.out}.trap.json`));
  kept(traps.out);

  // A build that cannot keep every object in the cache writes the `.dwarf`, as without the option.
  assert.ok(sidecar(mapped(["--no-cache"], { output: "uncached" }).out));
  // Above -O0 as well, also from the bitcode units of `--lto thin`, whose native objects the linker makes and drops.
  for (const [name, args] of [["optimized", ["-O1"]], ["thin", ["-O1", "--lto", "thin"]]]) {
    const out = join(space.directory, name);
    execute(compiler, ["build", space.project, ...args, "-g", "--debug-map", "-o", out], { env: space.env });
    assert.ok(sidecar(out), `${args.join(" ")} writes the .dwarf`);
  }
  // A link input may hold DWARF of its own, which the cache neither keeps nor watches.
  const source = join(space.directory, "extra.c");
  writeFileSync(source, "int tsuzuri_test_extra(int value) { return value + 1; }\n");
  const extra = join(space.directory, "extra.o");
  execute(realClang, ["-c", "-g", source, "-o", extra]);
  assert.ok(sidecar(mapped(["--link", extra], { output: "linked" }).out), "--link writes the .dwarf");
});

// A wasm32 module with exports in three files: `tz_run` divides in `A` and in `B`, `tz_lam` uses a lambda.
const WASM_FILES = {
  "Main.tz": `export def run :: i64 -> i64 -> i64
fn run a b = A.add_div a b + B.mul_div a b

export def lam :: i64 -> i64
fn lam n =
    let offset = n % 7
    let add = \\v -> v + offset
    add (add n)
`,
  "A.tz": "def add_div :: i64 -> i64 -> i64\nfn add_div a b = (a + 1) / b\n",
  "B.tz": "def mul_div :: i64 -> i64 -> i64\nfn mul_div a b = (a * 2) / b\n",
};

// The smallest executable that is cut into two units: `main` calls a function of `A`, so the entry `@main` is in the unit
// of `Main` (G62) and `A` is a unit of its own. The program exits with 0.
const TWO_UNITS = { "Main.tz": "def main :: unit -> i32 = \\() -> (A.add_div 7 1) as i32 - 8\n", "A.tz": WASM_FILES["A.tz"] };
const wasmLd = process.env.TSUZURI_WASM_LD ?? "wasm-ld";
const instantiate = (path) => {
  const module = new WebAssembly.Module(readFileSync(path));
  assert.deepEqual(WebAssembly.Module.imports(module), []);
  return new WebAssembly.Instance(module).exports;
};

// C11: a wasm32 module at -O0 is built from units, linked by wasm-ld with the runtime objects, and behaves like the module
// of a single unit, down to the site that a trap reports.
test("C11 wasm32", () => {
  if (!available(wasmLd)) return skip("wasm32 builds", wasmLd);
  const space = workspace(0, WASM_FILES);
  const build = (name, args = [], env = {}) => space.build(["--target", "wasm32", ...args], { output: `${name}.wasm`, env });
  const check = (path, traps) => {
    const exports = instantiate(path);
    assert.equal(exports.tz_run(7n, 2n), 11n);
    assert.equal(exports.tz_lam(10n), 16n);
    assert.throws(() => exports.tz_run(7n, 0n), WebAssembly.RuntimeError);
    if (!traps) return;
    const sites = JSON.parse(readFileSync(`${path}.trap.json`, "utf8")).sites;
    const site = sites.find((candidate) => candidate.id === exports.tsuzuri_trap_site());
    assert.equal(site?.kind, "integer division by zero");
    assert.match(site.path, /A\.tz$/);
  };
  for (const args of [[], ["--no-cache"], ["--trap-info"], ["--trap-info", "--no-cache"], ["--wasm-feature", "simd128"], ["-g"]]) {
    const split = build("split", args);
    assert.ok(space.compiled().units.length > 3, `${args.join(" ")} is split`);
    const single = build("single", args, { TSUZURI_CODEGEN_UNITS: "single" });
    assert.equal(space.compiled().units.length, 0);
    for (const built of [split, single]) check(built.out, args.includes("--trap-info"));
    if (args.includes("--trap-info")) {
      const table = (out) => JSON.parse(readFileSync(`${out}.trap.json`, "utf8")).sites;
      const key = (site) => `${site.path}|${site.span.start}|${site.span.end}|${site.kind}`;
      assert.deepEqual(table(split.out).map(key).sort(), table(single.out).map(key).sort());
    }
    // The same text gives the same module.
    const again = build("again", args);
    assert.deepEqual(readFileSync(again.out), readFileSync(split.out), args.join(" "));
  }
  // An edit of one file: that file's unit alone is compiled again, and wasm-ld links the module.
  const cached = workspace(0, WASM_FILES);
  const cold = cached.build(["--target", "wasm32", "--trap-info"], { output: "cold.wasm" });
  assert.ok(cached.compiled().units.length > 3);
  writeFileSync(join(cached.project, "B.tz"), `def twice :: i64 -> i64\nfn twice x = x + x\n\n${WASM_FILES["B.tz"]}`);
  const edited = cached.build(["--target", "wasm32", "--trap-info"], { output: "edited.wasm" });
  assert.equal(cached.compiled().units.length, 1);
  assert.equal(instantiate(edited.out).tz_run(7n, 2n), 11n);
  assert.ok(readFileSync(cold.out).length > 0);
});

// Two programs that each have a `Main.helper` and a `Mod.bump` that no host may see, and one export.
const OBJECT_PROGRAMS = {
  p1: { "Main.tz": "def helper :: i64 -> i64\nfn helper x = x + Mod.bump x\n\nexport def f1 :: i64 -> i64\nfn f1 x = helper x * 2\n", "Mod.tz": "def bump :: i64 -> i64\nfn bump x = x + 1\n" },
  p2: { "Main.tz": "def helper :: i64 -> i64\nfn helper x = x + Mod.bump x\n\nexport def f2 :: i64 -> i64\nfn f2 x = helper x * 3\n", "Mod.tz": "def bump :: i64 -> i64\nfn bump x = x + 2\n" },
};
// What an object makes visible to a link: its global symbols with their binding and visibility, without addresses.
function linkSymbols(object) {
  if (process.platform === "darwin") {
    return execute("nm", ["-m", object]).stdout.split("\n").filter((line) => line && !/ non-external /.test(line))
      .map((line) => line.replace(/^[0-9a-f]+ /, "")).sort();
  }
  return execute("readelf", ["-sW", object]).stdout.split("\n").map((line) => line.trim().split(/\s+/))
    .filter((fields) => /^\d+:$/.test(fields[0]) && fields[4] !== "LOCAL" && fields[7])
    .map((fields) => `${fields[4]} ${fields[5]} ${fields[6] === "UND" ? "UND" : "DEF"} ${fields[7]}`).sort();
}

// C12: a native object is made of units that a relocatable link joins; what the host sees is what the single module shows,
// and the names that were internal do not clash when two objects of two programs are linked into one program.
test("C12 native object", () => {
  if (!canLocalize) return skip("object builds", "objcopy");
  const programs = {};
  for (const [name, files] of Object.entries(OBJECT_PROGRAMS)) {
    const space = workspace(0, files);
    const build = (output, args = [], env = {}) => space.build(["--emit", "object", ...args], { output, env });
    const split = build(`${name}-split.o`, ["--no-cache"]);
    assert.ok(space.compiled().units.length > 2, `${name}: an object is split`);
    const single = build(`${name}-single.o`, ["--no-cache"], { TSUZURI_CODEGEN_UNITS: "single" });
    assert.equal(space.compiled().units.length, 0);
    assert.deepEqual(linkSymbols(split.out), linkSymbols(single.out), `${name}: the symbols the host sees`);
    for (const symbol of linkSymbols(split.out)) assert.ok(!/tz\.(fn|unit|apply)/.test(symbol), symbol);
    sameBytes(split.out, build(`${name}-again.o`, ["--no-cache"]).out);
    programs[name] = { space, split, single };
  }
  // Both objects define `tz.fn.Main.helper`: the units made it global to the link, and the object makes it local again.
  const host = join(root, "objects-host.c");
  writeFileSync(host, "#include <stdint.h>\nextern int64_t tz_f1(int64_t);\nextern int64_t tz_f2(int64_t);\nint main(void) { return tz_f1(1) == 6 && tz_f2(1) == 12 ? 0 : 1; }\n");
  for (const mode of ["split", "single"]) {
    const program = join(root, `objects-host-${mode}`);
    execute(realClang, [host, programs.p1[mode].out, programs.p2[mode].out, "-o", program]);
    execute(program, []);
  }
  // An edit of one file changes one unit, and the object still holds the same symbols.
  const { space } = programs.p1;
  writeFileSync(join(space.project, "Mod.tz"), "def bump :: i64 -> i64\nfn bump x = x + 3\n");
  space.build(["--emit", "object"], { output: "p1-edit.o" });
  space.compiled();
  writeFileSync(join(space.project, "Mod.tz"), "def bump :: i64 -> i64\nfn bump x = x + 4\n");
  const edited = space.build(["--emit", "object"], { output: "p1-edited.o" });
  assert.equal(space.compiled().units.length, 1);
  assert.deepEqual(linkSymbols(edited.out), linkSymbols(programs.p1.split.out));
});

// With the C runtime (tasks) merged in, and with trap information: the host sees the same, and runs the program.
test("C12 native object with the runtime", () => {
  if (!canLocalize) return skip("object builds", "objcopy");
  const fixture = resolve("tests/fixtures/debug_info");
  const files = { "Main.tz": readFileSync(join(fixture, "Main.tz"), "utf8") };
  const space = workspace(0, files);
  for (const args of [[], ["--trap-info"], ["--no-cache"]]) {
    const split = space.build(["--emit", "object", ...args], { output: "tasks-split.o" });
    assert.ok(space.compiled().units.length > 2, `${args.join(" ")} is split`);
    const single = space.build(["--emit", "object", ...args], { output: "tasks-single.o", env: { TSUZURI_CODEGEN_UNITS: "single" } });
    assert.deepEqual(linkSymbols(split.out), linkSymbols(single.out), args.join(" "));
    const host = join(root, "tasks-host.c");
    writeFileSync(host, "#include <stdint.h>\nextern int64_t tz_answer(int64_t);\nextern int64_t tz_parallel(void);\nint main(void) { return tz_answer(40) != 42 || tz_parallel() != 42; }\n");
    for (const built of [split, single]) {
      const program = join(root, "tasks-host");
      execute(realClang, [host, built.out, "-pthread", "-lm", "-o", program]);
      execute(program, []);
    }
  }
});

// W23: Anchor type descriptors share one address across split codegen units.
test("W23 Anchor across codegen units", () => {
  const files = {
    "A.tz": "record Boxed { count: i64, text: string }\ndef make :: i64 -> Anchor<Boxed>\nfn make n = Anchor.create (Boxed { count: n, text: \"ok\" })\n",
    "B.tz": "def read_count :: i64 -> i64\nfn read_count tok =\n    match Anchor.read (\\(b: ref A.Boxed) -> b.count) tok with\n    | Result.Ok v -> v\n    | Result.Error _ -> -1\n",
    "Main.tz": "def main :: unit -> i32 = \\() ->\n    let owner = A.make 42\n    let v = B.read_count (Anchor.token (ref owner))\n    if v == 42 then 0 else 1\n",
  };
  const space = workspace(0, files);
  const split = space.build(["--no-cache"], { output: "anchor-split" });
  assert.ok(space.compiled().units.length >= 3, "Anchor multi-module build is split");
  execute(split.out, []);
});

// PR53: closed-world dyn devirtualization compares slot adapter function addresses (not vtable
// addresses), so Dyn.of and dispatch callers in separate codegen units link and execute identically.
test("PR53 dyn devirtualization across codegen units", () => {
  const makeFiles = (sqOffset) => ({
    "Shapes.tt": "class Shape<'a> {\n    def area :: ref 'a -> i64\n}\n",
    "Maker.tz": `record Square { side: i64 }
record Rect { w: i64, h: i64 }
record Tri { b: i64, h: i64 }
instance Shapes.Shape<Square> { fn area s = s.side * s.side + ${sqOffset} }
instance Shapes.Shape<Rect> { fn area r = r.w * r.h }
instance Shapes.Shape<Tri> { fn area t = t.b * t.h / 2 }
def make_shape :: own i64 -> dyn Shapes.Shape
fn make_shape i =
    match i % 3 with
    | 0 -> Dyn.of (Square { side: i + 1 })
    | 1 -> Dyn.of (Rect { w: i + 1, h: i + 2 })
    | _ -> Dyn.of (Tri { b: i + 2, h: i + 4 })
`,
    "Caller.tz": `def total :: ref [dyn Shapes.Shape] -> i64
fn total items =
    let mut sum = 0i64
    for i in 0i64 ..= items.length - 1 do sum = sum + Shapes.Shape.area (ref items[i])
    sum
`,
    "Main.tz": `def main :: unit -> i32 = \\() ->
    let items = Array.init 9 Maker.make_shape
    let expected = 277 + 3 * ${sqOffset}
    if Caller.total (ref items) == expected then 0 else 1
`,
  });
  const space = workspace(0, makeFiles(0));
  const split = space.build(["--no-cache"], { output: "dyn-split" });
  assert.ok(space.compiled().units.length >= 4, "dyn multi-module build is split");
  const single = space.build(["--no-cache"], { output: "dyn-single", env: { TSUZURI_CODEGEN_UNITS: "single" } });
  assert.equal(space.compiled().units.length, 0);
  execute(split.out, []);
  execute(single.out, []);
  // Determinism across repeated split builds and correctness after editing one implementation body.
  sameBytes(split.out, space.build(["--no-cache"], { output: "dyn-split-again" }).out);
  space.build([], { output: "dyn-warm" });
  for (const [name, text] of Object.entries(makeFiles(5))) writeFileSync(join(space.project, name), text);
  const edited = space.build([], { output: "dyn-edited" });
  assert.ok(space.compiled().units.length >= 1);
  execute(edited.out, []);
});

// C13: the programs of examples/ behave the same from units and from one module: output, error output and exit status.
test("C13 examples", () => {
  const examples = resolve("examples");
  const out = join(root, "examples");
  mkdirSync(out);
  const space = workspace(0, { "Main.tz": "def main :: unit -> i32 = \\() -> 0\n" });
  let compared = 0;
  for (const name of readdirSync(examples).sort()) {
    const project = join(examples, name);
    if (!existsSync(join(project, "Main.tz"))) continue;
    const results = ["split", "single"].map((mode) => {
      const program = join(out, `${name}-${mode}${exeExt}`);
      const built = spawnSync(compiler, ["build", project, "-O0", "--no-cache", "-o", program], { encoding: "utf8", timeout: 300_000, env: { ...process.env, ...space.env, TSUZURI_CODEGEN_UNITS: mode } });
      assert.ifError(built.error);
      if (built.status !== 0) return { built: built.status, error: /error\[(E\d+)\]/.exec(built.stderr)?.[1] };
      const ran = spawnSync(program, [], { encoding: "utf8", timeout: 60_000, input: "" });
      return { built: 0, stdout: ran.stdout, stderr: ran.stderr, status: ran.status, signal: ran.signal };
    });
    assert.deepEqual(results[0], results[1], `examples/${name}`);
    if (results[0].built === 0) compared++;
  }
  assert.ok(compared >= 6, `${compared} examples built and ran`);
});

// C14: the whole-build cache keeps the paths apart: a module that the units built is not what a build of one module is
// given (its bytes differ, the semantics do not), for every kind of build that can be cut.
test("C14 whole-build keys", () => {
  const kinds = [
    ["native executable", WASM_FILES, []],
    ["wasm32 module", WASM_FILES, ["--target", "wasm32"]],
    ...(canLocalize ? [["native object", OBJECT_PROGRAMS.p1, ["--emit", "object"]]] : []),
  ];
  for (const [name, files, args] of kinds) {
    if (name === "wasm32 module" && !available(wasmLd)) { skip("the wasm32 key", wasmLd); continue; }
    const project = name === "native executable" ? TWO_UNITS : files;
    const space = workspace(0, project);
    space.build(args, { output: "split.out" });
    assert.ok(space.compiled().units.length > 1, `${name} is cut`);
    space.build(args, { output: "single.out", env: { TSUZURI_CODEGEN_UNITS: "single" } });
    const { units, others } = space.compiled();
    assert.equal(units.length, 0, name);
    assert.ok(others.includes("module.ll"), `${name}: one module is compiled, not taken from the entry of the units`);
    // And back: the entry of the units is still there, and answers the same setting without a tool.
    space.build(args, { output: "again.out" });
    assert.deepEqual(space.compiled(), { units: [], others: [] }, `${name}: the same setting is a whole-build hit`);
  }
});

// A program that calls a function of a host object and needs the numeric runtime (a half-precision sum).
const HOST_PROGRAM = {
  "Main.tz": `extern def host_value :: i64 -> i64

def half_sum :: i64 -> i64 -> f16
fn half_sum left right = (left as f16) + (right as f16)

def main :: unit -> i32 = \\() ->
    do! IO.puts (host_value 4)
    do! IO.puts (half_sum 3 0 as i64 + 1)
    0
`,
};
const HALF_LIBRARY = { "Main.tz": "export def total :: i64 -> i64 -> i64\nfn total left right = ((left as f16) + (right as f16)) as i64\n" };
// The internal definitions of `ir` under names that are not the emitter's own (`tz.`): what one module has local and a unit would
// have global. The helpers of the numeric runtime that a build without runtime objects embeds are such (`power`, `decode`, ...).
function genericDefinitions(ir) {
  const names = new Set();
  for (const line of ir.split("\n")) {
    const match = /^\}?define (?:internal|private)\b[^@]*@([A-Za-z_][A-Za-z0-9_]*)\(/.exec(line);
    if (match) names.add(match[1]);
  }
  return [...names].sort();
}
const hostDefinitions = (names) => names.map((name, index) => `int64_t ${name}(int64_t value) { return value + ${index}; }`).join("\n");

// C15: a host object that defines the generic names of the numeric runtime links with the units. A unit makes what was internal
// hidden, and a hidden definition is still a global symbol of its object, where a name that a host or a library defines fails
// the link with a duplicate symbol (one module has them local); so the units give them names of the reserved kind (`tz.rt.power`).
test("C15 host symbols", () => {
  const space = workspace(0, HOST_PROGRAM);
  const ir = join(space.directory, "program.ll");
  execute(compiler, ["build", space.project, "-O0", "--emit", "llvm", "--no-cache", "-o", ir], { env: space.env });
  const generic = genericDefinitions(readFileSync(ir, "utf8"));
  assert.ok(generic.includes("power") && generic.includes("decode") && generic.length >= 10, `the numeric runtime has generic names: ${generic}`);
  const source = join(space.directory, "host.c");
  writeFileSync(source, `#include <stdint.h>\nint64_t tsuzuri_host_Main_host_value(int64_t value) { return value + 6; }\n${hostDefinitions(generic)}\n`);
  const host = join(space.directory, "host.o");
  execute(realClang, ["-c", source, "-o", host]);
  space.compiled();
  // The default build links the runtime objects; the others embed the numeric runtime, which is where the names are.
  for (const args of [[], ["--no-cache"], ["--trap-info"], ["-g"]]) {
    const label = args.join(" ") || "default";
    const split = space.build([...args, "--link", host], { output: "split" });
    assert.ok(space.compiled().units.length > 1, `${label} is split`);
    const single = space.build([...args, "--link", host], { output: "single", env: { TSUZURI_CODEGEN_UNITS: "single" } });
    for (const built of [split, single]) assert.equal(execute(built.out, []).stdout.replaceAll("\r\n", "\n"), "10\n4\n", `${label}: ${built.out}`);
  }
  // An object of the units, linked with a host that defines the same names: they are local in it, as in one module.
  if (canLocalize) {
    const library = workspace(0, HALF_LIBRARY);
    const main = join(library.directory, "host-main.c");
    writeFileSync(main, `#include <stdint.h>\nextern int64_t tz_total(int64_t, int64_t);\n${hostDefinitions(generic)}\nint main(void) { return tz_total(3, 4) == 7 ? 0 : 1; }\n`);
    const objects = {};
    for (const mode of ["split", "single"]) {
      objects[mode] = library.build(["--emit", "object", "--no-cache"], { output: `${mode}.o`, env: { TSUZURI_CODEGEN_UNITS: mode } }).out;
      assert.equal(library.compiled().units.length > 2, mode === "split", `an object is ${mode}`);
      const program = join(library.directory, `linked-${mode}`);
      execute(realClang, [main, objects[mode], "-lm", "-pthread", "-o", program]);
      execute(program, []);
    }
    assert.deepEqual(linkSymbols(objects.split), linkSymbols(objects.single), "the symbols the host sees");
    for (const symbol of linkSymbols(objects.split)) assert.ok(!/tz\.rt\./.test(symbol), symbol);
  } else {
    skip("object builds", "objcopy");
  }
  // A module for WebAssembly has the same units and the same names; wasm-ld links them with the runtime objects.
  if (available(wasmLd)) {
    const wasm = workspace(0, HALF_LIBRARY);
    for (const args of [["--no-cache"], ["--trap-info"]]) {
      const split = wasm.build(["--target", "wasm32", ...args], { output: "split.wasm" });
      assert.ok(wasm.compiled().units.length > 1, `${args} is split`);
      const single = wasm.build(["--target", "wasm32", ...args], { output: "single.wasm", env: { TSUZURI_CODEGEN_UNITS: "single" } });
      for (const built of [split, single]) assert.equal(instantiate(built.out).tz_total(3n, 4n), 7n, `${args}: ${built.out}`);
    }
  } else {
    skip("wasm32 builds", wasmLd);
  }
});

// C16: a TSUZURI_CLANG with a directory part (`./clang`, `toolchain/bin/clang`) is relative to the directory that the compiler runs in.
// The units are compiled in the directory of the units, so the path to the tool is made absolute first; one module never changes
// directory, so it always worked. The wrapper is run from its own directory, from the one above, and from the one in between.
test("C16 relative Clang", () => {
  // The workspace's wrapper (it logs the units it compiles), copied to toolchain/bin/clang-rel of the workspace.
  const relName = `clang-rel${exeExt}`;
  const withRelativeTool = (space) => {
    const tools = join(space.directory, "toolchain", "bin");
    mkdirSync(tools, { recursive: true });
    copyFileSync(space.wrapper, join(tools, relName));
    if (windows) copyFileSync(`${space.wrapper}.cfg`, join(tools, `${relName}.cfg`));
    else chmodSync(join(tools, relName), 0o755);
    return [[tools, `./${relName}`], [space.directory, `toolchain/bin/${relName}`], [join(space.directory, "toolchain"), `bin/${relName}`]];
  };
  const check = (space, kind, args, out, verify) => {
    for (const [cwd, path] of withRelativeTool(space)) {
      const label = `${kind} from ${cwd.slice(space.directory.length) || "."} with ${path}`;
      const env = { ...space.env, TSUZURI_CLANG: path };
      // One module never changed directory: this build shows that the tool is found from here.
      execute(compiler, ["build", space.project, "-O0", ...args, "--no-cache", "-o", out], { cwd, env: { ...env, TSUZURI_CODEGEN_UNITS: "single" } });
      assert.equal(space.compiled().units.length, 0, label);
      execute(compiler, ["build", space.project, "-O0", ...args, "--no-cache", "-o", out], { cwd, env });
      assert.ok(space.compiled().units.length > 2, `${label}: the units are compiled by the tool`);
      verify(out, label);
    }
  };
  const space = workspace(3);
  const executable = (out, label) => assert.equal(run(out, "12345").stdout, expectedOutput(3, "12345"), label);
  check(space, "native", [], join(space.directory, `relative${exeExt}`), executable);
  check(space, "trap info", ["--trap-info"], join(space.directory, `relative${exeExt}`), executable);
  check(space, "debug info", ["-g"], join(space.directory, `relative${exeExt}`), executable);
  if (canLocalize) check(space, "object", ["--emit", "object"], join(space.directory, "relative.o"), (out, label) => assert.ok(linkSymbols(out).length > 0, label));
  if (available(wasmLd)) {
    const wasm = workspace(0, WASM_FILES);
    check(wasm, "wasm32", ["--target", "wasm32"], join(wasm.directory, "relative.wasm"), (out) => assert.equal(instantiate(out).tz_run(7n, 2n), 11n));
  } else {
    skip("wasm32 builds", wasmLd);
  }
  // With the cache the tool is found as well, for the identity of the cache and for the compile of the units. This project needs no
  // C runtime: the runtime objects of a build with the cache are compiled in their own directory by a code path that the units do
  // not touch (it needs an absolute TSUZURI_CLANG, as it did before the units).
  const small = workspace(0, TWO_UNITS);
  const tools = join(small.directory, "toolchain", "bin");
  withRelativeTool(small);
  const cached = join(small.directory, `cached${exeExt}`);
  const env = { ...small.env, TSUZURI_CLANG: `./${relName}` };
  execute(compiler, ["build", small.project, "-O0", "-o", cached], { cwd: tools, env });
  const total = small.compiled().units.length;
  assert.ok(total > 1, `${total} units`);
  execute(compiler, ["build", small.project, "-O0", "--strip", "-o", cached], { cwd: tools, env });
  assert.equal(small.compiled().units.length, 0, `every one of ${total} units comes from the cache`);
  assert.equal(execute(cached, []).status, 0);
});

// PM09: the calls between the functions of one recursion are guaranteed tail calls (`musttail`), and a recursion of ten million calls
// runs in the stack of one call. The units must keep them: a `musttail` call stays directly before the `ret` of its value, and a
// callee that another unit defines is declared with the prototype of its definition. The groups below are cut over units on
// purpose: `A.even` and `B.odd`, and `C.ca`, `D.cb` and `E.cc`, are in different modules; `Lib.tick` is in its module and the
// instance of `Lib.tock` is generated, used by three modules, and placed in a bucket; `Lib.hop` and `Lib.skip` have two
// instances that the buckets hold; `One.local` and `Two.local` have a pair of local functions that the units keep as one;
// `P.ping` and `Q.pong` are in different modules and pass an owned record of 80 bytes that needs a drop, which the callee takes
// in memory: it is the memory of the parameter of the caller (PR64). Some function has a list literal, which gets lifetime markers.
const TAIL_FILES = {
  "A.tz": "def rec even :: i64 -> bool\nfn rec even n = if n == 0 then true else B.odd (n - 1)\n",
  "B.tz": "def rec odd :: i64 -> bool\nfn rec odd n = if n == 0 then false else A.even (n - 1)\n",
  "C.tz": "def rec ca :: i64 -> i64 -> i64\nfn rec ca n acc = if n == 0 then acc else D.cb (n - 1) (acc + 1)\n",
  "D.tz": "def rec cb :: i64 -> i64 -> i64\nfn rec cb n acc = if n == 0 then acc else E.cc (n - 1) (acc + 1)\n",
  "E.tz": "def rec cc :: i64 -> i64 -> i64\nfn rec cc n acc = if n == 0 then acc else C.ca (n - 1) (acc + 1)\n",
  "Own.tz": "record Cargo { a: Vec<i64>, b: Vec<i64>, c: Vec<i64>, n: i64 }\n\ndef make :: own i64 -> Cargo = \\n -> Cargo { a: Vec.of_array [1], b: Vec.of_array [2], c: Vec.of_array [3], n }\n",
  "P.tz": "def rec ping :: i64 -> own Own.Cargo -> i64\nfn rec ping n c = if n == 0 then c.n else Q.pong (n - 1) ({ c with n = c.n + 1 })\n",
  "Q.tz": "def rec pong :: i64 -> own Own.Cargo -> i64\nfn rec pong n c = if n == 0 then c.n else P.ping (n - 1) ({ c with n = c.n + 1 })\n",
  "Lib.tz": String.raw`def rec hop :: i64 -> own 'a -> 'a
def and skip :: i64 -> own 'a -> 'a
fn rec hop n x = if n == 0 then x else skip (n - 1) x
and skip n x = if n == 0 then x else hop (n - 1) x

def rec tick :: i64 -> i64 -> i64
def and tock :: i64 -> own 'a -> i64
fn rec tick n acc = if n == 0 then acc else tock (n - 1) (acc + 1)
and tock n _x = if n == 0 then 100 else tick (n - 1) 5
`,
  "One.tz": String.raw`def run :: i64 -> i64
fn run n = Lib.hop n 7 + Lib.tock n 7i64

def local :: i64 -> i64
fn local n =
    let rec ping = \k acc -> if k == 0 then acc else pong (k - 1) (acc + 1)
    and pong = \k acc -> if k == 0 then acc else ping (k - 1) (acc + 2)
    ping n 0

def frames :: i64 -> i64
fn frames n =
    let xs = [|n, n + 1, n + 2|]
    List.fold (\s v -> s + v) 0 xs + List.len xs
`,
  "Two.tz": String.raw`def run :: i64 -> i64
fn run n = Lib.skip n 9 + Lib.tock (n + 1) 9i64

def local :: i64 -> i64
fn local n =
    let rec ping = \k acc -> if k == 0 then acc else pong (k - 1) (acc + 1)
    and pong = \k acc -> if k == 0 then acc else ping (k - 1) (acc + 2)
    ping n 0
`,
};
const TAIL_EXPORTS = `export def tail_ring :: i64 -> i64
fn tail_ring n = if A.even n then 1 else 0

export def tail_cycle :: i64 -> i64
fn tail_cycle n = C.ca n 0

export def tail_generic :: i64 -> i64
fn tail_generic n = One.run n + Two.run n

export def tail_local :: i64 -> i64
fn tail_local n = One.local n + Two.local n

export def tail_ticks :: i64 -> i64
fn tail_ticks n = Lib.tick n 0

export def tail_frames :: i64 -> i64
fn tail_frames n = One.frames n

export def tail_cargo :: i64 -> i64
fn tail_cargo n = P.ping n (Own.make 0)
`;
const TAIL_NAMES = ["tail_ring", "tail_cycle", "tail_generic", "tail_local", "tail_ticks", "tail_frames", "tail_cargo"];
const TAIL_MAIN = String.raw`
def main :: unit -> i32 = \() ->
${TAIL_NAMES.map((name) => `    do! IO.puts (${name} 10000000)`).join("\n")}
    0
`;
// What the seven functions return for a depth of ten million: the parity, the depth, 107 + 14 (the generic groups end in `tock` at an
// even depth and in `tick` at an odd one), three times five million twice, the tick that ends at `tick 0 5`, 3n + 6, and the depth
// again (each of the ten million calls adds 1 to the record that `P.ping` and `Q.pong` pass in memory).
const TAIL_RESULTS = [1n, 10_000_000n, 121n, 30_000_000n, 5n, 30_000_006n, 10_000_000n];

// The result and the parameter types of a `define` or `declare` line, without the linkage words and the names of the parameters.
const LINKAGE_WORDS = new Set(["hidden", "internal", "private", "weak", "external", "dso_local", "default", "dllexport", "dllimport"]);
function prototypeOf(line) {
  const at = line.indexOf("@");
  const head = line.slice(0, at).trim().split(/\s+/).slice(1);
  while (head.length && LINKAGE_WORDS.has(head[0])) head.shift();
  let end;
  let name;
  if (line[at + 1] === '"') {
    end = line.indexOf('"', at + 2) + 1;
    name = line.slice(at + 2, end - 1);
  } else {
    end = at + 1;
    while (end < line.length && !/[\s(]/.test(line[end])) end++;
    name = line.slice(at + 1, end);
  }
  const open = line.indexOf("(", end);
  const pieces = [];
  let depth = 0;
  let start = open + 1;
  let close = open;
  for (let index = open; index < line.length; index++) {
    const character = line[index];
    if ("({[<".includes(character)) depth++;
    else if (")}]>".includes(character)) {
      if (--depth === 0) { close = index; break; }
    } else if (character === "," && depth === 1) {
      pieces.push(line.slice(start, index));
      start = index + 1;
    }
  }
  pieces.push(line.slice(start, close));
  const parameters = pieces.filter((piece) => piece.trim()).map((piece) => {
    const words = piece.trim().split(/\s+/);
    if (words.length > 1 && words.at(-1).startsWith("%")) words.pop();
    return words.join(" ");
  });
  return { name, result: head.join(" "), parameters };
}

// What the units (their texts, in order) hold of the guaranteed tail calls and the lifetime markers, checked as the cut must keep them:
// every `musttail` call is directly followed by the `ret` of its value; a callee that another unit defines is declared in the unit
// that calls it, with the result and the parameter types of its definition and as many parameters as the caller has; each unit declares
// a lifetime intrinsic once when it calls it, and never when it does not.
function tailCallReport(units) {
  const defined = new Map();
  units.forEach((text, unit) => {
    for (const line of text.split("\n")) if (line.startsWith("define ")) defined.set(prototypeOf(line).name, { unit, ...prototypeOf(line) });
  });
  const report = { calls: 0, across: 0, markers: 0, kinds: new Set() };
  units.forEach((text, unit) => {
    const lines = text.split("\n");
    const declarations = lines.filter((line) => line.startsWith("declare ")).map(prototypeOf);
    let caller = null;
    lines.forEach((line, index) => {
      if (line.startsWith("define ")) caller = prototypeOf(line);
      const at = line.indexOf("musttail call ");
      if (at < 0) return;
      report.calls++;
      const next = (lines[index + 1] ?? "").trim();
      assert.match(next, /^ret /, `unit ${unit}: the line after \`${line.trim()}\` is \`${next}\``);
      const value = /^\s*(%[\w.$]+) = /.exec(line)?.[1];
      if (value) assert.ok(next.includes(value), `unit ${unit}: \`${next}\` does not return ${value}`);
      const callee = /@("[^"]+"|[^\s(]+)\(/.exec(line.slice(at))[1].replace(/^"|"$/g, "");
      const definition = defined.get(callee);
      assert.ok(definition, `unit ${unit}: @${callee} is defined in no unit`);
      if (definition.unit === unit) return;
      report.across++;
      const declaration = declarations.find((candidate) => candidate.name === callee);
      assert.ok(declaration, `unit ${unit}: @${callee} is not declared`);
      assert.deepEqual({ result: declaration.result, parameters: declaration.parameters }, { result: definition.result, parameters: definition.parameters }, `unit ${unit}: @${callee}`);
      assert.equal(declaration.parameters.length, caller.parameters.length, `unit ${unit}: @${callee} is called from @${caller.name}`);
      report.kinds.add(callee.startsWith("tz.fn.$lambda") ? "lambda" : callee.includes("$mono.") ? "instance" : "function");
    });
    for (const which of ["start", "end"]) {
      const name = `@llvm.lifetime.${which}.p0(`;
      const calls = lines.filter((line) => line.includes("call void ") && line.includes(name)).length;
      const declares = lines.filter((line) => line.startsWith("declare ") && line.includes(name)).length;
      assert.equal(declares, calls > 0 ? 1 : 0, `unit ${unit}: the declarations of ${name}`);
      report.markers += calls;
    }
  });
  return report;
}

// C17: a native executable at -O0 whose recursion groups are cut over units runs a depth of ten million in constant stack, with
// the instructions that PM09 adds kept as they are, for the default, --no-cache, --trap-info (which adds an argument to every call)
// and -g (a line to each one) builds.
test("C17 guaranteed tail calls across units", () => {
  const space = workspace(0, { ...TAIL_FILES, "Main.tz": `${TAIL_EXPORTS}${TAIL_MAIN}` });
  const expected = TAIL_RESULTS.map((value) => `${value}\n`).join("");
  const single = space.build(["--no-cache"], { output: "single", env: { TSUZURI_CODEGEN_UNITS: "single" } });
  assert.equal(execute(single.out, []).stdout.replaceAll("\r\n", "\n"), expected, "one module");
  assert.equal(execute(space.build([], { output: "cached" }).out, []).stdout.replaceAll("\r\n", "\n"), expected, "default build");
  for (const [label, args] of [["--no-cache", ["--no-cache"]], ["--trap-info", ["--trap-info", "--no-cache"]], ["-g", ["-g", "--no-cache"]]]) {
    const { result, units } = space.captured((capture) => space.build(args, { output: "split", env: { TSUZURI_TEST_CAPTURE: capture } }));
    assert.ok(units.length > 10, `${label} is cut into ${units.length} units`);
    assert.equal(execute(result.out, []).stdout.replaceAll("\r\n", "\n"), expected, label);
    const report = tailCallReport(units);
    // The module cycles (5 calls), `tick` and the instance of `tock` (2), the two instances of `hop` and `skip` (2 when the buckets
    // differ), the local pair that the modules share, and `P.ping` and `Q.pong` (2), which pass the owned record in memory.
    assert.ok(report.calls >= 13, `${label}: ${report.calls} guaranteed calls`);
    assert.ok(report.across >= 9, `${label}: ${report.across} of them across units`);
    assert.ok(units.some((text) => /musttail call fastcc i64 @tz\.fn\.[PQ]\.p[io]ng\(i64 [^,]+, ptr %arg1[,)]/.test(text)), `${label}: the owned record goes in memory`);
    assert.ok(report.kinds.has("function") && report.kinds.has("instance"), `${label}: ${[...report.kinds]}`);
    assert.ok(report.markers > 0, `${label}: lifetime markers`);
  }
});

// The tail-call feature of WebAssembly (PM09). The module body is compiled with -mtail-call (-mno-tail-call without the feature), a
// runtime object with neither; the units get the arguments of the one module, so a unit built with the feature is not the unit built
// without it, even from the same text; and a recursion over units runs in constant stack, with `return_call`.
test("C18 wasm32 tail-call across units", () => {
  if (!available(wasmLd)) return skip("wasm32 builds", wasmLd);
  const space = workspace(0, { ...TAIL_FILES, "Main.tz": TAIL_EXPORTS });
  const exportsOf = (path) => {
    const instance = instantiate(path);
    return TAIL_NAMES.map((name) => instance[`tz_${name}`](10_000_000n));
  };
  for (const [label, extra] of [["", []], ["--trap-info", ["--trap-info"]], ["-g", ["-g"]]]) {
    const args = ["--target", "wasm32", "--wasm-feature", "tail-call", ...extra, "--no-cache"];
    const { result, units } = space.captured((capture) => space.build(args, { output: "split.wasm", env: { TSUZURI_TEST_CAPTURE: capture } }));
    assert.ok(units.length > 10, `${label} is cut into ${units.length} units`);
    assert.deepEqual(exportsOf(result.out), TAIL_RESULTS, `${label} wasm32 tail-call, units`);
    const report = tailCallReport(units);
    assert.ok(report.calls >= 13 && report.across >= 9 && report.kinds.has("instance") && report.markers > 0, `${label}: ${JSON.stringify({ ...report, kinds: [...report.kinds] })}`);
    const single = space.build(args, { output: "single.wasm", env: { TSUZURI_CODEGEN_UNITS: "single" } });
    assert.deepEqual(exportsOf(single.out), TAIL_RESULTS, `${label} wasm32 tail-call, one module`);
  }
  // Without the feature the IR has no `musttail`, and the units are compiled with -mno-tail-call.
  space.calls();
  const plain = space.captured((capture) => space.build(["--target", "wasm32", "--no-cache"], { output: "plain.wasm", env: { TSUZURI_TEST_CAPTURE: capture } }));
  assert.ok(plain.units.length > 10 && plain.units.every((text) => !text.includes("musttail")));
  assert.ok(space.calls().filter((args) => args.some((argument) => /^u\d{5}\.ll$/.test(argument))).every((args) => args.includes("-mno-tail-call") && !args.includes("-mtail-call")));

  // The arguments: with the feature every unit is compiled with the arguments of the one module (up to the -c), which has the flag
  // before and after, a runtime object has no flag of this kind, and the units of the two builds are not shared even where their
  // text is the same (the compile arguments are part of the key of a unit).
  const half = workspace(0, HALF_LIBRARY);
  const unitRuns = (calls) => calls.filter((args) => args.some((argument) => /^u\d{5}\.ll$/.test(argument)));
  const flagsOf = (args) => args.slice(0, args.indexOf("-c"));
  const texts = {};
  const compiledUnits = {};
  for (const [label, feature] of [["tail-call", ["--wasm-feature", "tail-call"]], ["plain", []]]) {
    const { units } = half.captured((capture) => half.build(["--target", "wasm32", ...feature], { output: `${label}.wasm`, env: { TSUZURI_TEST_CAPTURE: capture } }));
    texts[label] = units;
    const calls = half.calls();
    const runs = unitRuns(calls);
    assert.ok(runs.length > 0, label);
    const flag = label === "plain" ? "-mno-tail-call" : "-mtail-call";
    const other = label === "plain" ? "-mtail-call" : "-mno-tail-call";
    for (const args of runs) assert.ok(args.includes(flag) && !args.includes(other), `${label}: ${args.join(" ")}`);
    // What compiles a runtime object (and what only asks the tool for its version) has neither flag.
    for (const args of calls.filter((candidate) => candidate.includes("-c") && !unitRuns([candidate]).length)) {
      assert.ok(!args.includes("-mtail-call") && !args.includes("-mno-tail-call"), `a runtime object is compiled with ${args.join(" ")}`);
    }
    compiledUnits[label] = runs.reduce((total, args) => total + args.filter((argument) => /^u\d{5}\.ll$/.test(argument)).length, 0);
    // The one module is compiled with the same arguments up to the -c.
    half.build(["--target", "wasm32", ...feature, "--no-cache"], { output: `${label}-single.wasm`, env: { TSUZURI_CODEGEN_UNITS: "single" } });
    const module = half.calls().find((args) => args.some((argument) => argument.endsWith("module.ll")));
    assert.deepEqual(flagsOf(runs[0]), flagsOf(module), label);
  }
  // The same text from both builds: nothing of the first is a hit of the second, so every unit is compiled again.
  assert.deepEqual(texts["tail-call"], texts.plain, "the IR of the two builds is the same text");
  assert.equal(compiledUnits.plain, compiledUnits["tail-call"], "every unit of the second build is compiled, none is taken from the first");
  assert.equal(half.unitEntries().length, compiledUnits.plain + compiledUnits["tail-call"], "two entries for each text");
});

// The phases of TSUZURI_TIME_PASSES: the cut, the units, and the wait for Clang, which do not overlap.
// C20 (PB20): the object of a unit is keyed by the text of the unit and by the compile, never by the project. Two projects
// in different directories that use the same dependency package share the objects of its modules: the second project
// compiles no unit when its sources are the same, and the unit of its own module alone after an edit of that module.
// PR64: a function that gets an owned value of more than 64 bytes and gives it back in the storage of its argument, or that writes
// a large part of its result where its caller says, has parameters that its result type does not name. Another unit calls it with the
// prototype of its definition: every `call fastcc` of a function that some unit defines has as many arguments as that prototype has
// parameters, and a unit that does not define the callee declares it with the result and the parameter types of the definition.
function argumentCount(call) {
  const at = call.indexOf("@");
  let open;
  if (call[at + 1] === '"') open = call.indexOf('"', at + 2) + 1;
  else for (open = at + 1; open < call.length && call[open] !== "("; open++);
  let depth = 0;
  let count = 0;
  let empty = true;
  for (let index = open; index < call.length; index++) {
    const character = call[index];
    if ("({[<".includes(character)) depth++;
    else if (")}]>".includes(character)) {
      if (--depth === 0) break;
    } else if (character === "," && depth === 1) count++;
    else if (depth === 1 && /\S/.test(character)) empty = false;
  }
  return empty ? 0 : count + 1;
}
function callPrototypes(units) {
  const defined = new Map();
  units.forEach((text, unit) => {
    for (const line of text.split("\n")) if (line.startsWith("define ")) defined.set(prototypeOf(line).name, { unit, ...prototypeOf(line) });
  });
  const report = { calls: 0, across: 0, pointers: new Set() };
  units.forEach((text, unit) => {
    const lines = text.split("\n");
    const declarations = lines.filter((line) => line.startsWith("declare ")).map(prototypeOf);
    for (const line of lines) {
      const call = /\bcall fastcc /.exec(line);
      if (!call) continue;
      const rest = line.slice(call.index + call[0].length);
      const callee = /@("[^"]+"|[^\s(]+)\(/.exec(rest)?.[1]?.replace(/^"|"$/g, "");
      const definition = callee && defined.get(callee);
      if (!definition) continue;
      report.calls++;
      assert.equal(argumentCount(rest), definition.parameters.length, `unit ${unit}: ${line.trim()} calls @${callee} with the arguments of another prototype`);
      if (definition.unit === unit) continue;
      report.across++;
      const declaration = declarations.find((candidate) => candidate.name === callee);
      assert.ok(declaration, `unit ${unit}: @${callee} is not declared`);
      assert.deepEqual({ result: declaration.result, parameters: declaration.parameters }, { result: definition.result, parameters: definition.parameters }, `unit ${unit}: @${callee}`);
      if (definition.parameters.some((parameter) => /^ptr noalias noundef nonnull align \d+ dereferenceable\(\d+\)$/.test(parameter))) report.pointers.add(callee);
    }
  });
  return report;
}
const INPLACE_FILES = {
  "Lib.tz": String.raw`record Frame { left: Vec<i64>, right: Vec<i64>, size: i64, mark: i64, more: i64 }
def make :: i64 -> Frame
fn make k = Frame { left: Vec.of_array [k], right: Vec.of_array [k + 1], size: k, mark: 0, more: 0 }
def bump :: own Frame -> own i64 -> Frame
fn bump f k = { f with size = f.size + k; mark = f.mark + 1 }
def trade :: own Frame -> own Frame -> (Frame * Frame)
fn trade a b = (b, a)
def stamp :: own Frame -> (i64 * Frame)
fn stamp f = (f.size, bump f 1)
def spare :: own Frame -> (Frame * Frame)
fn spare f = (f, make 100)
def keep :: own 'a -> 'a
fn keep x = x
def rec grind :: own Frame -> own i64 -> Frame
fn rec grind f n = if n == 0 then f else grind (bump f n) (n - 1)
def total :: own Frame -> i64
fn total f = f.size * 1000 + f.mark * 100 + Vec.len (ref f.left) + Vec.len (ref f.right) * 10
`,
  "One.tz": String.raw`def run :: i64 -> (i64 * i64 * i64 * i64)
fn run n =
    let (a, b) = Lib.trade (Lib.make n) (Lib.make (n + 1))
    let (s, c) = Lib.stamp (Lib.bump a 5)
    let (d, e) = Lib.spare (Lib.keep c)
    (Lib.total d, s, Lib.total e, Lib.total (Lib.grind b 4))
`,
  "Two.tz": String.raw`def run :: i64 -> (i64 * i64 * i64 * i64)
fn run n =
    let (a, b) = Lib.trade (Lib.make n) (Lib.make (n + 1))
    let (s, c) = Lib.stamp (Lib.bump a 5)
    let (d, e) = Lib.spare (Lib.keep c)
    (Lib.total d, s + Lib.keep 0, Lib.total e, Lib.total (Lib.grind b 2))
`,
  "Main.tz": String.raw`def main :: unit -> i32 = \() ->
    let (a, b, c, d) = One.run 3
    let (e, f, g, h) = Two.run 5
    do! IO.puts a
    do! IO.puts b
    do! IO.puts c
    do! IO.puts d
    do! IO.puts e
    do! IO.puts f
    do! IO.puts g
    do! IO.puts h
    0
`,
};
// Worked out by hand: `trade` exchanges the frames of sizes 3 and 4 (5 and 6), `bump` adds 5 and `stamp` 1 (the marks are 2),
// `total` is size * 1000 + mark * 100 + 1 + 10, and `grind` adds 4, 3, 2, 1 (or 2, 1) to the size and 4 (or 2) to the mark.
const INPLACE_RESULTS = ["10211", "9", "100011", "13411", "12211", "11", "100011", "8211"];
test("PR64 in-place results across units", () => {
  const space = workspace(0, INPLACE_FILES);
  const expected = INPLACE_RESULTS.map((value) => `${value}\n`).join("");
  const single = space.build(["--no-cache"], { output: "single", env: { TSUZURI_CODEGEN_UNITS: "single" } });
  assert.equal(execute(single.out, []).stdout.replaceAll("\r\n", "\n"), expected, "one module");
  assert.equal(execute(space.build([], { output: "cached" }).out, []).stdout.replaceAll("\r\n", "\n"), expected, "default build");
  const { result, units } = space.captured((capture) => space.build(["--no-cache"], { output: "split", env: { TSUZURI_TEST_CAPTURE: capture } }));
  assert.ok(units.length > 4, `cut into ${units.length} units`);
  assert.equal(execute(result.out, []).stdout.replaceAll("\r\n", "\n"), expected, "units");
  const report = callPrototypes(units);
  assert.ok(report.across >= 8, `${report.across} calls across units`);
  for (const name of ["bump", "trade", "stamp", "spare", "grind"]) {
    assert.ok([...report.pointers].some((callee) => callee.startsWith(`tz.fn.Lib.${name}`)), `@tz.fn.Lib.${name} comes back in the storage of its argument: ${[...report.pointers]}`);
  }
});

test("C20 dependency units across projects", () => {
  const manifest = (path) => `[package]\nname = "app"\nversion = "0.1.0"\n\n[dependencies]\nsdk = { path = "${path}" }\n`;
  const main = (start) => `using Sdk

private def total :: i64u -> i64u = \\seed ->
    let mut sum = ${start}i64u
    sum = sum + Module0.run seed
    sum = sum + Module2.run seed
    sum

def main :: unit -> i32 = \\() ->
    let! line = IO.gets ()
    let text = Maybe.or "" line
    do! IO.puts (str (total (String.len text as i64u)))
    0
`;
  const space = workspace(0, { "Tsuzuri.toml": manifest("../sdk"), "Main.tz": main(0) });
  const sdk = join(space.directory, "sdk");
  mkdirSync(sdk);
  writeFileSync(join(sdk, "Tsuzuri.toml"), `[package]\nname = "sdk"\nversion = "0.1.0"\n`);
  for (let index = 0; index < 4; index++) for (const [name, text] of moduleFiles(index)) writeFileSync(join(sdk, name), text);
  const first = space.build([], { output: "first" });
  const total = space.compiled().units.length;
  assert.ok(total > 2, `the root and two modules of the dependency are more than 2 units: ${total}`);
  // The same root package, deeper in another directory.
  const second = join(space.directory, "other", "second");
  mkdirSync(second, { recursive: true });
  writeFileSync(join(second, "Tsuzuri.toml"), manifest("../../sdk"));
  writeFileSync(join(second, "Main.tz"), main(0));
  const build = (output) => {
    const out = join(space.directory, `${output}${exeExt}`);
    execute(compiler, ["build", second, "-O0", "-o", out], { env: space.env });
    return out;
  };
  const same = build("second");
  assert.deepEqual(space.compiled().units, [], "the same sources in another directory compile no unit");
  const sum = BigInt(run(first.out, "12345").stdout.trim());
  assert.equal(BigInt(run(same, "12345").stdout.trim()), sum);
  writeFileSync(join(second, "Main.tz"), main(5));
  const edited = build("edited");
  assert.equal(space.compiled().units.length, 1, `of ${total} units for an edit of the root`);
  assert.equal(BigInt(run(edited, "12345").stdout.trim()), BigInt.asUintN(64, sum + 5n));
});

test("time passes", () => {
  const space = workspace(3);
  const report = (env) => {
    const { result } = space.build(["--no-cache"], { env: { TSUZURI_TIME_PASSES: "1", ...env } });
    const line = result.stderr.trim().split("\n").at(-1);
    return JSON.parse(line);
  };
  const split = report({});
  const names = split.phases.map((phase) => phase.name);
  assert.ok(names.includes("split") && names.includes("units"), names.join(","));
  assert.ok(names.some((name) => name.startsWith("tool.")));
  const sum = split.phases.reduce((total, phase) => total + phase.ms, 0);
  assert.ok(sum <= split.total_ms + 1, `phases ${sum} ms exceed the total ${split.total_ms} ms`);
  const single = report({ TSUZURI_CODEGEN_UNITS: "single" });
  assert.ok(!single.phases.some((phase) => phase.name === "split" || phase.name === "units"));
});

// The cache: units are in their own directory, which leaves the whole-build entries where they were.
test("cache layout", () => {
  const space = workspace(3);
  space.build([], { output: "program" });
  const root = readdirSync(space.cache);
  const whole = root.filter((name) => /^[0-9a-f]{64}$/.test(name));
  assert.equal(whole.length, 1, "one whole-build entry");
  assert.ok(root.includes("units"));
  const entry = readdirSync(space.unitEntries()[0]).sort();
  assert.deepEqual(entry, ["artifact", "metadata.json"]);
});

// PB13: `--lto thin` splits `-O1`..`-O3` and `-Oz` native executables and wasm32 modules into cached bitcode units,
// recompiles only the edited module's bucket on an incremental edit, and populates `<cache>/thinlto/`.
test("PB13 --lto thin", () => {
  const space = workspace(6);
  const fullOut = join(space.directory, `full${exeExt}`);
  execute(compiler, ["build", space.project, "-O3", "--lto", "full", "-o", fullOut], { env: space.env });
  assert.equal(space.compiled().units.length, 0, "--lto full compiles one module");

  const thinOut = join(space.directory, `thin${exeExt}`);
  execute(compiler, ["build", space.project, "-O3", "--lto", "thin", "-o", thinOut], { env: space.env });
  const coldUnits = space.compiled().units.length;
  assert.ok(coldUnits > 6, `--lto thin splits into bitcode units: ${coldUnits}`);
  assert.equal(run(thinOut, "12345").stdout, expectedOutput(6, "12345"));
  assert.equal(run(thinOut, "12345").stdout, run(fullOut, "12345").stdout);
  assert.ok(existsSync(join(space.cache, "thinlto")), "<cache>/thinlto/ exists");

  for (const [name, text] of moduleFiles(2, { salt: 9 })) writeFileSync(join(space.project, name), text);
  const editedOut = join(space.directory, `thin-edited${exeExt}`);
  execute(compiler, ["build", space.project, "-O3", "--lto", "thin", "-o", editedOut], { env: space.env });
  assert.equal(space.compiled().units.length, 1, "editing one module recompiles only its ThinLTO unit");
  assert.equal(run(editedOut, "12345").stdout, expectedOutput(6, "12345", { index: 2, salt: 9 }));

  if (available(wasmLd)) {
    const wspace = workspace(0, WASM_FILES);
    const wThin = join(wspace.directory, "thin.wasm");
    execute(compiler, ["build", wspace.project, "--target", "wasm32", "-O3", "--lto", "thin", "-o", wThin], { env: wspace.env });
    assert.ok(wspace.compiled().units.length > 3, "wasm32 -O3 --lto thin splits into units");
    assert.equal(instantiate(wThin).tz_run(7n, 2n), 11n);
    assert.equal(instantiate(wThin).tz_lam(10n), 16n);
  }

  // PB49 D3(a): dominant modules (>= 64 KiB IR) get dedicated ThinLTO units so editing one
  // recompiles only 1 unit even with >8 modules; also record recompile count across the 64 KiB boundary.
  const domFiles = {};
  const makeBig = (salt, fnCount) => {
    const lines = [];
    for (let f = 0; f < fnCount; f++) {
      lines.push(
        `def step${f} :: i64 -> i64 = \\x ->`,
        `    let a = (x + ${f + salt}) * ${(f % 5) + 2}`,
        `    let b = (a ^ ${f * 13 + salt}) + (a / ${(f % 7) + 2})`,
        `    let c = (b * ${(f % 3) + 3}) - (x + ${f * 11})`,
        `    let d = (c ^ ${f * 17 + 1}) + (b / ${(f % 6) + 2})`,
        `    (d + c) / ${(f % 4) + 2}`,
      );
    }
    const sum = Array.from({ length: fnCount }, (_, f) => `step${f} (x + ${f})`).join(" + ");
    lines.push(`def total :: i64 -> i64 = \\x -> ${sum}`);
    return `${lines.join("\n")}\n`;
  };
  domFiles["BigA.tz"] = makeBig(3, 64);
  domFiles["BigB.tz"] = makeBig(7, 64);
  for (let i = 0; i < 8; i++) {
    domFiles[`Small${i}.tz`] = `def compute :: i64 -> i64 = \\x -> x * ${i + 3} + ${i + 1}\n`;
  }
  const smallSum = Array.from({ length: 8 }, (_, i) => `Small${i}.compute 19`).join(" + ");
  domFiles["Main.tz"] = `def main :: unit -> i32 = \\() ->\n    do! IO.puts (BigA.total 5 + BigB.total 7 + ${smallSum})\n    0\n`;
  const domSpace = workspace(0, domFiles);
  const domOut = join(domSpace.directory, `dom${exeExt}`);
  execute(compiler, ["build", domSpace.project, "-O3", "--lto", "thin", "-o", domOut], { env: domSpace.env });
  const domColdUnits = domSpace.compiled().units.length;
  // Small0..Small7 + Main occupy all 8 hashed buckets b.000..b.007 plus >=1 global bucket;
  // promoting BigA (>=64 KiB, collides with Small4) and BigB (>=64 KiB, collides with Main/Small7)
  // adds 2 dedicated units beyond the 8 hashed buckets (>= 11 units total).
  assert.ok(domColdUnits >= 11, `expected promoted dominant units in cold build: ${domColdUnits}`);
  const domBaseline = run(domOut).stdout;
  writeFileSync(join(domSpace.project, "BigA.tz"), makeBig(11, 64));
  execute(compiler, ["build", domSpace.project, "-O3", "--lto", "thin", "-o", domOut], { env: domSpace.env });
  assert.equal(domSpace.compiled().units.length, 1, "editing one promoted dominant module recompiles only 1 unit");
  assert.notEqual(run(domOut).stdout, domBaseline);
  // Editing Small4 (same hash bucket as BigA) must recompile only Small4's bucket, not BigA.
  const afterBigA = run(domOut).stdout;
  writeFileSync(join(domSpace.project, "Small4.tz"), `def compute :: i64 -> i64 = \\x -> x * 7 + 99\n`);
  execute(compiler, ["build", domSpace.project, "-O3", "--lto", "thin", "-o", domOut], { env: domSpace.env });
  assert.equal(domSpace.compiled().units.length, 1, "editing Small4 recompiles only its hashed bucket");
  assert.notEqual(run(domOut).stdout, afterBigA);
  // Threshold-crossing observation (PB49 Test Plan #3, non-gating): shrink BigA below 64 KiB (m.BigA -> b.007).
  writeFileSync(join(domSpace.project, "BigA.tz"), makeBig(11, 2));
  execute(compiler, ["build", domSpace.project, "-O3", "--lto", "thin", "-o", domOut], { env: domSpace.env });
  const crossingRecompiled = domSpace.compiled().units.length;
  console.log(`PB49 threshold-crossing observation: shrinking BigA below 64 KiB recompiled ${crossingRecompiled} unit(s)`);
  assert.ok(crossingRecompiled >= 1, `threshold-crossing recompiled ${crossingRecompiled} unit(s)`);
});

// C21 (PB26): `run -g -O0` builds the program from units and links their objects from the unit cache, as `build
// --debug-map` does (C19), so dsymutil runs only for the frames of a trap (tests/trap_backtrace.rs compares those frames
// with the ones of a `.dwarf`): none for a program that does not trap, with its units compiled or read from the unit cache
// (the temporary path of the program is in the key of a macOS `-g` build, so each run links again). Without the cache the
// build writes the `.dwarf`, as before.
test("C21 run -g links from the unit cache", () => {
  const space = workspace();
  // `run_tool` names the phase after the file stem of the tool.
  const dsymutil = `tool.${basename(process.env.TSUZURI_DSYMUTIL ?? "dsymutil").replace(/\.[^.]*$/, "")}`;
  const ran = (args = []) => {
    const result = execute(compiler, ["run", space.project, "-O0", "-g", ...args], { env: { ...space.env, TSUZURI_CODEGEN_UNITS: "single", TSUZURI_TIME_PASSES: "1" }, input: "12345\n" });
    const report = JSON.parse(result.stderr.split(/\r?\n/).find((line) => line.startsWith('{"time_passes"')));
    assert.equal(result.stdout, expectedOutput(MODULES, "12345"));
    return report.phases.map((phase) => phase.name);
  };
  if (process.platform !== "darwin") {
    assert.ok(!ran().includes(dsymutil));
    return;
  }
  space.compiled();
  for (const round of ["compiled", "from the unit cache"]) assert.ok(!ran().includes(dsymutil), `${round}: dsymutil ran`);
  assert.ok(space.compiled().units.length > MODULES, "the program is built from units without TSUZURI_CODEGEN_UNITS");
  assert.ok(ran(["--no-cache"]).includes(dsymutil));
});

let passed = 0;
// TSUZURI_UNITS_ONLY=<regular expression> runs the cases whose names match (a development aid).
const only = process.env.TSUZURI_UNITS_ONLY ? new RegExp(process.env.TSUZURI_UNITS_ONLY) : null;
// C22 (PB31): `test --index N -g -o PATH --debug-map` builds the runner of the test from units and links their objects
// from the unit cache, as `build --debug-map` does (C19): its debug map names the entries of the cache, and no `.dwarf`
// is written. Above -O0 nothing is built from units, and the runner writes the `.dwarf` as without the option.
test("C22 debug map of test runners", () => {
  const space = workspace();
  const main = join(space.project, "Main.tz");
  writeFileSync(main, `${readFileSync(main, "utf8")}\ntest "every module" =\n    let value = total 7\n    assert (value == value)\n`);
  const runner = (args, { output = "runner", env = {}, success = true } = {}) => {
    const out = join(space.directory, output);
    const result = execute(compiler, ["test", space.project, "--index", "0", "-g", ...args, "-o", out, "--json"], { env: { ...space.env, ...env }, success });
    return { result, out };
  };
  if (process.platform !== "darwin") {
    assert.match(runner(["--debug-map"], { success: false }).result.stderr, /--debug-map requires a macOS executable \(--emit exe\)/);
    return;
  }
  const dsymutil = process.env.TSUZURI_DSYMUTIL ?? "dsymutil";
  const objects = (out) => [...execute(dsymutil, ["-s", out]).stdout.matchAll(/\(N_OSO\s*\).*'(.*)'$/gm)].map((match) => match[1]);
  const sidecar = (out) => existsSync(`${out}.dwarf`);
  space.compiled();
  // Without TSUZURI_CODEGEN_UNITS the runner is built from units, and its debug map names entries of the unit cache.
  const first = runner(["--debug-map"], { env: { TSUZURI_CODEGEN_UNITS: "single" } });
  assert.ok(space.compiled().units.length > MODULES, "the runner is built from units");
  assert.ok(!sidecar(first.out), "no .dwarf beside the runner");
  const entries = new Set(space.unitEntries().map((entry) => join(realpathSync(entry), "artifact.o")));
  const named = objects(first.out);
  assert.ok(named.length > MODULES, `${named.length} objects in the debug map`);
  for (const object of named) assert.ok(entries.has(object), `${object} is not an entry of the unit cache`);
  assert.equal(execute(first.out, ["0"]).status, 0);
  // A `.dwarf` of an earlier runner at the same path describes another executable: it goes. The units come from the cache.
  assert.ok(sidecar(runner([]).out));
  space.compiled();
  assert.ok(!sidecar(runner(["--debug-map"]).out));
  assert.equal(space.compiled().units.length, 0, "the units of the runner come from the cache");
  // Above -O0 nothing is built from units: the runner writes the `.dwarf`, as without the option.
  assert.ok(sidecar(runner(["-O1", "--debug-map"], { output: "optimized" }).out));
  // Without a cache the runner is still built from units, linked from the temporary directory: dsymutil collects their
  // DWARF into the `.dwarf` before the directory goes, and the runner passes.
  const uncached = runner(["--debug-map"], { output: "uncached", env: { TSUZURI_CACHE_DIR: "" } });
  assert.ok(sidecar(uncached.out), "a runner whose units the cache cannot keep writes the .dwarf");
  assert.equal(execute(uncached.out, ["0"]).status, 0);
  if (available(dwarfdump)) {
    assert.match(execute(dwarfdump, ["--debug-info", `${uncached.out}.dwarf`]).stdout, /DW_AT_name\s+\("Main\.test@/);
  } else {
    skip("the DWARF of a runner built without the cache", dwarfdump);
  }
});

test("C23 entry facts invalidate callee unit when caller changes intersection", () => {
  const helper = `@inline(never)
def pick :: ref [i64] -> i64 -> i64
fn pick xs i = xs[i]
`;
  const main = (idxExpr) => `def main :: unit -> i32 = \\() ->
    let xs = [10, 20, 30]
    let k = ${idxExpr}
    let v = if k >= 0 && k < xs.length then Helper.pick (ref xs) k else 0
    do! IO.puts (str v)
    0
`;
  const space = workspace(0, { "Helper.tz": helper, "Main.tz": main("1") });
  // Initial build: Helper.pick is proven in bounds from Main's single call site.
  const firstUnits = space.captured((capture) => space.build([], { output: "first", env: { TSUZURI_TEST_CAPTURE: capture } }));
  assert.ok(firstUnits.units.some((text) => /define [^\n]*@tz\.fn\.Helper\.pick\(/.test(text) && !text.includes("@llvm.trap")), "proven Helper.pick omits trap");
  space.compiled();
  // Edit Main without changing the proven intersection (still inside `k >= 0 && k < xs.length`):
  // Helper's unit stays cached and is NOT recompiled.
  writeFileSync(join(space.project, "Main.tz"), main("2"));
  space.build([], { output: "same" });
  const sameCompiled = space.compiled().units;
  assert.ok(sameCompiled.length >= 1, "Main recompiles");
  assert.equal(sameCompiled.length, 1, `only Main should recompile when intersection is unchanged, got ${sameCompiled.length}`);
  // Edit Main to add an unchecked call site: Helper.pick's entry fact disappears, so Helper's unit recompiles.
  const widenedMain = `def main :: unit -> i32 = \\() ->
    let xs = [10, 20, 30]
    let! line = IO.gets ()
    let k = String.len (Maybe.or "1" line)
    let v = (if k >= 0 && k < xs.length then Helper.pick (ref xs) k else 0) + Helper.pick (ref xs) (k - 1)
    do! IO.puts (str v)
    0
`;
  writeFileSync(join(space.project, "Main.tz"), widenedMain);
  const widened = space.captured((capture) => space.build([], { output: "widened", env: { TSUZURI_TEST_CAPTURE: capture } }));
  const recompiled = widened.units.filter((text) => /define [^\n]*@tz\.fn\.Helper\.pick\(/.test(text));
  assert.equal(recompiled.length, 1, "Helper unit must recompile when caller widens intersection");
  assert.ok(recompiled[0].includes("@llvm.trap"), "widened Helper.pick restores bounds trap");
  const uncached = space.build(["--no-cache"], { output: "uncached", env: { TSUZURI_CODEGEN_UNITS: "single" } });
  const a = execute(widened.result.out, [], { input: "ab\n" });
  const b = execute(uncached.out, [], { input: "ab\n" });
  assert.equal(a.stdout, b.stdout, "cached split and uncached single produce identical output");
  const widenedBytes = space.captured((capture) => space.build(["--no-cache"], { output: "widened-nocache", env: { TSUZURI_TEST_CAPTURE: capture } }));
  assert.deepEqual(
    widenedBytes.units.filter((text) => /define [^\n]*@tz\.fn\.Helper\.pick\(/.test(text)),
    recompiled,
    "Helper unit IR matches --no-cache build byte-for-byte",
  );
});

try {
  for (const [name, body] of cases) {
    if (only && !only.test(name)) continue;
    try {
      await body();
      passed++;
    } catch (error) {
      console.error(`FAILED ${name}`);
      throw error;
    }
  }
  console.log(`codegen units: ${passed} cases passed`);
} finally {
  rmSync(root, { recursive: true, force: true });
}
