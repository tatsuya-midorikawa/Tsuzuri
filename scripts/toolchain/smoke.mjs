import assert from 'node:assert/strict';
import { artifactFingerprint } from '../../benchmarks/metrics.mjs';
import { runtimeObjectCount } from './runtime.mjs';
import { GA15_WRITE_PROBE_C, machoHeader, machoViolations } from '../../tests/macos_hardening.mjs';
import { execFileSync, spawnSync } from 'node:child_process';
import { cp, mkdtemp, mkdir, readdir, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

const [input, ...flags] = process.argv.slice(2);
if (!input || flags.some(flag => flag !== '--discover')) {
  throw new Error('usage: node scripts/toolchain/smoke.mjs <toolchain directory|archive> [--discover]');
}
const discover = flags.includes('--discover');
const source = path.resolve(input);
const archived = /\.(tar\.gz|zip)$/.test(source);
const scratch = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../target/toolchain-smoke');
await mkdir(scratch, { recursive: true });
const directory = await mkdtemp(path.join(scratch, 'tsuzuri IDE space-'));
let tools = path.join(directory, 'relocated toolchain');
const suffix = process.platform === 'win32' ? '.exe' : '';
const environment = { ...process.env, TMPDIR: directory, TMP: directory, TEMP: directory,
  SDKROOT: path.join(directory, 'missing-sdk'), DEVELOPER_DIR: path.join(directory, 'missing-developer-tools') };
for (const key of Object.keys(environment)) {
  if (/^(PATH|TSUZURI_|ZIG_|DYLD_|LD_LIBRARY_PATH)/i.test(key)) { delete environment[key]; }
}
environment.ZIG_GLOBAL_CACHE_DIR = path.join(directory, 'zig-global');
environment.ZIG_LOCAL_CACHE_DIR = path.join(directory, 'zig-local');
environment.TSUZURI_CACHE_DIR = path.join(directory, 'cache');
const variables = { 'tsuzuri-clang': 'TSUZURI_CLANG', 'wasm-ld': 'TSUZURI_WASM_LD', 'llvm-link': 'TSUZURI_LLVM_LINK', dsymutil: 'TSUZURI_DSYMUTIL' };

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { cwd: directory, env: environment, encoding: 'utf8', timeout: 180000, ...options });
  assert.ifError(result.error);
  assert.equal(result.status, options.expectedCode ?? 0, `${command} ${args.join(' ')}\n${result.stdout}\n${result.stderr}`);
  return result;
}

