// M05: the Objective-C exception boundary, end to end on an arm64 Mac. The fixture
// (tests/objc/exceptions) is linked with a host that throws (tests/objc_exceptions_host.m) and a
// C++ function that throws (tests/objc_exceptions_cxx.cpp), with the counting allocator, and runs
// one case for each argument. The expected lines are the host's names, reasons and retain counts,
// never output of the compiler under test. Each case also prints how many blocks of the program's
// heap it left (`live 0`).
//
// The builds: -O0 and -O3 with the system clang (Apple's ld), the same with the bundled toolchain
// when it is there, -O0 cut into codegen units, and -O3 with compact strings. The tzroutine case
// runs with one and with four Ps. Then the -O3 assembly of a program that reaches every kind of
// boundary is read: only the boundaries' helpers have a personality and an LSDA, and each keeps
// its call of the host.
//
// Usage: node tests/objc_exceptions.mjs [path/to/tsuzuri]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, "target", "debug", "tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";
// Not under tests/fixtures/: the repository-wide tests build every fixture for their host, and
// this program reaches Objective-C, which only an Apple target has.
const fixture = join(root, "tests", "objc", "exceptions");
const host = join(root, "tests", "objc_exceptions_host.m");
const cxx = join(root, "tests", "objc_exceptions_cxx.cpp");
const bundledClang =
  process.env.TSUZURI_BUNDLED_CLANG ?? join(root, "target", "toolchain", "bin", "tsuzuri-clang");

if (process.platform !== "darwin" || process.arch !== "arm64") {
  console.log("objc_exceptions: skipped (the exception boundary needs an arm64 Mac)");
  process.exit(0);
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    encoding: "utf8",
    timeout: 300_000,
    maxBuffer: 64 * 1024 * 1024,
    ...options,
  });
  if (result.error) throw result.error;
  return result;
}

function must(command, args, options = {}) {
  const result = run(command, args, options);
  assert.equal(
    result.status,
    0,
    `${command} ${args.join(" ")}\nstdout:\n${result.stdout}\nstderr:\n${result.stderr}`,
  );
  return result;
}

const sdk = run("xcrun", ["--show-sdk-path"]);
const sysroot = sdk.status === 0 ? ["-isysroot", sdk.stdout.trim()] : [];

// What each case prints before `live 0`, from the host (tests/objc_exceptions_host.m).
// - `nsexception`: the example of the ticket, `-boom`'s name and reason.
// - `not_nsexception`: a thrown NSString has no name; its reason is its description.
// - `nil_reason`: an NSException with a nil reason has an empty one.
// - `ownership`: dropping the caught object, alone, in a record and in a `Vec`, takes one off
//   the retain count of the NSException that the host keeps: the program owns one reference.
// - `ok_path`: `-value` returns 7, `-made` an object, `tzhost_value(21)` 42, `tzhost_value(1)`
//   throws.
// - `tzroutine`: a thousand catches on a tzroutine.
// - `temporaries`: the reason is the `ref string` argument that the host read; the `ref mut`
//   record keeps 1 and 2, though the host wrote 99 and the length before it threw.
const expected = {
  nsexception: "TzProbe: from host",
  not_nsexception: "[] [a string, not an NSException]",
  nil_reason: "[TzNil] []",
  ownership: "1 1 1",
  ok_path: `Ok 7, Ok object, Ok ${21 * 2}, TzExtern: from a C function`,
  tzroutine: "1000",
  temporaries: "TzTemporaries: latin text | 1 2",
  // - `records`: `-pointFor:` returns (1.5, 2.5) in registers, `-bigFor:` (1.25 … 6.75) through
  //   `sret`, `tzhost_text` the owned "ok"; each throws when asked to.
  records: "1.5 2.5 | TzRecord: point | 1.25 6.75 | TzRecord: big | ok | TzText: owned buffer",
  // - `out_params` (M23): `-write:error:` writes a new object (tag 40 + kind) to the out-parameter
  //   and throws for kind 1: the place keeps the object with tag 7; for kind 0 it returns YES and
  //   the place holds the object with tag 40. After the pool only that object is alive, and none
  //   once the place is dropped.
  out_params: "TzOut: written, then thrown | 7 | true 40 | 1 0",
};

