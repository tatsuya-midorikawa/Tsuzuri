// B10 Phase 2: failure domains end to end. `Domain.run` of the ticket's example prints `average 9` and
// `failed (kind 1)` (1 is integer division by zero: 27 / 3 = 9, and an empty array divides by its length 0),
// through `run` and through a built executable; `tsuzuri test` catches an out-of-range index (kind 3); and a C
// host of `--emit llvm --trap-mode return` alternates 10,000 successes and traps with no block left alive,
// with a domain inside its own boundary. Every case runs at -O0 and -O3; the host also runs under ASan+UBSan unless
// TSUZURI_NO_SANITIZERS=1. Usage: node tests/domain.mjs [path/to/tsuzuri]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const isWindows = process.platform === "win32";
const exeExt = isWindows ? ".exe" : "";
const compiler = resolve(process.argv[2] ?? `target/release/tsuzuri${exeExt}`);
const clang = process.env.TSUZURI_CLANG ?? "clang";
const isBundledClang = /tsuzuri-clang(?:\.exe)?$/i.test(clang);
const hostCFlags = isWindows
  ? (isBundledClang
      ? ["-D_CRT_SECURE_NO_WARNINGS"]
      : [`--target=${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`, "-fuse-ld=lld", "-D_CRT_SECURE_NO_WARNINGS"])
  : ["-pthread"];
const fixture = join(repository, "tests/fixtures/domain");
const host = join(repository, "tests/fixtures/domain_host");
const root = mkdtempSync(join(tmpdir(), "tsuzuri-domain-"));

function execute(program, args, success = true) {
  const result = spawnSync(program, args, { cwd: repository, encoding: "utf8", timeout: 300_000, maxBuffer: 8 * 1024 * 1024 });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}

const expected = "average 9\nfailed (kind 1)\n";
let cases = 0;
try {
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(execute(compiler, ["run", fixture, optimization, "--no-cache"]).stdout.replace(/\r\n/g, "\n"), expected); cases++;
    const executable = join(root, `domain${optimization}${exeExt}`);
    execute(compiler, ["build", fixture, optimization, "--no-cache", "-o", executable]);
    const ran = execute(executable, []);
    assert.equal(ran.stdout.replace(/\r\n/g, "\n"), expected);
    assert.equal(ran.stderr, ""); cases++;
    const tested = execute(compiler, ["test", fixture, optimization]);
    assert.match(tested.stdout + tested.stderr, /2 passed/); cases++;

    // W35 Phase 2: `Domain.run` builds as a shared library on all native targets, as an object on POSIX,
    // and reports E2002 for a Windows COFF object because `Domain.Failure.message` calls the `cpu.c` UTF-8 kernel (W35 spec 2 & 8).
    if (isWindows) {
      const badDomainObj = execute(compiler, ["build", host, "--emit", "object", optimization, "--no-cache", "-o", join(root, `bad_domain${optimization}.obj`)], false);
      assert.equal(badDomainObj.status, 1);
      assert.match(badDomainObj.stderr, /E2002.*Windows COFF objects with embedded tzroutine, CPU/s);

      const dllDir = join(root, `domain_dll${optimization}`);
      mkdirSync(dllDir, { recursive: true });
      const dllPath = join(dllDir, "domain_host.dll");
      execute(compiler, ["build", host, "--emit", "shared", optimization, "--no-cache", "-o", dllPath]);
      execute(compiler, ["build", host, "--emit", "header", "-o", join(dllDir, "domain_host.h")]);
      const dllHostC = join(dllDir, "dll_host.c");
      writeFileSync(dllHostC, [
        "#undef NDEBUG",
        "#include <assert.h>",
        "#include <stdint.h>",
        '#include "domain_host.h"',
        "int main(void) {",
        "  assert(tz_guarded(1000, 7) == (2998 / 7 + 10));",
        "  assert(tz_guarded(1000, 0) == -1);",
        "  return 0;",
        "}",
        "",
      ].join("\n"));
      const dllHostExe = join(dllDir, `dll_host${exeExt}`);
      execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", optimization, ...hostCFlags, `-I${dllDir}`, dllHostC, join(dllDir, "domain_host.lib"), "-o", dllHostExe]);
      execute(dllHostExe, []); cases++;
    } else {
      const objPath = join(root, `domain_host${optimization}.o`);
      const hostHdr = join(root, "domain_host.h");
      execute(compiler, ["build", host, "--emit", "object", optimization, "--no-cache", "-o", objPath]);
      execute(compiler, ["build", host, "--emit", "header", "-o", hostHdr]);
      const objHostC = join(root, "domain_obj_host.c");
      writeFileSync(objHostC, [
        "#undef NDEBUG",
        "#include <assert.h>",
        "#include <stdint.h>",
        '#include "domain_host.h"',
        "int main(void) {",
        "  assert(tz_guarded(1000, 7) == (2998 / 7 + 10));",
        "  assert(tz_guarded(1000, 0) == -1);",
        "  return 0;",
        "}",
        "",
      ].join("\n"));
      const objHostExe = join(root, `domain_obj_host${optimization}`);
      execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", optimization, ...hostCFlags, `-I${root}`, objHostC, objPath, "-o", objHostExe]);
      execute(objHostExe, []); cases++;
    }

    const ir = join(root, `host${optimization}.ll`);
    execute(compiler, ["build", host, "--emit", "llvm", "--trap-mode", "return", optimization, "--no-cache", "-o", ir]);
    const builds = [["plain", [optimization]]];
    // TSUZURI_NO_SANITIZERS=1 leaves the ASan build out (tests/trap_return.mjs does the same).
    if (!isWindows && process.env.TSUZURI_NO_SANITIZERS !== "1") {
      builds.push(["asan", ["-g", "-O1", "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined"]]);
    }
    for (const [name, flags] of builds) {
      const program = join(root, `host-${name}${optimization}${exeExt}`);
      if (isWindows) {
        const hostObj = join(root, `domain_host_${name}${optimization}.obj`);
        execute(clang, ["-std=c11", "-c", ...flags, ...hostCFlags, "tests/domain_host.c", "-o", hostObj]);
        execute(clang, [...flags, "-Wno-override-module", ...hostCFlags, hostObj, ir, "-o", program]);
      } else {
        execute(clang, ["-std=c11", ...flags, "-Wno-override-module", "-pthread", "tests/domain_host.c", ir, "-o", program]);
      }
      assert.match(execute(program, []).stdout, /^domain host: ok, live 0\r?\n$/); cases++;
    }
  }
  console.log(`domain: ${cases} cases`);
} finally {
  rmSync(root, { recursive: true, force: true });
}