try {
  if (archived) {
    const extracted = path.join(directory, 'extracted archive');
    await mkdir(extracted);
    if (process.platform === 'win32') {
      execFileSync(path.join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe'), ['-xf', source, '-C', extracted], { stdio: 'inherit' });
    } else {
      execFileSync('tar', ['-xzf', source, '-C', extracted], { stdio: 'inherit' });
    }
    const roots = await readdir(extracted);
    assert.equal(roots.length, 1, `an archive has one top-level directory: ${roots}`);
    tools = path.join(extracted, roots[0]);
  } else {
    await cp(source, tools, { recursive: true });
  }
  // The LLDB formatters and the natvis views ship beside the tools (G16).
  assert.match(await readFile(path.join(tools, 'share', 'lldb', 'tsuzuri_lldb.py'), 'utf8'), /^def __lldb_init_module\(/m);
  assert.match(await readFile(path.join(tools, 'share', 'natvis', 'tsuzuri.natvis'), 'utf8'), /<AutoVisualizer /);
  const runtime = JSON.parse(await readFile(path.join(tools, 'share/runtime/manifest.json'), 'utf8'));
  assert.equal(runtime.format, 2);
  assert.match(runtime.resource_fingerprint, /^[0-9a-f]{64}$/);
  // numeric/math, the three C combinations of cpu.c and io.c (TZ12 removed task.c), and the two non-concurrent
  // io.c combinations without blocking hooks (PM17), at O0-O3; on macOS also the two combinations with cpu.c that
  // report through unified logging, at O0-O3, and the report destination (M19).
  assert.equal(runtime.objects.length, runtimeObjectCount(process.platform));
  // G51: bundled runtime objects must not embed random staging directory paths.
  for (const item of runtime.objects) {
    const objectBytes = await readFile(path.join(tools, 'share/runtime', item.file));
    assert.ok(!objectBytes.includes(Buffer.from('.toolchain-stage-')),
      `bundled runtime object ${item.file} embeds a staging directory path`);
  }
  let compiler = path.join(tools, 'bin', `tsuzuri${suffix}`);
  if (discover) {
    // Only the compiler is on PATH; it must find the bundled tools itself.
    const only = path.join(directory, 'path-only');
    await mkdir(only);
    if (process.platform !== 'win32') {
      await symlink(compiler, path.join(only, 'tsuzuri'));
      compiler = path.join(only, 'tsuzuri');
    }
    environment.PATH = only;
    const real = await realpath(tools);
    const info = run(compiler, ['toolchain', 'info']).stdout;
    for (const [name, variable] of Object.entries(variables).slice(0, 2)) {
      assert.match(info, new RegExp(`^${variable}: bundled ${(path.join(real, 'bin', name + suffix)).replace(/[.*+?^${}()|[\]\\]/g, '\\$&')} `, 'm'), info);
    }
    console.log(info.trim());
  } else {
    environment.PATH = path.join(tools, 'bin');
    for (const [name, variable] of Object.entries(variables)) {
      environment[variable] = path.join(tools, 'bin', name + suffix);
    }
  }
  const project = path.join(directory, 'project # [one]');
  await mkdir(project);
  await writeFile(path.join(project, 'Main.tz'),
    'def main :: Array<string> -> i32 = \\args ->\n    let! _line = IO.gets ()\n    do! IO.puts "42"\n'
    + '    let separator = "]["\n    do! IO.puts ("[" + String.join (ref separator) (ref args) + "]")\n    args.length as i32\n\n'
    + 'test "same" = assert false\ntest "same" = assert true\n'
    + 'test "parallel" = { let values = Parallel.init 2 (\\index -> index + 1); assert (values.length == 2) }\n');
  run(compiler, ['check', project, '--json']);
  const discovery = run(compiler, ['test', project, '--list', '--json'], {
    env: { ...environment, TSUZURI_CLANG: path.join(directory, 'not-a-compiler') },
  });
  const cases = discovery.stdout.trim().split('\n').map(line => JSON.parse(line));
  assert.equal(cases.length, 3);
  assert.equal(cases[0].name, cases[1].name);
  assert.deepEqual(cases.map(item => item.index), [0, 1, 2]);
  for (const optimization of ['-O0', '-O3']) {
    const artifact = path.join(directory, `application${suffix}`);
    run(compiler, ['build', project, optimization, '-g', '--no-cache', '-o', artifact]);
    // Windows splits the command line in the executable itself, with the same quoting as a shell.
    const started = run(artifact, ['a', 'b c', '', '\u65e5\u672c'], { input: 'input\n', expectedCode: 4 });
    assert.equal(started.stdout, '42\n[a][b c][][\u65e5\u672c]\n');
    const passed = run(compiler, ['test', project, optimization, '--json', '--index', '1', '--index', '2']);
    assert.match(passed.stdout, /"passed":2,"failed":0,"ignored":1/);
    const failed = run(compiler, ['test', project, optimization, '--json', '--index', '0'], { expectedCode: 1 });
    assert.match(failed.stdout, /"status":"failed"/);
    console.log(`Bundled native ${optimization}: IO, arguments, DWARF, duplicate test selection, Parallel, failures passed.`);
  }
  // Time.sleep waits on the real clock on every platform (TZ05), in tzroutines and in the
  // threads of Routine.scope: the compiler links the tzroutine runtime and its timers, which run
  // on Win32 threads and locks on Windows. A test and a program both wait.
  const waiting = path.join(directory, 'waiting');
  await mkdir(waiting);
  await writeFile(path.join(waiting, 'Main.tz'), [
    // The clock is the timers' (Time.after 0 receives the monotonic time): Time.mono reads
    // it through the OS runtime, which Windows builds do not have.
    'def now :: unit -> i64',
    'fn now _ =',
    '    match Channel.recv (Time.after 0) with',
    '    | Maybe.Some time -> time',
    '    | Maybe.None -> -1',
    '',
    'def nap :: i64 -> i64',
    'fn nap delay =',
    '    let start = now ()',
    '    Time.sleep (delay * Time.millisecond())',
    '    (now () - start) / Time.millisecond()',
    '',
    'def main :: unit -> i32 = \\() ->',
    '    let base = 10',
    '    let spans = Routine.scope (ref base) 3 (\\first index -> nap (deref first + index))',
    '    let results: Channel<bool> = Channel.make 0',
    '    for delay in [20, 40] do',
    '        let out = Channel.share results',
    '        tzroutine {',
    '            Channel.send out (nap delay >= delay)',
    '        }',
    '    let mut waited = 0',
    '    for _round in 0 ..< 2 do',
    '        match Channel.recv results with',
    '        | Maybe.Some true -> waited = waited + 1',
    '        | _ -> ()',
    '    if spans[0] >= 10 && spans[1] >= 11 && spans[2] >= 12 && waited == 2 then',
    '        do! IO.puts "waited"',
    '        0',
    '    else',
    '        1',
    '',
    'test "Time.sleep waits for the timer" =',
    '    let elapsed = nap 15',
    '    assert (elapsed >= 15)',
    '',
  ].join('\n'));
  for (const optimization of ['-O0', '-O3']) {
    const artifact = path.join(directory, `waiting-application${suffix}`);
    run(compiler, ['build', waiting, optimization, '--no-cache', '-o', artifact]);
    assert.equal(run(artifact, []).stdout, 'waited\n');
    const passed = run(compiler, ['test', waiting, optimization, '--json']);
    assert.match(passed.stdout, /"passed":1,"failed":0,"ignored":0/);
    console.log(`Bundled native ${optimization}: Time.sleep in tzroutines and Routine.scope, and in a test, passed.`);
  }
  const kernel = path.join(directory, 'kernel');
  await mkdir(kernel);
  await writeFile(path.join(kernel, 'Main.tz'), 'export def answer :: i64 = 42\n');
  if (discover) {
    const numeric = path.join(directory, 'numeric');
    await mkdir(numeric);
    await writeFile(path.join(numeric, 'Main.tz'),
      'export def answer :: i64 = (str 4.5).length\nexport def sine :: f64 -> f64 = \\x -> Math.sin x\n42\n');
    const bundled = { ...environment, TSUZURI_TIME_PASSES: '1', TSUZURI_CACHE_DIR: path.join(directory, 'prebuilt-cache') };
    // Preserve the environment used to build these objects; other smoke checks intentionally
    // supply bogus SDK locations to prove the source fallback is also independent.
    for (const [name, value] of Object.entries(runtime.environment)) {
      if (value === null) delete bundled[name]; else bundled[name] = value;
    }
    for (const target of ['native', 'wasm32', 'wasm32-simd']) {
      for (const optimization of ['-O0', '-O3']) {
        const artifact = path.join(directory, `prebuilt-${target}${target === 'native' ? suffix : '.wasm'}`);
        const result = run(compiler, ['build', numeric, '--target', target === 'native' ? 'native' : 'wasm32',
          ...(target === 'wasm32-simd' ? ['--wasm-feature', 'simd128'] : []),
          optimization, '-o', artifact], { env: bundled });
        const report = JSON.parse(result.stderr.trim().split(/\r?\n/).at(-1));
        const externalTools = report.phases.filter(phase => phase.name.startsWith('tool.') && phase.name !== 'tool.backend.fast');
        assert.equal(
          externalTools.length,
          target === 'native' || (target === 'wasm32' && optimization === '-O0') ? 1 : 2,
          `bundled objects must avoid runtime compiler invocations (${target} ${optimization}: ${externalTools.map(phase => phase.name).join(', ')})`,
        );
        const cachedObjects = await readdir(path.join(bundled.TSUZURI_CACHE_DIR, 'runtime')).catch(error => {
          if (error.code === 'ENOENT') return [];
          throw error;
        });
        assert.equal(cachedObjects.filter(name => /^[a-f0-9]{64}$/.test(name)).length, 0,
          'the compiler must consume bundled objects rather than compile fallback objects');
        if (target === 'native') assert.equal(run(artifact, []).stdout, '42\n');
        else {
          const module = new WebAssembly.Module(await readFile(artifact));
          assert.deepEqual(WebAssembly.Module.imports(module), []);
          assert.equal(new WebAssembly.Instance(module).exports.tz_answer(), 3n);
        }
      }
    }
    // The native C runtime of a program that writes through IO is the bundle's io.c part.
    const taskProject = path.join(directory, 'prebuilt-io');
    await mkdir(taskProject);
    await writeFile(path.join(taskProject, 'Main.tz'), 'IO {\n    do! IO.puts "2"\n}\n');
    const taskArtifact = path.join(directory, `prebuilt-io-app${suffix}`);
    run(compiler, ['build', taskProject, '-O0', '-o', taskArtifact], { env: bundled });
    assert.equal(run(taskArtifact, []).stdout, '2\n');
    const runtimeCache = path.join(bundled.TSUZURI_CACHE_DIR, 'runtime');
    const taskObjects = await readdir(runtimeCache).catch(error => {
      if (error.code === 'ENOENT') return [];
      throw error;
    });
    assert.equal(taskObjects.filter(name => /^[a-f0-9]{64}$/.test(name)).length, 0,
      'the native C runtime must also be consumed from the bundle');
    const corrupt = runtime.objects.find(item => item.file === 'numeric-native-O0.o');
    const corruptPath = path.join(tools, 'share/runtime', corrupt.file);
    const originalObject = await readFile(corruptPath);
    const originalObjectRef = path.join(directory, 'prebuilt-numeric-ref.o');
    await writeFile(originalObjectRef, originalObject);
    // Integer text is part of the module, so only a float's text needs the numeric object that was just corrupted.
    await writeFile(path.join(numeric, 'Main.tz'), 'export def answer :: i64 = (str 4.5).length\n43\n');
    const fallback = path.join(directory, `prebuilt-fallback${suffix}`);
    run(compiler, ['build', numeric, '-O0', '-o', fallback], {
      env: { ...bundled, TSUZURI_CACHE_DIR: path.join(directory, 'prebuilt-clean-ref-cache') },
    });
    const cleanFingerprint = artifactFingerprint(fallback);
    await writeFile(corruptPath, 'corrupt');
    run(compiler, ['build', numeric, '-O0', '-o', fallback], { env: bundled });
    assert.equal(run(fallback, []).stdout, '43\n');
    const fallbackKeys = (await readdir(runtimeCache)).filter(name => /^[a-f0-9]{64}$/.test(name));
    assert.equal(fallbackKeys.length, 1,
      'a corrupt object must trigger a source compile, not a link failure');
    // PB48 S3/D6: bundled prebuilt configurations must still compile the full `numeric` unit on fallback,
    // matching the bundled prebuilt object byte-for-byte (modulo COFF object timestamps).
    assert.equal(
      artifactFingerprint(path.join(runtimeCache, fallbackKeys[0], 'artifact')),
      artifactFingerprint(originalObjectRef),
      'PB48 D6: corrupt prebuilt fallback must rebuild the exact full numeric object',
    );
    // Also verify the linked executable on every host whose bundled linker emits deterministic non-debug
    // executables (win32-x64 zig cc adds non-`-c` PE debug/checksum metadata when linking).
    if (!(process.platform === 'win32' && process.arch === 'x64')) {
      assert.equal(artifactFingerprint(fallback), cleanFingerprint,
        'PB48 D6: corrupt prebuilt fallback must match prebuilt executable');
    }
    await writeFile(corruptPath, originalObject);
    const disabledRoot = path.join(directory, 'prebuilt-no-cache');
    run(compiler, ['build', numeric, '-O0', '--no-cache', '-o', fallback],
      { env: { ...bundled, TSUZURI_CACHE_DIR: disabledRoot } });
    assert.equal(run(fallback, []).stdout, '43\n');
    await assert.rejects(readdir(disabledRoot), { code: 'ENOENT' });
    // PB51 Phase 2: empty TSUZURI_CACHE_DIR (without --no-cache) skips build-cache work while still
    // consuming prebuilt runtime objects from the bundled distribution.
    const emptyRootOut = path.join(directory, `prebuilt-empty-cache-dir${suffix}`);
    const emptyRootResult = run(compiler, ['build', numeric, '-O0', '-o', emptyRootOut],
      { env: { ...bundled, TSUZURI_CACHE_DIR: '' } });
    assert.match(emptyRootResult.stderr, /build cache disabled: no cache directory is configured/,
      'empty TSUZURI_CACHE_DIR must reach the compiler and report disabled build cache');
    const emptyRootReport = JSON.parse(emptyRootResult.stderr.trim().split(/\r?\n/).at(-1));
    const emptyRootTools = emptyRootReport.phases.filter(phase => phase.name.startsWith('tool.') && phase.name !== 'tool.backend.fast');
    assert.equal(emptyRootTools.length, 1,
      `empty TSUZURI_CACHE_DIR must still consume bundled prebuilt objects (${emptyRootTools.map(phase => phase.name).join(', ')})`);
    assert.equal(run(emptyRootOut, []).stdout, '43\n');
    // The bundle holds no -Os/-Oz objects: the runtime compiles from its embedded source with the bundled tools.
    for (const target of ['native', 'wasm32']) {
      const artifact = path.join(directory, `prebuilt-size${target === 'native' ? suffix : '.wasm'}`);
      run(compiler, ['build', numeric, '--target', target, '-Oz', '-o', artifact], { env: bundled });
      if (target === 'native') assert.equal(run(artifact, []).stdout, '43\n');
      else assert.deepEqual(WebAssembly.Module.imports(new WebAssembly.Module(await readFile(artifact))), []);
    }
    console.log('Relocated prebuilt numeric/math objects: native/WASM O0/O3 consumed and executed.');
  }
  for (const optimization of ['-O0', '-O3', '-Os', '-Oz']) {
    const artifact = path.join(directory, 'kernel.wasm');
    run(compiler, ['build', kernel, '--target', 'wasm32', optimization, '--no-cache', '-o', artifact]);
    const wasm = await WebAssembly.instantiate(await readFile(artifact));
    assert.equal(wasm.instance.exports.tz_answer(), 42n);
    console.log(`Bundled WASM ${optimization}: linked and executed.`);
  }
  run(compiler, ['fmt', path.join(kernel, 'Main.tz')]);
  const created = path.join(directory, 'new app');
  run(compiler, ['new', created, '--namespace', 'Acme::Smoke']);
  assert.match(await readFile(path.join(created, 'Tsuzuri.toml'), 'utf8'), /^namespace = "Acme::Smoke"$/m);
  const greeting = path.join(directory, `greeting${suffix}`);
  const greetingBuild = run(compiler, ['build', created, '--no-cache', '-o', greeting]);
  assert.doesNotMatch(greetingBuild.stderr, /-Wunused-command-line-argument/);
  assert.equal(run(greeting, []).stdout, 'Hello, Tsuzuri!\n');
  const small = path.join(directory, `small${suffix}`);
  const smallBuild = run(compiler, ['build', created, '-Oz', '--strip', '--no-cache', '-o', small]);
  assert.doesNotMatch(smallBuild.stderr, /-Wunused-command-line-argument/);
  assert.equal(run(small, []).stdout, 'Hello, Tsuzuri!\n');
  console.log('Bundled native -Oz --strip: linked and executed.');
  await mkdir(path.join(created, 'Shapes'));
  await writeFile(path.join(created, 'Shapes', 'Square.tz'), 'namespace Acme::Smoke::Shapes\n\ndef side :: i64 -> i64 = \\x -> x * 2\n');
  await writeFile(path.join(created, 'Main.tz'), 'namespace Acme::Smoke\n\nusing Acme::Smoke::Shapes\n\ndef main :: unit -> i32 = \\() ->\n    do! IO.puts (Square.side 20 + Shapes::Square.side 1)\n    0\n');
  const application = path.join(directory, `namespaces${suffix}`);
  run(compiler, ['build', created, '--no-cache', '-o', application]);
  assert.equal(run(application, []).stdout, '42\n');
  console.log('New project: tsuzuri new template, namespace, and using passed.');
  // W37: `-O0`-equivalent C compiles trap UBSan instead of referencing Zig's runtime, so objects
  // link cleanly with `-O2`, wasm-ld, MSVC, and system linkers.
  const launcher = path.join(tools, 'bin', `tsuzuri-clang${suffix}`);
  const hasZig = !(process.platform === 'win32' && process.arch === 'arm64');
  const ubsanDir = path.join(directory, 'ubsan');
  await mkdir(ubsanDir);
  const ubC = path.join(ubsanDir, 'ub.c');
  const ubMainC = path.join(ubsanDir, 'ub-main.c');
  const ubObj = path.join(ubsanDir, 'ub.o');
  const ubExe = path.join(ubsanDir, `ub${suffix}`);
  await writeFile(ubC, 'int tz_ub_add(int a, int b) { return a + b; }\n');
  await writeFile(ubMainC, [
    '#include <stdio.h>',
    'int tz_ub_add(int a, int b);',
    'int main(int argc, char **argv) {',
    '    (void)argv;',
    '    printf("%d\\n", tz_ub_add(argc > 1 ? 2147483647 : 40, argc > 1 ? 1 : 2));',
    '    return 0;',
    '}',
    '',
  ].join('\n'));
  run(launcher, ['-c', ubC, '-o', ubObj]);
  run(launcher, ['-O2', ubMainC, ubObj, '-o', ubExe]);
  assert.equal(run(ubExe, []).stdout.replace(/\r\n/g, '\n'), '42\n');
  if (hasZig) {
    const trapped = spawnSync(ubExe, ['trap'], { cwd: directory, env: environment, encoding: 'utf8', timeout: 180000 });
    assert.ifError(trapped.error);
    assert.equal(trapped.stdout, '');
    if (process.platform === 'win32') {
      assert.equal(trapped.status, 0xC000001D, `expected 0xC000001D, got ${trapped.status}`);
    } else {
      assert.notEqual(trapped.signal, null, `expected trap signal, got status=${trapped.status}`);
    }
    const compareDir = path.join(ubsanDir, 'compare');
    await mkdir(compareDir);
    await writeFile(path.join(compareDir, 'ub.c'), 'int tz_ub_add(int a, int b) { return a + b; }\n');
    const zigArch = process.arch === 'x64' ? 'x86_64' : 'aarch64';
    const zigSystem = process.platform === 'darwin' ? 'macos.12.0'
      : process.platform === 'linux' ? 'linux-musl' : 'windows-gnu';
    const compareEnv = { ...environment };
    delete compareEnv.MACOSX_DEPLOYMENT_TARGET;
    run(launcher, ['-O2', '-c', 'ub.c', '-o', 'a.o'], { cwd: compareDir, env: compareEnv });
    run(path.join(tools, 'zig', `zig${suffix}`), ['cc', '-target', `${zigArch}-${zigSystem}`, '-g0', '-s', '-O2', '-c', 'ub.c', '-o', 'b.o'],
      { cwd: compareDir, env: compareEnv });
    assert.equal(
      Buffer.compare(await readFile(path.join(compareDir, 'a.o')), await readFile(path.join(compareDir, 'b.o'))),
      0,
      'launcher -O2 compile without -g must match direct zig cc -g0 -s byte for byte',
    );
    run(launcher, ['-O2', '-g', '-c', 'ub.c', '-o', 'ag.o'], { cwd: compareDir, env: compareEnv });
    run(path.join(tools, 'zig', `zig${suffix}`), ['cc', '-target', `${zigArch}-${zigSystem}`, '-O2', '-g', '-c', 'ub.c', '-o', 'bg.o'],
      { cwd: compareDir, env: compareEnv });
    assert.equal(
      Buffer.compare(await readFile(path.join(compareDir, 'ag.o')), await readFile(path.join(compareDir, 'bg.o'))),
      0,
      'launcher -O2 -g compile must match direct zig cc -g byte for byte',
    );
    const wasiDir = path.join(ubsanDir, 'wasi-o0');
    await mkdir(wasiDir);
    await writeFile(path.join(wasiDir, 'Main.tz'), 'def main :: unit -> i32 = \\() ->\n    do! IO.puts "hi"\n    0\n');
    const wasiModule = path.join(ubsanDir, 'wasi-o0.wasm');
    run(compiler, ['build', wasiDir, '--target', 'wasm32', '--wasm-host', 'wasi', '-O0', '--no-cache', '-o', wasiModule]);
    const wasiRun = run(process.execPath, [
      '--input-type=module',
      '-e',
      'import { readFileSync } from "node:fs"; import { WASI } from "node:wasi";'
        + ' const w = new WASI({ version: "preview1" });'
        + ' const m = await WebAssembly.compile(readFileSync(process.argv[1]));'
        + ' const i = await WebAssembly.instantiate(m, w.getImportObject());'
        + ' process.exitCode = w.start(i) ?? 0;',
      wasiModule,
    ]);
    assert.equal(wasiRun.stdout, 'hi\n');
    if (process.platform === 'linux') {
      const linuxObjDir = path.join(ubsanDir, 'linux-obj-o0');
      await mkdir(linuxObjDir);
      await writeFile(path.join(linuxObjDir, 'Main.tz'),
        'export def greet :: i64 -> i64 = \\x ->\n    do! IO.puts "hi"\n    x + 41\n');
      const linuxObj = path.join(ubsanDir, 'linux-obj-o0.o');
      const linuxHostC = path.join(ubsanDir, 'linux-obj-host.c');
      const linuxHostExe = path.join(ubsanDir, 'linux-obj-host');
      await writeFile(linuxHostC, [
        '#include <stdint.h>',
        'int64_t tz_greet(int64_t x);',
        'int main(void) { return tz_greet(1) == 42 ? 0 : 1; }',
        '',
      ].join('\n'));
      run(compiler, ['build', linuxObjDir, '--emit', 'object', '-O0', '--no-cache', '-o', linuxObj]);
      run(launcher, ['-O2', linuxHostC, linuxObj, '-o', linuxHostExe]);
      assert.equal(run(linuxHostExe, []).stdout, 'hi\n');
    }
    console.log('Bundled Debug UBSan trap: C -O0/-O2 link, trap exit, -O2 parity, and wasm32 -O0 WASI passed.');
  }
  if (process.platform === 'darwin') {
    // GA15: bundled macOS (zig cc) links must keep relocated constants (closure descriptors, nested
    // const arrays, C runtime tables) in SG_READ_ONLY __DATA_CONST,__const, never writable __DATA,__const.
    // Note: otool/nm must run with the original process.env because `environment` deliberately sets
    // missing DEVELOPER_DIR/SDKROOT paths that make Apple's xcrun shims fail.
    const ga15Dir = path.join(directory, 'ga15-hardening');
    const ga15Hello = path.join(ga15Dir, 'hello');
    const ga15Reloc = path.join(ga15Dir, 'reloc');
    const ga15Probe = path.join(ga15Dir, 'probe');
    await mkdir(ga15Hello, { recursive: true });
    await mkdir(ga15Reloc, { recursive: true });
    await mkdir(ga15Probe, { recursive: true });
    await writeFile(path.join(ga15Hello, 'Main.tz'), 'def main :: unit -> i32 = \\() ->\n    do! IO.puts "hello"\n    0\n');
    await writeFile(path.join(ga15Reloc, 'Main.tz'), [
      'const GRID: [[i64]] = [[10, 20], [30, 40]]',
      'def add :: i64 -> i64 -> i64 = \\a b -> a + b',
      'def mul :: i64 -> i64 -> i64 = \\a b -> a * b',
      'def main :: Array<string> -> i32 = \\args ->',
      '    let idx = args.length % 2',
      '    let fns: [i64 -> i64] = [add 30, mul 2]',
      '    let f = fns[idx]',
      '    let row = ref GRID[idx]',
      '    do! IO.puts (str (f (deref row)[1]))',
      '    0',
      '',
    ].join('\n'));
    const probeC = path.join(ga15Probe, 'probe.c');
    const probeObj = path.join(ga15Probe, 'probe.o');
    await writeFile(probeC, GA15_WRITE_PROBE_C);
    run(launcher, ['-c', '-O1', probeC, '-o', probeObj]);
    await writeFile(path.join(ga15Probe, 'Main.tz'), [
      '@trusted',
      'extern "ga15_probe" def ga15_probe :: unit -> i32',
      'const GRID: [[i64]] = [[10, 20], [30, 40]]',
      'def add :: i64 -> i64 -> i64 = \\a b -> a + b',
      'def mul :: i64 -> i64 -> i64 = \\a b -> a * b',
      'def main :: Array<string> -> i32 = \\args ->',
      '    let idx = args.length % 2',
      '    let fns: [i64 -> i64] = [add 1, mul 2]',
      '    let f = fns[idx]',
      '    let row = ref GRID[idx]',
      '    do! IO.puts (str (f (deref row)[0]))',
      '    ga15_probe ()',
      '',
    ].join('\n'));
    for (const optimization of ['-O0', '-O3']) {
      const helloExe = path.join(ga15Dir, `hello${optimization}`);
      run(compiler, ['build', ga15Hello, optimization, '--no-cache', '-o', helloExe]);
      assert.equal(run(helloExe, []).stdout, 'hello\n');
      assert.deepEqual(machoViolations(helloExe, process.env), [], `bundled hello ${optimization}`);

      const relocExe = path.join(ga15Dir, `reloc${optimization}`);
      run(compiler, ['build', ga15Reloc, optimization, '--no-cache', '-o', relocExe]);
      assert.equal(run(relocExe, []).stdout, '50\n');
      assert.deepEqual(machoViolations(relocExe, process.env), [], `bundled reloc ${optimization}`);
      const { segments } = machoHeader(relocExe, process.env);
      const dataConst = segments.find(segment => segment.name === '__DATA_CONST');
      assert.ok(dataConst && (dataConst.flags & 0x10) !== 0 && dataConst.sections.includes('__const'),
        `bundled reloc ${optimization} missing SG_READ_ONLY __DATA_CONST,__const: ${JSON.stringify(segments)}`);

      const probeExe = path.join(ga15Dir, `probe${optimization}`);
      run(compiler, ['build', ga15Probe, optimization, '--no-cache', '--link', probeObj, '-o', probeExe]);
      assert.deepEqual(machoViolations(probeExe, process.env), [], `bundled probe ${optimization}`);
      const probed = spawnSync(probeExe, [], { cwd: directory, env: environment, encoding: 'utf8', timeout: 60000 });
      assert.ifError(probed.error);
      assert.ok(
        probed.signal === 'SIGBUS' || probed.signal === 'SIGSEGV',
        `bundled probe ${optimization}: expected SIGBUS/SIGSEGV writing __DATA_CONST,__const, got status=${probed.status} signal=${probed.signal}`,
      );
    }
    console.log('Bundled macOS hardening (GA15): relocated constants in SG_READ_ONLY __DATA_CONST,__const at -O0 and -O3 passed.');
  }
  const channelDir = path.join(ubsanDir, 'wasm-channel-o0');
  await mkdir(channelDir);
  await writeFile(path.join(channelDir, 'Main.tz'), [
    'export def answer :: i64 -> i64 = \\x ->',
    '    let ch: Channel<i64> = Channel.make 1',
    '    let _ = Channel.send ch x',
    '    match Channel.recv ch with',
    '    | Maybe.Some v -> v',
    '    | Maybe.None -> -1',
    '',
    'test "channel" =',
    '    assert (answer 3 == 3)',
    '',
  ].join('\n'));
  let nodeBinDir = path.dirname(process.execPath);
  if (process.platform !== 'win32') {
    nodeBinDir = path.join(ubsanDir, 'node-only');
    await mkdir(nodeBinDir);
    await symlink(process.execPath, path.join(nodeBinDir, 'node'));
  }
  const channelTest = run(compiler, ['test', channelDir, '--target', 'wasm32', '--json'], {
    env: { ...environment, PATH: `${environment.PATH}${path.delimiter}${nodeBinDir}` },
  });
  assert.match(channelTest.stdout, /"passed":1,"failed":0,"ignored":0/);
  console.log('Bundled wasm32 freestanding tzroutine (Channel) passed.');
  if (!discover) {
    // G51: building the prebuilt runtime objects twice in differently named staging directories with isolated Zig
    // caches must produce byte-identical objects and share/runtime/manifest.json on every supported host.
    const runtimeScript = path.join(path.dirname(fileURLToPath(import.meta.url)), 'runtime.mjs');
    const reproDir = path.join(directory, 'runtime-repro');
    const stageA = path.join(reproDir, '.toolchain-stage-aaa111');
    const stageB = path.join(reproDir, '.toolchain-stage-bbb222');
    const tmpA = path.join(reproDir, 'tmp-a'), tmpB = path.join(reproDir, 'tmp-b');
    const zigA = path.join(reproDir, 'zig-a'), zigB = path.join(reproDir, 'zig-b');
    for (const dir of [tmpA, tmpB, zigA, zigB]) { await mkdir(dir, { recursive: true }); }
    const envA = { ...environment, TMPDIR: tmpA, TMP: tmpA, TEMP: tmpA, ZIG_GLOBAL_CACHE_DIR: zigA, ZIG_LOCAL_CACHE_DIR: zigA };
    const envB = { ...environment, TMPDIR: tmpB, TMP: tmpB, TEMP: tmpB, ZIG_GLOBAL_CACHE_DIR: zigB, ZIG_LOCAL_CACHE_DIR: zigB };
    run(process.execPath, [runtimeScript, stageA, launcher], { env: envA });
    run(process.execPath, [runtimeScript, stageB, launcher], { env: envB });
    const manifestA = await readFile(path.join(stageA, 'share/runtime/manifest.json'), 'utf8');
    const manifestB = await readFile(path.join(stageB, 'share/runtime/manifest.json'), 'utf8');
    assert.equal(manifestA, manifestB, 'runtime manifest must be identical across staging directories');
    for (const item of JSON.parse(manifestA).objects) {
      const bytesA = await readFile(path.join(stageA, 'share/runtime', item.file));
      const bytesB = await readFile(path.join(stageB, 'share/runtime', item.file));
      assert.equal(Buffer.compare(bytesA, bytesB), 0, `runtime object ${item.file} differs across staging directories`);
      assert.ok(!bytesA.includes(Buffer.from('.toolchain-stage-')),
        `runtime object ${item.file} embeds a staging directory path`);
    }
    console.log(`Bundled runtime reproducibility (G51): ${JSON.parse(manifestA).objects.length} objects matched byte for byte across staging directories.`);
  }
  if (discover) {
    const rejected = run(compiler, ['build', kernel, '--target', 'wasm32', '--no-cache', '-o', path.join(directory, 'rejected.wasm')], {
      env: { ...environment, TSUZURI_WASM_LD: path.join(directory, 'not-a-linker') }, expectedCode: 1,
    });
    assert.match(rejected.stderr, /E2002/);
    console.log('Discovery: bundled tools found from PATH; an explicit variable still wins.');
  }
  console.log('Relocated toolchain passed without system compiler, SDK, or PATH tools.');
} finally {
  // Windows can keep a just-run executable locked for a moment (EBUSY).
  await rm(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}