// The cases that end the process: a C++ exception is not caught (and the search stops before any
// host frame is unwound, so the destructor does not print); an exception without a boundary stops
// at the first Tsuzuri frame, also inside a callback that the host's @try surrounds, and also when
// the callback caught another exception at a boundary first.
const aborts = {
  cxx_passes: { stdout: "", stderr: "libc++abi: terminating due to uncaught exception of type int" },
  no_boundary_aborts: {
    stdout: "",
    stderr: "libc++abi: terminating due to uncaught exception of type NSException",
  },
  callback_aborts: {
    stdout: "",
    stderr: "libc++abi: terminating due to uncaught exception of type NSException",
  },
  callback_after_boundary_aborts: {
    stdout: `${expected.nsexception}\n`,
    stderr: "libc++abi: terminating due to uncaught exception of type NSException",
  },
};

// A program that reaches every kind of boundary unconditionally, for the assembly.
const reaching = `\
@trusted
extern class NSObject : ObjC.Object

@trusted
extern class TzThrower : NSObject {
    class "new" make :: unit -> Self
    boom :: unit -> Result<unit, ObjC.Exception>
    value :: unit -> Result<i64, ObjC.Exception>
    made :: unit -> Result<NSObject, ObjC.Exception>
}

@trusted
extern "tzhost_value" def host_value :: i64 -> Result<i64, ObjC.Exception>

def count :: Result<unit, ObjC.Exception> -> i64 = \\r ->
    match r with
    | Ok () -> 0
    | Error e -> String.length (ObjC.exception_reason (ref e))

export def run :: i64 -> i64 = \\n ->
    let thrower = TzThrower.make ()
    let a = count (TzThrower.boom (ref thrower))
    let b =
        match TzThrower.value (ref thrower) with
        | Ok v -> v
        | Error _ -> 0
    let c =
        match TzThrower.made (ref thrower) with
        | Ok _ -> 1
        | Error _ -> 0
    let d =
        match host_value n with
        | Ok v -> v
        | Error _ -> 0
    a + b + c + d
`;

