// NC12: the explicit backends `Blas` and `Lapack` (std/Blas.tz, std/Lapack.tz).
//
//   node tests/blas_lapack.mjs target/debug/tsuzuri
//
// 1. The reference backend (tests/blas_lapack_reference.c) on every host: textbook implementations behind the
//    symbols of CBLAS and of the Fortran interface of LAPACK, which assert the preconditions of their arguments
//    and tell which storage they read. The fixtures compare every result with the portable `Linalg`.
// 2. A real library where the host has one: Accelerate on macOS, and on other hosts the libraries named by
//    TSUZURI_BLAS_LIBRARIES (comma separated, for example "openblas"), or OpenBLAS when the linker finds it.
//    Without one, this part is skipped and says so.
// 3. What a program gets without a library: a link error that names the symbols, a refusal on WebAssembly, and
//    no dependency at all for a program that does not call the backends.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const compiler = resolve(process.argv[2] ?? "target/release/tsuzuri");
const clang = process.env.TSUZURI_CLANG ?? "clang";
const isWindows = process.platform === "win32";
const isMac = process.platform === "darwin";
const repository = resolve(".");
const root = mkdtempSync(join(tmpdir(), "tsuzuri-blas-"));

function execute(program, args, success = true) {
  const result = spawnSync(program, args, { encoding: "utf8", timeout: 600_000, maxBuffer: 32 * 1024 * 1024 });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}

// A project of the fixtures of `parts` with the [native] section `native`.
function project(name, parts, native) {
  const directory = join(root, name);
  mkdirSync(directory);
  for (const part of parts) cpSync(join(repository, "tests/fixtures", part), directory, { recursive: true });
  writeFileSync(join(directory, "Tsuzuri.toml"), `[package]\nname = "${name}"\nversion = "0.1.0"\nedition = "2028"\n\n[native]\n${native}\n`);
  return directory;
}

// Runs the tests of `directory` and returns how many passed.
function runTests(directory, optimization) {
  const result = execute(compiler, ["test", directory, optimization]);
  const summary = /(\d+) passed; (\d+) failed/.exec(result.stdout);
  assert.ok(summary, result.stdout);
  assert.equal(summary[2], "0", result.stdout);
  return Number(summary[1]);
}

