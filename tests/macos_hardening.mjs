// M16: the security properties of macOS native executables, as Apple's tools see them. The record of the
// results is the section "macOS の実行ファイルのセキュリティ機能" of the reference's platforms.md.
//
//   node tests/macos_hardening.mjs [compiler]
//
// hello, examples/tzroutines, tests/fixtures/net_tzroutine and tests/fixtures/preemption are built at -O0 and
// -O3, and each executable must be a PIE without an executable stack, without a segment that may be both
// written and executed, and without JIT; it must run under the hardened runtime (an ad-hoc `--options runtime`
// signature) exactly as without it. Library validation refuses an ad-hoc dylib under the hardened runtime
// unless the entitlements turn it off. The C runtime has Apple clang's default stack protector; the generated
// code has none (M16 D3 measured it and decided against it).
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

if (process.platform !== "darwin") {
  console.log("macOS hardening: skipped on a host that is not macOS");
  process.exit(0);
}

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, "target", "debug", "tsuzuri"));
const scratch = realpathSync(mkdtempSync(join(tmpdir(), "tsuzuri-m16-hardening-")));
const env = { ...process.env, TSUZURI_CACHE_DIR: join(scratch, "cache") };
delete env.MACOSX_DEPLOYMENT_TARGET;

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { encoding: "utf8", timeout: 300000, maxBuffer: 64 * 1024 * 1024, env, ...options });
  if (result.error) throw result.error;
  return result;
}

function must(command, args, options = {}) {
  const result = run(command, args, options);
  assert.equal(result.status, 0, `${command} ${args.join(" ")}\nstdout:\n${result.stdout}\nstderr:\n${result.stderr}`);
  return result;
}

const ENTITLEMENTS = `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>com.apple.security.cs.disable-library-validation</key>
	<true/>
</dict>
</plist>
`;

/// The flags of the Mach-O header (`otool -hv`), and the protections of each 64-bit segment (`otool -l`).
function header(path) {
  const flags = must("otool", ["-hv", path]).stdout.trim().split("\n").at(-1).trim().split(/\s+/);
  const segments = [];
  let current = null;
  for (const line of must("otool", ["-l", path]).stdout.split("\n")) {
    const text = line.trim();
    if (text === "cmd LC_SEGMENT_64") segments.push((current = {}));
    else if (text.startsWith("cmd ")) current = null;
    else if (current) {
      const [key, value] = text.split(/\s+/);
      if (key === "segname") current.name = value;
      if (key === "maxprot" || key === "initprot") current[key] = Number(value);
    }
  }
  return { flags, segments };
}

/// The properties of the table that `path` breaks: no PIE, an executable stack (`otool -hv` prints
/// MH_ALLOW_STACK_EXECUTION as `ALLOW_STACK_EXECUTION`), a segment that may be written and executed, and
/// JIT. The controls at the end of the file show that each check can fail.
function violations(path) {
  const { flags, segments } = header(path);
  const found = [];
  if (!flags.includes("PIE")) found.push("no PIE");
  if (flags.includes("ALLOW_STACK_EXECUTION") || flags.includes("MH_ALLOW_STACK_EXECUTION")) found.push("executable stack");
  for (const segment of segments) {
    if ((segment.maxprot & 6) === 6 || (segment.initprot & 6) === 6) found.push(`W+X segment ${segment.name}`);
  }
  if (must("nm", ["-u", path]).stdout.split("\n").includes("_pthread_jit_write_protect_np")) found.push("JIT");
  return found;
}

/// Whether IR text has a stack protector on a function.
const protectedIr = text => /\bssp(strong|req)?\b/.test(text);

/// The output and the exit code of a run; `TSUZURI_MAXPROCS=1` for the preemption case.
function outcome(path, args, extra = {}) {
  const result = run(path, args, { env: { ...env, ...extra }, cwd: scratch });
  return { status: result.status, signal: result.signal, stdout: result.stdout, stderr: result.stderr };
}

const hello = join(scratch, "hello");
mkdirSync(hello);
writeFileSync(join(hello, "Main.tz"), 'def main :: unit -> i32 = \\() ->\n    do! IO.writeln "hello"\n    0\n');

const programs = [
  { name: "hello", source: hello, args: [], expected: "hello\n" },
  { name: "tzroutines", source: join(root, "examples", "tzroutines"), args: [], expected: "21325334000\n" },
  { name: "net_tzroutine", source: join(root, "tests", "fixtures", "net_tzroutine"), args: [] },
  { name: "preemption", source: join(root, "tests", "fixtures", "preemption"), args: ["tight"], env: { TSUZURI_MAXPROCS: "1" }, expected: "tight: ticks=50\n" },
];