const scratch = mkdtempSync(join(tmpdir(), "tsuzuri-m05-"));
const env = { ...process.env, TSUZURI_CACHE_DIR: "" };
let ran = 0;
try {
  const hostObject = join(scratch, "host.o");
  // `-fobjc-arc-exceptions`: ARC releases the host's own locals on the exception path too, so
  // the counts of `out_params` see what the program keeps, not what ARC's default leaves behind
  // (it skips those releases, as the language reference says).
  must(clang, [
    "-fobjc-arc",
    "-fobjc-arc-exceptions",
    "-O2",
    "-mmacosx-version-min=12.0",
    ...sysroot,
    "-c",
    host,
    "-o",
    hostObject,
  ]);
  const cxxObject = join(scratch, "cxx.o");
  must(clang, ["-x", "c++", "-O2", "-mmacosx-version-min=12.0", ...sysroot, "-c", cxx, "-o", cxxObject]);

  const builds = [
    ["system", "-O0", {}],
    ["system", "-O3", {}],
    ["units", "-O0", { TSUZURI_CODEGEN_UNITS: "split" }],
    ["compact", "-O3", { TSUZURI_STRINGS: "compact" }],
  ];
  if (existsSync(bundledClang)) {
    builds.push(["bundled", "-O0", { TSUZURI_CLANG: bundledClang }]);
    builds.push(["bundled", "-O3", { TSUZURI_CLANG: bundledClang }]);
  } else {
    console.log(`objc_exceptions: the bundled toolchain is skipped (${bundledClang} is missing)`);
  }
  for (const [label, optimization, extra] of builds) {
    const executable = join(scratch, `exceptions-${label}${optimization}`);
    must(
      compiler,
      [
        "build",
        fixture,
        optimization,
        "--allocator",
        "counting",
        "--link",
        hostObject,
        "--link",
        cxxObject,
        "-l",
        "c++",
        "--framework",
        "Foundation",
        "-o",
        executable,
      ],
      { env: { ...env, ...extra } },
    );
    const where = `${optimization} (${label})`;
    for (const [name, line] of Object.entries(expected)) {
      const processes = name === "tzroutine" ? ["1", "4"] : [undefined];
      for (const procs of processes) {
        const result = must(executable, [name], {
          env: procs ? { ...env, TSUZURI_MAXPROCS: procs } : env,
        });
        assert.equal(result.stdout, `${line}\nlive 0\n`, `${name} at ${where}`);
        assert.equal(result.stderr, "", `${name} at ${where}`);
        ran += 1;
      }
    }
    for (const [name, want] of Object.entries(aborts)) {
      const result = run(executable, [name], { env });
      assert.equal(result.status, null, `${name} at ${where} ends by a signal`);
      assert.equal(result.signal, "SIGABRT", `${name} at ${where}`);
      assert.equal(result.stdout, want.stdout, `${name} at ${where}`);
      assert.ok(result.stderr.includes(want.stderr), `${name} at ${where}\n${result.stderr}`);
      assert.ok(!result.stdout.includes("host destructor ran"), `${name} at ${where}`);
      assert.ok(!result.stdout.includes("not reached"), `${name} at ${where}`);
      ran += 1;
    }
  }

  // The -O3 assembly: only the helpers of the boundaries have a personality and an LSDA, each
  // keeps its call of the host, and the Tsuzuri functions have no unwind table at all.
  const project = join(scratch, "reaching");
  mkdirSync(project);
  writeFileSync(join(project, "Main.tz"), reaching);
  const ir = join(scratch, "reaching.ll");
  must(compiler, ["build", project, "-O3", "--emit", "llvm", "-o", ir], { env });
  const assembly = join(scratch, "reaching.s");
  must("xcrun", [
    "clang",
    "-target",
    "arm64-apple-macosx12.0",
    "-O3",
    "-Wno-override-module",
    "-S",
    ir,
    "-o",
    assembly,
  ]);
  const text = readFileSync(assembly, "utf8");
  const functions = new Map();
  let current = null;
  for (const line of text.split("\n")) {
    const label = /^("?[\w.$]+"?):/.exec(line);
    if (label && !label[1].startsWith("L") && !label[1].startsWith("l")) {
      current = label[1].replaceAll('"', "");
      functions.set(current, []);
    } else if (current) {
      functions.get(current).push(line);
    }
  }
  const withPersonality = [...functions.entries()].filter(([, lines]) =>
    lines.some((line) => line.includes(".cfi_personality")),
  );
  const helpers = withPersonality.map(([name]) => name);
  assert.ok(helpers.length >= 4, `the helpers have personalities: ${helpers.join(", ")}`);
  for (const [name, lines] of withPersonality) {
    assert.match(name, /^_tz\.objc\.boundary\.\d+$/, "only a helper has a personality");
    assert.ok(lines.some((line) => line.includes(".cfi_lsda")), `${name} has an LSDA`);
    assert.ok(
      lines.some((line) => /\tbl\t_(objc_msgSend|tzhost_value)$/.test(line)),
      `${name} still calls the host\n${lines.join("\n")}`,
    );
    ran += 1;
  }
  for (const [name, lines] of functions) {
    if (name.startsWith("_tz.fn.") || name.startsWith("_tz_")) {
      assert.ok(!lines.some((line) => line.includes(".cfi_startproc")), `${name} has no unwind table`);
    }
  }
  assert.ok(
    [...functions.values()].some((lines) => lines.some((line) => line.includes("_tz.objc.boundary."))),
    "the program calls the helpers",
  );
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
console.log(`objc_exceptions: ok (${ran} checks)`);