try {
  // 1. The reference backend.
  const reference = join(root, isWindows ? "reference.obj" : "reference.o");
  // The compiler links for macOS 12 unless the manifest says otherwise; the object matches it.
  // A clang that is not Apple's (Homebrew's) needs the SDK named.
  const sdk = isMac ? spawnSync("xcrun", ["--show-sdk-path"], { encoding: "utf8" }) : null;
  const sysroot = sdk && sdk.status === 0 ? ["-isysroot", sdk.stdout.trim()] : [];
  const hostFlags = isWindows ? [] : isMac ? ["-fPIC", "-mmacosx-version-min=12.0", ...sysroot] : ["-fPIC"];
  execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1", ...hostFlags, "-c", join(repository, "tests/blas_lapack_reference.c"), "-o", reference]);
  const math = isWindows || isMac ? "" : '\nlibraries = ["m"]';
  // The manifest takes paths relative to the project, so the object stands beside the sources.
  const objectName = isWindows ? "reference.obj" : "reference.o";
  const withReference = project("reference", ["blas_lapack", "blas_lapack_probes"], `link = ["${objectName}"]${math}`);
  cpSync(reference, join(withReference, objectName));
  for (const optimization of ["-O0", "-O3"]) {
    const passed = runTests(withReference, optimization);
    assert.equal(passed, 19, `the reference backend runs 13 common tests and 6 probes, not ${passed}`);
    console.log(`blas and lapack: reference backend ${optimization} passed (${passed} tests)`);
  }

  // 2. A real library.
  const named = (process.env.TSUZURI_BLAS_LIBRARIES ?? "").split(",").map((name) => name.trim()).filter(Boolean);
  let native = null;
  let label = null;
  if (named.length > 0) {
    native = `libraries = [${named.map((name) => JSON.stringify(name)).join(", ")}]`;
    label = named.join(", ");
  } else if (isMac) {
    native = 'frameworks = ["Accelerate"]';
    label = "Accelerate";
  } else {
    // OpenBLAS has both interfaces in one library; ask the linker whether it is there.
    const probe = join(root, "probe.c");
    writeFileSync(probe, [
      "void cblas_dgemm(int, int, int, int, int, int, double, const double *, int, const double *, int, double, double *, int);",
      "void dgesv_(int *, int *, double *, int *, int *, double *, int *, int *);",
      "void dpotrf_(const char *, int *, double *, int *, int *, unsigned long long);",
      "int main(void) {",
      "  double a[1] = {2}, b[1] = {3}, c[1] = {0};",
      "  int n = 1, info = 0, pivot = 0;",
      "  cblas_dgemm(101, 111, 111, 1, 1, 1, 1.0, a, 1, b, 1, 0.0, c, 1);",
      "  dgesv_(&n, &n, a, &n, &pivot, b, &n, &info);",
      '  dpotrf_("U", &n, c, &n, &info, 1);',
      "  return c[0] > 0 && info == 0 ? 0 : 1;",
      "}",
      "",
    ].join("\n"));
    const linked = execute(clang, [probe, "-lopenblas", "-o", join(root, isWindows ? "probe.exe" : "probe")], false);
    if (linked.status === 0 && execute(join(root, isWindows ? "probe.exe" : "probe"), [], false).status === 0) {
      native = 'libraries = ["openblas"]';
      label = "OpenBLAS";
    }
  }
  if (native) {
    const withLibrary = project("library", ["blas_lapack"], native);
    for (const optimization of ["-O0", "-O3"]) {
      const passed = runTests(withLibrary, optimization);
      assert.equal(passed, 13, `the common fixture has 13 tests, not ${passed}`);
      console.log(`blas and lapack: ${label} ${optimization} passed (${passed} tests)`);
    }
  } else {
    console.log("blas and lapack: no BLAS and LAPACK library found (set TSUZURI_BLAS_LIBRARIES to name one); only the reference backend ran");
  }

  // 3. Without a library.
  const calls = join(root, "calls");
  mkdirSync(calls);
  writeFileSync(join(calls, "Main.tz"), [
    "let a = Tensor.of_array [1, 1] [2.0]",
    "let va = Tensor.view (ref a)",
    "let product = match Blas.matmul (ref va) (ref va) with",
    "    | Result.Ok c -> Tensor.to_array c",
    "    | Result.Error _ -> []",
    "let solution = match Lapack.solve (ref va) (ref va) with",
    "    | Result.Ok x -> Tensor.to_array x",
    "    | Result.Error _ -> []",
    "product[0] + solution[0]",
    "",
  ].join("\n"));
  // The link fails, names the symbols and says what to link; nothing falls back to the portable implementation.
  const unlinked = execute(compiler, ["build", calls, "-o", join(root, "unlinked")], false);
  assert.notEqual(unlinked.status, 0, unlinked.stderr);
  assert.match(unlinked.stderr, /error\[E2002\]/, unlinked.stderr);
  assert.match(unlinked.stderr, /unresolved symbols: [^;]*cblas_dgemm/, unlinked.stderr);
  assert.match(unlinked.stderr, /unresolved symbols: [^;]*dgesv_/, unlinked.stderr);
  assert.match(unlinked.stderr, /'Blas' and 'Lapack' call a BLAS and LAPACK library that the program links: add '--framework Accelerate' on macOS or '-l openblas'/, unlinked.stderr);
  // With the reference backend the same program runs: 2 * 2 + 2 / 2.
  const linkedRun = execute(compiler, ["run", calls, "--link", reference, ...(isWindows || isMac ? [] : ["-l", "m"])]);
  assert.equal(linkedRun.stdout.trim(), "5");
  // WebAssembly refuses the reached calls: the buffers of the backends are native only.
  const wasm = join(root, "wasm");
  mkdirSync(wasm);
  writeFileSync(join(wasm, "Main.tz"), [
    "export def twice :: f64 -> f64",
    "fn twice x =",
    "    let a = Tensor.of_array [1, 1] [x]",
    "    let va = Tensor.view (ref a)",
    "    match Blas.matmul (ref va) (ref va) with",
    "    | Result.Ok c -> (Tensor.as_array (ref c))[0]",
    "    | Result.Error _ -> 0.0",
    "",
  ].join("\n"));
  const refused = execute(compiler, ["build", wasm, "--target", "wasm32", "-o", join(root, "refused.wasm")], false);
  assert.notEqual(refused.status, 0);
  assert.match(refused.stderr, /error\[E1008\]/, refused.stderr);
  // A program that does not call the backends has no trace of them, whatever it names.
  const portable = join(root, "portable");
  mkdirSync(portable);
  writeFileSync(join(portable, "Main.tz"), [
    "def describe :: Blas.Error -> string",
    "fn describe problem = $\"{problem}\"",
    "let a = Tensor.of_array [2, 2] [1.0, 2.0, 3.0, 4.0]",
    "let va = Tensor.view (ref a)",
    "match Linalg.matmul (ref va) (ref va) with",
    "| Result.Ok c -> $\"{Tensor.to_array c} {describe (Blas.Error.InvalidRank 3)}\"",
    "| Result.Error _ -> \"\"",
    "",
  ].join("\n"));
  const ir = join(root, "portable.ll");
  execute(compiler, ["build", portable, "--emit", "llvm", "-o", ir]);
  assert.doesNotMatch(readFileSync(ir, "utf8"), /cblas_|dgesv_|dpotrf_|dgesdd_|dsyevd_/);
  assert.equal(execute(compiler, ["run", portable]).stdout.trim(), "[7, 10, 15, 22] invalid tensor rank: 3");
  for (const target of ["wasm32", "wasm64"]) {
    const exported = join(root, `exported-${target}`);
    mkdirSync(exported);
    writeFileSync(join(exported, "Main.tz"), "export def trace :: f64 -> f64\nfn trace x =\n    let a = Tensor.of_array [1, 1] [x]\n    let va = Tensor.view (ref a)\n    match Linalg.matmul (ref va) (ref va) with\n    | Result.Ok c -> (Tensor.as_array (ref c))[0]\n    | Result.Error _ -> 0.0\n");
    execute(compiler, ["build", exported, "--target", target, "-o", join(root, `exported-${target}.wasm`)]);
  }
  console.log("blas and lapack: link error, WebAssembly refusal and portable builds passed");
} finally {
  rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
}
