import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const compiler = resolve(process.argv[2] ?? 'target/release/tsuzuri');
const scratch = resolve('target/prebuilt-runtime-tests');
mkdirSync(scratch, { recursive: true });
const directory = mkdtempSync(join(scratch, 'run-'));
const suffix = process.platform === 'win32' ? '.exe' : '';
const cache = join(directory, 'cache'), log = join(directory, 'clang.log');
const clang = process.env.TSUZURI_CLANG ?? 'clang';
// The checks count the compiler calls of the one-module pipeline; codegen units are tested by codegen_units.mjs.
const env = { ...process.env, TSUZURI_CACHE_DIR: cache, PB01_LOG: log, TSUZURI_CODEGEN_UNITS: 'single',
  PB01_CLANG: /[\\/]/.test(clang) ? resolve(clang) : clang, TMPDIR: directory, TMP: directory, TEMP: directory };
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
function run(program, args, environment = env) {
  const result = spawnSync(program, args, { env: environment, encoding: 'utf8', timeout: 180000 });
  assert.ifError(result.error);
  assert.equal(result.status, 0, `${program} ${args.join(' ')}\n${result.stdout}\n${result.stderr}`);
  return result;
}
const entries = root => existsSync(root) ? readdirSync(root).filter(name => /^[0-9a-f]{64}$/.test(name)) : [];
function miss() {
  for (const name of entries(cache)) rmSync(join(cache, name), { recursive: true, force: true });
}
function calls() {
  return existsSync(log) ? readFileSync(log, 'utf8').trim().split('\n').filter(Boolean) : [];
}
function snapshot(root) {
  const files = {};
  function walk(directory, prefix = '') {
    for (const name of readdirSync(directory, { withFileTypes: true })) {
      const path = join(directory, name.name), label = `${prefix}/${name.name}`;
      if (name.isDirectory()) walk(path, label);
      else files[label] = hash(readFileSync(path));
    }
  }
  if (existsSync(root)) walk(root);
  return files;
}
try {
  // A native Rust shim works with MSVC too; no shell or POSIX executable-script assumption.
  const wrapperSource = join(directory, 'clang.rs'), wrapper = join(directory, `clang-spy${suffix}`);
  writeFileSync(wrapperSource, `
use std::{env,fs::OpenOptions,io::Write,path::Path,process::{Command,exit}};
fn main() {
 let mut args:Vec<_>=env::args_os().skip(1).collect();
 let compiler=env::var_os("PB01_CLANG").unwrap();
 // The spy hides the launcher name: preserve its MinGW executable-link convention.
 if cfg!(windows) && Path::new(&compiler).file_stem().is_some_and(|n| n=="tsuzuri-clang") {
  for arg in &mut args { if arg=="-Wl,/OPT:REF" { *arg="-Wl,--gc-sections".into(); } }
 }
 if !args.iter().any(|a| a=="--version" || a=="-dM") {
  let mut f=OpenOptions::new().create(true).append(true).open(env::var_os("PB01_LOG").unwrap()).unwrap();
  let line=format!("{:?}\n",args);
  f.write_all(line.as_bytes()).unwrap();
 }
 let status=Command::new(compiler).args(args).status().unwrap();
 exit(status.code().unwrap_or(1));
}`);
  run(process.env.RUSTC ?? 'rustc', ['--edition=2024', '-O', wrapperSource, '-o', wrapper]);
  env.TSUZURI_CLANG = wrapper;
  const project = join(directory, 'project');
  mkdirSync(project);
  const source = join(project, 'Main.tz');
  writeFileSync(source, 'export def value :: i64 = (str 42).length\n'
    + 'export def sine :: f64 -> f64 = \\x -> Math.sin x + Math.sqrt x\n'
    + 'export def math_checks :: bool =\n'
    + '    Math.cos 0.0 == 1.0 && Math.pow 2.0 3.0 == 8.0 && Math.log 1.0 == 0.0\n'
    + '    && Math.exp 0.0 == 1.0 && Math.sin 0.0 == 0.0\n'
    + '    && Math.is_nan (Math.sqrt (-1.0)) && str (Math.sqrt (-0.0)) == "-0"\n'
    + 'assert (math_checks())\n42\n');
  let victim;
  for (const optimization of ['-O0', '-O3']) {
    for (const target of ['native', 'wasm32', 'wasm32-simd']) {
      const output = join(directory, target === 'native' ? `app${suffix}` : 'app.wasm');
      const args = ['build', project, optimization, '--target', target === 'native' ? 'native' : 'wasm32',
        ...(target === 'wasm32-simd' ? ['--wasm-feature', 'simd128'] : []), '-o', output];
      const start = calls().length;
      run(compiler, args);
      if (target === 'native' && optimization === '-O0') victim = entries(join(cache, 'runtime'))[0];
      const cold = calls().slice(start);
      assert.equal(cold.filter(line => line.includes('"numeric-soft-format.ll"')).length, 1);
      assert.equal(cold.filter(line => line.includes('"math.ll"')).length, 1);
      miss();
      const warmStart = calls().length;
      run(compiler, args);
      assert.equal(calls().length - warmStart, 1, 'warm runtime only compiles/links user IR');
      if (target === 'native') {
        assert.equal(run(output, []).stdout.replaceAll('\r\n', '\n'), '42\n');
        if (process.platform !== 'win32') {
          const symbols = run('nm', ['-g', output]).stdout;
          for (const name of ['value', 'sine', 'math_checks']) {
            assert.match(symbols, new RegExp(`\\b_?tz_${name}\\b`), 'dead stripping must retain unused public exports');
          }
        }
      }
      else {
        const module = new WebAssembly.Module(readFileSync(output));
        assert.deepEqual(WebAssembly.Module.imports(module), []);
        const instance = new WebAssembly.Instance(module);
        assert.equal(instance.exports.tz_value(), 2n);
        assert.equal(instance.exports.tz_math_checks(), 1);
        assert.ok(Math.abs(instance.exports.tz_sine(1) - (Math.sin(1) + 1)) < 1e-15);
      }
      const oldCache = snapshot(cache);
      const independent = join(directory, `independent-${target}${target === 'native' ? suffix : '.wasm'}`);
      run(compiler, [...args.slice(0, -1), independent, '--no-cache']);
      assert.deepEqual(snapshot(cache), oldCache, '--no-cache must not read/update any cache');
      if (target === 'native') assert.equal(run(independent, []).stdout.replaceAll('\r\n', '\n'), '42\n');
      else {
        const module = new WebAssembly.Module(readFileSync(independent));
        assert.deepEqual(WebAssembly.Module.exports(module),
          WebAssembly.Module.exports(new WebAssembly.Module(readFileSync(output))));
        const instance = new WebAssembly.Instance(module);
        assert.equal(instance.exports.tz_value(), 2n);
        assert.equal(instance.exports.tz_math_checks(), 1);
        assert.equal(instance.exports.tz_sine(1), new WebAssembly.Instance(new WebAssembly.Module(readFileSync(output))).exports.tz_sine(1));
      }
    }
  }
  const abi = join(directory, 'abi');
  mkdirSync(abi);
  writeFileSync(join(abi, 'Main.tz'), 'export def value :: f64 -> f64 = \\x -> Math.sin x + Math.sqrt x\n');
  for (const emit of ['object', 'header']) {
    const output = join(directory, `cached.${emit}`), independent = join(directory, `independent.${emit}`);
    run(compiler, ['build', abi, '-O0', '--emit', emit, '-o', output]);
    run(compiler, ['build', abi, '-O0', '--emit', emit, '-o', independent, '--no-cache']);
    const actual = readFileSync(output), expected = readFileSync(independent);
    if (emit === 'object' && process.platform === 'win32') {
      // COFF embeds the current time in its file header.
      actual.fill(0, 4, 8);
      expected.fill(0, 4, 8);
    }
    assert.deepEqual(actual, expected,
      `${emit} output must stay independent of runtime object selection`);
  }
  for (const optimization of ['-O0', '-O3']) {
    const output = join(directory, `tzroutines${suffix}`);
    const args = ['build', resolve('examples/tzroutines'), optimization, '-o', output];
    const start = calls().length;
    run(compiler, args);
    assert.equal(calls().slice(start).filter(line => line.includes('"runtime.c"')).length, 1);
    miss();
    const warm = calls().length;
    run(compiler, args);
    assert.equal(calls().length - warm, 1);
    assert.equal(run(output, []).stdout.replaceAll('\r\n', '\n'), '21325334000\n');
  }
  miss();
  const invalidated = join(directory, `invalidation${suffix}`);
  const priorCalls = calls().length;
  run(compiler, ['build', project, '-O0', '-o', invalidated],
    { ...env, SOURCE_DATE_EPOCH: process.env.SOURCE_DATE_EPOCH === '1' ? '2' : '1' });
  assert.equal(calls().slice(priorCalls).filter(line => line.includes('"numeric-soft-format.ll"')).length, 1,
    'SDK/build environment changes must invalidate runtime objects');
  const runtimeRoot = join(cache, 'runtime');
  writeFileSync(join(runtimeRoot, victim, 'artifact'), 'corrupt');
  miss();
  const native = join(directory, `corruption${suffix}`);
  run(compiler, ['build', project, '-O0', '-o', native]);
  assert.equal(run(native, []).stdout.replaceAll('\r\n', '\n'), '42\n');
  // Every published object must have a complete matching metadata record.
  for (const key of entries(runtimeRoot)) {
    const manifest = JSON.parse(readFileSync(join(runtimeRoot, key, 'metadata.json')));
    assert.equal(manifest.files.artifact.sha256, hash(readFileSync(join(runtimeRoot, key, 'artifact'))));
  }
  const concurrentRoot = join(directory, 'concurrent');
  await Promise.all(Array.from({ length: 4 }, (_, index) => new Promise((yes, no) => {
    const child = spawn(compiler, ['build', project, '-O0', '-o', join(directory, `race-${index}${suffix}`)],
      { env: { ...env, TSUZURI_CACHE_DIR: concurrentRoot }, stdio: ['ignore', 'pipe', 'pipe'] });
    let error = ''; child.stderr.on('data', bytes => error += bytes);
    child.on('error', no); child.on('exit', status => status === 0 ? yes() : no(new Error(error)));
  })));
  for (const key of entries(join(concurrentRoot, 'runtime'))) {
    const root = join(concurrentRoot, 'runtime', key), metadata = JSON.parse(readFileSync(join(root, 'metadata.json')));
    assert.equal(metadata.files.artifact.sha256, hash(readFileSync(join(root, 'artifact'))));
  }
  assert.equal(readdirSync(join(concurrentRoot, 'runtime')).filter(name => /^\.lock-|^\.tsuzuri-/.test(name) && name !== '.tsuzuri-cache').length, 0);
  const disabled = join(directory, 'disabled-cache');
  run(compiler, ['build', project, '-O0', '--no-cache', '-o', native], { ...env, TSUZURI_CACHE_DIR: disabled });
  assert.equal(existsSync(disabled), false);
  const brokenRoot = join(directory, 'file-not-directory');
  writeFileSync(brokenRoot, 'not a cache');
  run(compiler, ['build', project, '-O0', '-o', native], { ...env, TSUZURI_CACHE_DIR: brokenRoot });
  assert.equal(run(native, []).stdout.replaceAll('\r\n', '\n'), '42\n');
  // PB47: wasm32 fast-backend builds (auto -O0 and explicit --backend fast) without the clang-spy
  // wrapper must wait for numeric/math runtime objects before wasm_multivalue inspects them.
  const fastWasmProject = join(directory, 'fast-wasm-float');
  mkdirSync(fastWasmProject);
  writeFileSync(
    join(fastWasmProject, 'Main.tz'),
    'export def format_check :: bool =\n'
      + '    str 3.25 == "3.25" && str (-0.5) == "-0.5" && Math.sin 0.0 == 0.0\n'
      + '    && (((7i64 as i128) * 1000000007i128) / 7i128) as i64 == 1000000007\n'
  );
  const directEnv = { ...process.env, TSUZURI_CODEGEN_UNITS: 'single', TMPDIR: directory, TMP: directory, TEMP: directory };
  for (const [label, extra] of [['auto', []], ['explicit', ['--backend', 'fast']]]) {
    const coldCache = join(directory, `fast-wasm-cache-${label}`);
    const wasmOut = join(directory, `fast-wasm-${label}.wasm`);
    const built = run(
      compiler,
      ['build', fastWasmProject, '-O0', '--target', 'wasm32', ...extra, '-o', wasmOut],
      { ...directEnv, TSUZURI_CACHE_DIR: coldCache },
    );
    assert.equal(built.stderr, '', `wasm32 fast-backend (${label}) must emit no wasm-ld warnings`);
    const module = new WebAssembly.Module(readFileSync(wasmOut));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    const instance = new WebAssembly.Instance(module);
    assert.equal(instance.exports.tz_format_check(), 1, `wasm32 fast-backend (${label}) output mismatch`);
  }

  // PB48: verify 6-family numeric runtime partitioning across native (runtime-object and embedded),
  // wasm32, and wasm64 (always embedded) at -O0 and -O3, plus D5 `--link` full-numeric fallback
  // and determinism across TSUZURI_THREADS=1 vs 8 and cold vs warm runtime cache.
  const hasMemory64 = (() => {
    try {
      // Minimal valid memory64 module (flags=0x04, initial=1).
      new WebAssembly.Module(new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x05, 0x03, 0x01, 0x04, 0x01]));
      return true;
    } catch {
      return false;
    }
  })();
  const familyCases = [
    {
      name: 'soft-format',
      expectedInput: '"numeric-soft-format.ll"',
      source: 'export def check :: i64 =\n'
        + '    let s = $"{3.25:.6f}"\n'
        + '    if s == "3.250000" && str (-0.0) == "-0" then 101 else 0\n'
        + 'check()\n',
      expected: '101',
    },
    {
      name: 'bid64',
      expectedInput: '"numeric-soft-format+soft-arith+bid64.ll"',
      source: 'export def check :: i64 =\n'
        + '    let sum = 0.1d64 + 0.2d64\n'
        + '    if sum == 0.3d64 && str sum == "0.3" then 202 else 0\n'
        + 'check()\n',
      expected: '202',
    },
    {
      name: 'fix',
      expectedInput: '"numeric-fix.ll"',
      source: 'export def check :: i64 =\n'
        + '    let a: fix64<2> = Fixed.from_raw 1250i64\n'
        + '    let b: fix64<2> = Fixed.from_raw 300i64\n'
        + '    if str (a * b) == "37.50" then 303 else 0\n'
        + 'check()\n',
      expected: '303',
    },
    {
      name: 'rat',
      expectedInput: '"numeric-rat.ll"',
      source: 'export def check :: i64 =\n'
        + '    let q = 1r64 / 3r64 + 1r64 / 6r64\n'
        + '    if q == 1r64 / 2r64 && str q == "1/2" then 404 else 0\n'
        + 'check()\n',
      expected: '404',
    },
    {
      name: 'all',
      expectedInput: '"numeric.ll"',
      source: 'export def check :: i64 =\n'
        + '    let a = $"{1.5:.2f}" == "1.50"\n'
        + '    let b = (1.5f128 + 2.5f128) == 4.0f128\n'
        + '    let c = str (1.2d32 + 0.3d32) == "1.5"\n'
        + '    let d = str (0.1d64 + 0.2d64) == "0.3"\n'
        + '    let f: fix64<2> = Fixed.from_raw 250i64\n'
        + '    let e = str (f * f) == "6.25"\n'
        + '    let g = str (1r64 / 3r64 + 2r64 / 3r64) == "1"\n'
        + '    if a && b && c && d && e && g then 505 else 0\n'
        + 'check()\n',
      expected: '505',
    },
  ];
  for (const fc of familyCases) {
    const fdir = join(directory, `pb48-${fc.name}`);
    mkdirSync(fdir);
    writeFileSync(join(fdir, 'Main.tz'), fc.source);
    const fcache = join(directory, `pb48-cache-${fc.name}`);
    const fenv = { ...env, TSUZURI_CACHE_DIR: fcache };
    for (const opt of ['-O0', '-O3']) {
      // Native runtime-object path (cached build)
      const nOut = join(directory, `pb48-${fc.name}-${opt}${suffix}`);
      const cStart = calls().length;
      run(compiler, ['build', fdir, opt, '-o', nOut], fenv);
      const famCalls = calls().slice(cStart);
      assert.equal(
        famCalls.filter(line => line.includes(fc.expectedInput)).length,
        1,
        `PB48 ${fc.name} ${opt} native expected ${fc.expectedInput} in ${famCalls.join('\n')}`,
      );
      assert.equal(run(nOut, []).stdout.replaceAll('\r\n', '\n').trim(), fc.expected);
      // Native embedded path (--no-cache and run)
      const embOut = join(directory, `pb48-${fc.name}-${opt}-nocache${suffix}`);
      run(compiler, ['build', fdir, opt, '--no-cache', '-o', embOut], fenv);
      assert.equal(run(embOut, []).stdout.replaceAll('\r\n', '\n').trim(), fc.expected);
      const ran = run(compiler, ['run', fdir, opt], fenv);
      assert.equal(ran.stdout.replaceAll('\r\n', '\n').trim(), fc.expected);
      // wasm32 runtime-object path
      const w32Out = join(directory, `pb48-${fc.name}-${opt}.wasm`);
      run(compiler, ['build', fdir, opt, '--target', 'wasm32', '-o', w32Out], fenv);
      const w32Inst = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(w32Out)));
      assert.equal(String(w32Inst.exports.tz_check()), fc.expected);
      // wasm64 (always embedded path)
      const w64Out = join(directory, `pb48-${fc.name}-${opt}-64.wasm`);
      run(compiler, ['build', fdir, opt, '--target', 'wasm64', '-o', w64Out], fenv);
      if (hasMemory64) {
        const w64Inst = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(w64Out)));
        assert.equal(String(w64Inst.exports.tz_check()), fc.expected);
      }
    }
  }
  // PB48 D5: `--link` C object referencing an unreferenced family (`tsuzuri_rat64_op`) forces full
  // `numeric.ll` on both runtime-object and embedded (`--no-cache`) paths.
  const linkDir = join(directory, 'pb48-link');
  mkdirSync(linkDir);
  const hostC = join(linkDir, 'host.c');
  const hostObj = join(linkDir, 'host.o');
  writeFileSync(
    hostC,
    '#include <stdint.h>\n'
      + 'extern int32_t tsuzuri_rat64_op(int64_t *n, int64_t *d, int64_t an, int64_t ad, int64_t bn, int64_t bd, int32_t op);\n'
      + 'int64_t tsuzuri_host_Main_pb48_host_rat(void) {\n'
      + '    int64_t n = 0, d = 1;\n'
      + '    tsuzuri_rat64_op(&n, &d, 1, 2, 1, 3, 0);\n'
      + '    return n * 10 + d;\n'
      + '}\n',
  );
  const hostArgs = ['-c', '-O2', ...(process.platform === 'darwin' ? ['-mmacosx-version-min=12.0'] : []), hostC, '-o', hostObj];
  run(clang, hostArgs);
  writeFileSync(
    join(linkDir, 'Main.tz'),
    'extern def pb48_host_rat :: unit -> i64\n'
      + 'def main :: unit -> i32 = \\() ->\n'
      + '    do! IO.puts $"{1.25:.2f}:{pb48_host_rat ()}"\n'
      + '    0\n',
  );
  const linkCache = join(directory, 'pb48-link-cache');
  const linkBin = join(directory, `pb48-link-app${suffix}`);
  const linkStart = calls().length;
  run(compiler, ['build', linkDir, '-O0', '--link', hostObj, '-o', linkBin], { ...env, TSUZURI_CACHE_DIR: linkCache });
  const linkCalls = calls().slice(linkStart);
  assert.equal(linkCalls.filter(line => line.includes('"numeric.ll"')).length, 1,
    `PB48 D5: --link build must compile full numeric.ll, got:\n${linkCalls.join('\n')}`);
  assert.equal(run(linkBin, []).stdout.replaceAll('\r\n', '\n').trim(), '1.25:56');
  const linkNoCache = join(directory, `pb48-link-nocache${suffix}`);
  run(compiler, ['build', linkDir, '-O0', '--no-cache', '--link', hostObj, '-o', linkNoCache], { ...env, TSUZURI_CACHE_DIR: linkCache });
  assert.equal(run(linkNoCache, []).stdout.replaceAll('\r\n', '\n').trim(), '1.25:56');

  // PB48 determinism: TSUZURI_THREADS=1 vs 8 and cold vs warm runtime cache produce identical outputs.
  const detProj = join(directory, 'pb48-soft-format');
  const detBin1 = join(directory, `pb48-det-1${suffix}`);
  const detBin8 = join(directory, `pb48-det-8${suffix}`);
  const detBinWarm = join(directory, `pb48-det-warm${suffix}`);
  const detCache1 = join(directory, 'pb48-det-cache-1');
  const detCache8 = join(directory, 'pb48-det-cache-8');
  run(compiler, ['build', detProj, '-O3', '-o', detBin1], { ...env, TSUZURI_CACHE_DIR: detCache1, TSUZURI_THREADS: '1', TSUZURI_JOBS: '1' });
  run(compiler, ['build', detProj, '-O3', '-o', detBin8], { ...env, TSUZURI_CACHE_DIR: detCache8, TSUZURI_THREADS: '8', TSUZURI_JOBS: '8' });
  // Delete whole-build root entry from detCache8 so runtime/ stays warm while project rebuilds.
  for (const name of readdirSync(detCache8)) {
    if (/^[0-9a-f]{64}$/.test(name)) rmSync(join(detCache8, name), { recursive: true, force: true });
  }
  run(compiler, ['build', detProj, '-O3', '-o', detBinWarm], { ...env, TSUZURI_CACHE_DIR: detCache8, TSUZURI_THREADS: '8', TSUZURI_JOBS: '8' });
  const rtEntries1 = entries(join(detCache1, 'runtime'));
  const rtEntries8 = entries(join(detCache8, 'runtime'));
  assert.deepEqual(rtEntries1, rtEntries8, 'PB48 runtime cache keys must match across TSUZURI_THREADS=1 and 8');
  if (process.platform !== 'win32') {
    assert.equal(hash(readFileSync(detBin1)), hash(readFileSync(detBin8)), 'PB48 binaries must match across TSUZURI_THREADS=1 and 8');
    assert.equal(hash(readFileSync(detBin1)), hash(readFileSync(detBinWarm)), 'PB48 binaries must match across cold and warm runtime cache');
  }
  console.log('PB01+PB48: native/WASM O0/O3 cold/warm objects, 6-family partition, D5 --link fallback, determinism, no-cache independence, corruption, atomic races and unavailable-cache fallback passed.');
} finally {
  rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}