try {
  for (const level of ["-O0", "-O3"]) {
    for (const program of programs) {
      const executable = join(scratch, `${program.name}${level}`);
      must(compiler, ["build", program.source, level, "-o", executable]);
      const { segments } = header(executable);
      assert.ok(segments.length >= 4 && segments.every(segment => Number.isInteger(segment.maxprot) && Number.isInteger(segment.initprot)), JSON.stringify(segments));
      assert.deepEqual(violations(executable), [], `${program.name} ${level}`);
      // The hardened runtime: an ad-hoc signature with `--options runtime` runs the same.
      const plain = outcome(executable, program.args, program.env);
      assert.equal(plain.status, 0, `${program.name} ${level}: ${plain.stderr}`);
      if (program.expected) assert.equal(plain.stdout, program.expected, program.name);
      const hardened = `${executable}.hardened`;
      copyFileSync(executable, hardened);
      must("codesign", ["--force", "--sign", "-", "--options", "runtime", hardened]);
      const described = must("codesign", ["-dv", hardened]).stderr;
      assert.match(described, /flags=0x[0-9a-f]+\(adhoc,runtime\)/, described);
      must("codesign", ["--verify", "--strict", hardened]);
      const signed = outcome(hardened, program.args, program.env);
      assert.deepEqual({ ...signed, stderr: undefined }, { ...plain, stderr: undefined }, `${program.name} ${level} under the hardened runtime`);
    }
    // The C runtime has the stack protector of Apple clang's default; tzroutines links it.
    const runtimeImports = must("nm", ["-u", join(scratch, `tzroutines${level}`)]).stdout.split("\n");
    assert.ok(runtimeImports.includes("___stack_chk_guard"), runtimeImports.join(" "));
  }

  // The generated code has no stack protector (D3): no ssp, sspstrong or sspreq on any function.
  for (const program of programs) {
    for (const level of ["-O0", "-O3"]) {
      const ir = join(scratch, `${program.name}${level}.ll`);
      must(compiler, ["build", program.source, level, "--emit", "llvm", "-o", ir]);
      const text = readFileSync(ir, "utf8");
      assert.ok(/^define /m.test(text));
      assert.ok(!protectedIr(text), `${program.name} ${level}`);
    }
  }

  // Library validation: under the hardened runtime, dyld refuses an ad-hoc dylib (no Team ID) unless the
  // entitlements turn the validation off. That is what macOS 27.2 does; macOS 15 (the CI runner) loads it
  // anyway, so the refusal is recorded for the host it happens on, and the entitlement must work everywhere.
  {
    const version = must("sw_vers", ["-productVersion"]).stdout.trim();
    const library = join(scratch, "library");
    mkdirSync(library);
    writeFileSync(join(library, "lib.c"), "int m16_lib(void) { return 7; }\n");
    const dylib = join(library, "libm16.dylib");
    must("clang", ["-dynamiclib", "-mmacosx-version-min=12.0", "-install_name", dylib, join(library, "lib.c"), "-o", dylib]);
    const source = join(scratch, "lv");
    mkdirSync(source);
    writeFileSync(join(source, "Main.tz"), '@trusted\nextern "m16_lib" def m16_lib :: unit -> i32\n\ndef main :: unit -> i32 = \\() -> m16_lib ()\n');
    const entitlements = join(scratch, "ent.plist");
    writeFileSync(entitlements, ENTITLEMENTS);
    for (const level of ["-O0", "-O3"]) {
      const app = join(scratch, `lvapp${level}`);
      must(compiler, ["build", source, level, "--link", dylib, "-o", app]);
      assert.equal(run(app, []).status, 7);
      const hardened = `${app}.hardened`;
      copyFileSync(app, hardened);
      must("codesign", ["--force", "--sign", "-", "--options", "runtime", hardened]);
      const refused = run(hardened, []);
      if (refused.signal === null && refused.status === 7) {
        if (level === "-O0") console.log(`macOS hardening: macOS ${version} loads an ad-hoc dylib into an ad-hoc process under the hardened runtime (no library validation)`);
      } else {
        assert.equal(refused.signal, "SIGABRT", `status ${refused.status}\n${refused.stderr}`);
        assert.match(refused.stderr, /Library not loaded/);
        assert.match(refused.stderr, /different Team IDs/);
        if (level === "-O0") console.log(`macOS hardening: macOS ${version} refuses an ad-hoc dylib under the hardened runtime (library validation)`);
      }
      const allowed = `${app}.allowed`;
      copyFileSync(app, allowed);
      must("codesign", ["--force", "--sign", "-", "--options", "runtime", "--entitlements", entitlements, allowed]);
      assert.equal(run(allowed, []).status, 7);
      const shown = must("codesign", ["-d", "--entitlements", "-", "--xml", allowed]).stdout;
      assert.match(shown, /com\.apple\.security\.cs\.disable-library-validation<\/key><true\/>/);
    }
  }
  // The controls: each check fails on an executable that breaks its property.
  {
    const controls = join(scratch, "controls");
    mkdirSync(controls);
    // The header flags of a Tsuzuri executable, changed: MH_ALLOW_STACK_EXECUTION set, MH_PIE cleared.
    const patched = join(controls, "patched");
    const bytes = readFileSync(join(scratch, "hello-O0"));
    assert.equal(bytes.readUInt32LE(0), 0xfeedfacf);
    bytes.writeUInt32LE(((bytes.readUInt32LE(24) | 0x20000) & ~0x200000) >>> 0, 24);
    writeFileSync(patched, bytes);
    assert.deepEqual(violations(patched), ["no PIE", "executable stack"]);
    // A segment that may be written and executed, and JIT.
    writeFileSync(join(controls, "main.c"), "int main(void) { return 0; }\n");
    const wx = join(controls, "wx");
    must("clang", [join(controls, "main.c"), "-Wl,-segprot,__WX,rwx,rwx", "-Wl,-sectcreate,__WX,__x," + join(controls, "main.c"), "-o", wx]);
    assert.deepEqual(violations(wx), ["W+X segment __WX"]);
    writeFileSync(join(controls, "jit.c"), "#include <pthread.h>\nint main(void) { pthread_jit_write_protect_np(1); return 0; }\n");
    const jit = join(controls, "jit");
    must("clang", [join(controls, "jit.c"), "-o", jit]);
    assert.deepEqual(violations(jit), ["JIT"]);
    for (const attribute of ["ssp", "sspstrong", "sspreq"]) {
      assert.ok(protectedIr(`define void @f() #0 ${attribute} {\n`), attribute);
    }
    assert.ok(!protectedIr('attributes #0 = { "stack-protector-buffer-size"="8" }\n'));
  }
  console.log("macOS hardening: passed");
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
