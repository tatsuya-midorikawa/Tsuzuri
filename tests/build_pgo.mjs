// PB25: unit tests for scripts/build-pgo.mjs (argument parsing, RUSTFLAGS encoding,
// Rust-sysroot llvm-profdata resolution, Linux BOLT checks, LTO env, and training plan coverage).
//
// usage: node tests/build_pgo.mjs

import assert from 'node:assert/strict';
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import * as path from 'node:path';
import {
  applyLtoEnv,
  encodedRustflags,
  hasFastBackend,
  installBinary,
  parseArgs,
  passEnvs,
  resolveBoltTools,
  resolveLlvmProfdata,
  resolveWinArm64LinkerFlags,
  trainingPlan,
} from '../scripts/build-pgo.mjs';

const test = (name, fn) => {
  fn();
  console.log(`build-pgo: ${name} passed`);
};

test('parseArgs handles defaults, repeatable features, and valid options', () => {
  const defaults = parseArgs([], '/work', '');
  assert.deepEqual(defaults.features, []);
  assert.equal(defaults.lto, 'default');
  assert.equal(defaults.bolt, false);
  assert.equal(defaults.verifyAgainst, null);
  assert.equal(defaults.keepTemp, false);
  assert.equal(defaults.help, false);
  assert.ok(defaults.out.endsWith(path.join('target', 'release', 'tsuzuri')));

  const custom = parseArgs(
    ['--features', 'fast-backend,fast-backend', '--out', 'dist/tsuzuri.exe', '--lto', 'fat', '--bolt', '--verify-against', 'base/tsuzuri.exe', '--keep-temp'],
    '/work',
    '.exe',
  );
  assert.deepEqual(custom.features, ['fast-backend']);
  assert.equal(hasFastBackend(custom.features), true);
  assert.equal(custom.out, path.resolve('/work', 'dist/tsuzuri.exe'));
  assert.equal(custom.lto, 'fat');
  assert.equal(custom.bolt, true);
  assert.equal(custom.verifyAgainst, path.resolve('/work', 'base/tsuzuri.exe'));
  assert.equal(custom.keepTemp, true);
});

test('parseArgs rejects unknown flags, missing values, and invalid --lto values', () => {
  assert.throws(() => parseArgs(['--unknown']), /unknown option/);
  assert.throws(() => parseArgs(['--out']), /requires a value/);
  assert.throws(() => parseArgs(['--features', '']), /requires a value/);
  assert.throws(() => parseArgs(['--lto', 'ultra']), /invalid --lto/);
});

test('encodedRustflags preserves existing RUSTFLAGS and paths with spaces via 0x1f', () => {
  const fromRustflags = encodedRustflags(
    { RUSTFLAGS: '-C target-feature=+crt-static' },
    ['-Cprofile-generate=C:\\Users\\My User\\pgo dir'],
  );
  assert.equal(fromRustflags.RUSTFLAGS, undefined);
  assert.deepEqual(fromRustflags.CARGO_ENCODED_RUSTFLAGS.split('\x1f'), [
    '-C',
    'target-feature=+crt-static',
    '-Cprofile-generate=C:\\Users\\My User\\pgo dir',
  ]);

  const fromEncoded = encodedRustflags(
    { CARGO_ENCODED_RUSTFLAGS: '-C\x1ftarget-feature=+crt-static', RUSTFLAGS: 'ignored-when-encoded-present' },
    ['-Cprofile-use=/tmp/with space/merged.profdata', '-Cllvm-args=-pgo-warn-missing-function'],
  );
  assert.equal(fromEncoded.RUSTFLAGS, undefined);
  assert.deepEqual(fromEncoded.CARGO_ENCODED_RUSTFLAGS.split('\x1f'), [
    '-C',
    'target-feature=+crt-static',
    '-Cprofile-use=/tmp/with space/merged.profdata',
    '-Cllvm-args=-pgo-warn-missing-function',
  ]);

  const fromEmptyEncoded = encodedRustflags(
    { CARGO_ENCODED_RUSTFLAGS: '', RUSTFLAGS: '-C target-cpu=native' },
    ['-Cprofile-generate=/tmp/pgo'],
  );
  assert.equal(fromEmptyEncoded.RUSTFLAGS, undefined);
  assert.deepEqual(fromEmptyEncoded.CARGO_ENCODED_RUSTFLAGS.split('\x1f'), ['-Cprofile-generate=/tmp/pgo']);
});

test('applyLtoEnv configures release LTO settings without mutating input env', () => {
  const base = { PATH: '/bin' };
  assert.deepEqual(applyLtoEnv(base, 'default'), { PATH: '/bin' });
  assert.equal(applyLtoEnv(base, 'off').CARGO_PROFILE_RELEASE_LTO, 'false');
  const thin = applyLtoEnv(base, 'thin');
  assert.equal(thin.CARGO_PROFILE_RELEASE_LTO, 'thin');
  assert.equal(thin.CARGO_PROFILE_RELEASE_CODEGEN_UNITS, '1');
  const fat = applyLtoEnv(base, 'fat');
  assert.equal(fat.CARGO_PROFILE_RELEASE_LTO, 'fat');
  assert.equal(fat.CARGO_PROFILE_RELEASE_CODEGEN_UNITS, '1');
  assert.equal(base.CARGO_PROFILE_RELEASE_LTO, undefined);
});

test('passEnvs uses identical LTO settings in Pass 1 and Pass 2 so crate hashes match', () => {
  for (const lto of ['default', 'off', 'thin', 'fat']) {
    const linkerFlags = lto === 'fat' ? ['-Clinker=C:\\sysroot\\bin\\rust-lld.exe', '-Clinker-flavor=lld-link'] : [];
    const { pass1, pass2 } = passEnvs(
      { RUSTFLAGS: '-C target-feature=+crt-static' },
      { profrawDir: '/pgo/raw', mergedProfile: '/pgo/merged.profdata', lto, bolt: lto === 'thin', linkerFlags },
    );
    assert.equal(pass1.CARGO_PROFILE_RELEASE_LTO, pass2.CARGO_PROFILE_RELEASE_LTO);
    assert.equal(pass1.CARGO_PROFILE_RELEASE_CODEGEN_UNITS, pass2.CARGO_PROFILE_RELEASE_CODEGEN_UNITS);
    assert.equal(pass1.CARGO_INCREMENTAL, '0');
    assert.equal(pass2.CARGO_INCREMENTAL, '0');
    assert.equal(pass1.CARGO_PROFILE_RELEASE_STRIP, lto === 'thin' ? 'none' : undefined);
    assert.equal(pass2.CARGO_PROFILE_RELEASE_STRIP, lto === 'thin' ? 'none' : undefined);
    assert.ok(pass1.CARGO_ENCODED_RUSTFLAGS.includes('-Cprofile-generate=/pgo/raw'));
    assert.ok(pass2.CARGO_ENCODED_RUSTFLAGS.includes('-Cprofile-use=/pgo/merged.profdata'));
    assert.equal(pass2.CARGO_ENCODED_RUSTFLAGS.includes('-Clink-arg=-Wl,--emit-relocs'), lto === 'thin');
    assert.equal(pass1.CARGO_ENCODED_RUSTFLAGS.includes('-Clinker-flavor=lld-link'), lto === 'fat');
    assert.equal(pass2.CARGO_ENCODED_RUSTFLAGS.includes('-Clinker-flavor=lld-link'), lto === 'fat');
  }
});

test('resolveWinArm64LinkerFlags selects bundled rust-lld only on win32-arm64', () => {
  assert.deepEqual(resolveWinArm64LinkerFlags({ platform: 'win32', arch: 'x64' }), []);
  assert.deepEqual(resolveWinArm64LinkerFlags({ platform: 'linux', arch: 'arm64' }), []);
  const armLib = 'C:\\Users\\runneradmin\\.rustup\\toolchains\\stable-aarch64-pc-windows-msvc\\lib\\rustlib\\aarch64-pc-windows-msvc\\lib';
  const expectedLld = 'C:\\Users\\runneradmin\\.rustup\\toolchains\\stable-aarch64-pc-windows-msvc\\lib\\rustlib\\aarch64-pc-windows-msvc\\bin\\rust-lld.exe';
  assert.deepEqual(
    resolveWinArm64LinkerFlags({
      platform: 'win32',
      arch: 'arm64',
      run: () => `${armLib}\r\n`,
      exists: (candidate) => candidate === expectedLld,
    }),
    [`-Clinker=${expectedLld}`, '-Clinker-flavor=lld-link'],
  );
  assert.throws(
    () => resolveWinArm64LinkerFlags({ platform: 'win32', arch: 'arm64', run: () => `${armLib}\n`, exists: () => false }),
    /rust-lld\.exe/,
  );
});

test('installBinary atomically replaces an existing destination without leaving temp files', () => {
  const dir = mkdtempSync(path.join(tmpdir(), 'tsuzuri-build-pgo-install-'));
  try {
    const src = path.join(dir, 'src-bin');
    const dst = path.join(dir, 'out', 'tsuzuri');
    writeFileSync(src, 'new-binary-bytes');
    installBinary(src, dst, process.platform);
    assert.equal(readFileSync(dst, 'utf8'), 'new-binary-bytes');
    writeFileSync(src, 'updated-binary-bytes');
    installBinary(src, dst, process.platform);
    assert.equal(readFileSync(dst, 'utf8'), 'updated-binary-bytes');
    assert.deepEqual(readdirSync(path.dirname(dst)), ['tsuzuri']);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('resolveLlvmProfdata locates Rust sysroot llvm-profdata on Windows and POSIX', () => {
  const winLib = 'C:\\Users\\dev\\.rustup\\toolchains\\stable-x86_64-pc-windows-msvc\\lib\\rustlib\\x86_64-pc-windows-msvc\\lib';
  const expectedWin = 'C:\\Users\\dev\\.rustup\\toolchains\\stable-x86_64-pc-windows-msvc\\lib\\rustlib\\x86_64-pc-windows-msvc\\bin\\llvm-profdata.exe';
  assert.equal(
    resolveLlvmProfdata({
      env: {},
      platform: 'win32',
      run: () => `${winLib}\r\n`,
      exists: (candidate) => candidate === expectedWin,
    }),
    expectedWin,
  );

  const posixLib = '/home/dev/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/lib/rustlib/x86_64-unknown-linux-gnu/lib';
  const expectedPosix = '/home/dev/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/lib/rustlib/x86_64-unknown-linux-gnu/bin/llvm-profdata';
  assert.equal(
    resolveLlvmProfdata({
      env: {},
      platform: 'linux',
      run: () => `${posixLib}\n`,
      exists: (candidate) => candidate === expectedPosix,
    }),
    expectedPosix,
  );

  assert.throws(
    () => resolveLlvmProfdata({ env: {}, platform: 'darwin', run: () => `${posixLib}\n`, exists: () => false }),
    /rustup component add llvm-tools/,
  );

  assert.throws(
    () => resolveLlvmProfdata({ env: { LLVM_PROFDATA: '/nonexistent/tsuzuri-llvm-profdata-missing' }, platform: 'linux' }),
    /LLVM_PROFDATA/,
  );
});

test('resolveBoltTools enforces Linux and checks llvm-bolt and merge-fdata', () => {
  assert.throws(() => resolveBoltTools({ platform: 'win32', env: {} }), /only supported on Linux/);
  assert.throws(() => resolveBoltTools({ platform: 'darwin', env: {} }), /only supported on Linux/);
  assert.throws(
    () => resolveBoltTools({ platform: 'linux', env: {}, exists: () => false, canRun: () => false }),
    /llvm-bolt/,
  );
  assert.throws(
    () => resolveBoltTools({
      platform: 'linux',
      env: { LLVM_BOLT: '/usr/bin/llvm-bolt' },
      exists: (p) => p === '/usr/bin/llvm-bolt',
      canRun: () => false,
    }),
    /merge-fdata/,
  );
  assert.deepEqual(
    resolveBoltTools({
      platform: 'linux',
      env: { LLVM_PREFIX: '/usr/lib/llvm-21' },
      exists: (p) => p === '/usr/lib/llvm-21/bin/llvm-bolt' || p === '/usr/lib/llvm-21/bin/merge-fdata',
      canRun: () => false,
    }),
    { llvmBolt: '/usr/lib/llvm-21/bin/llvm-bolt', mergeFdata: '/usr/lib/llvm-21/bin/merge-fdata' },
  );
});

test('trainingPlan isolates caches and adapts fast-backend steps per host', () => {
  const workDir = path.resolve('/tmp/pgo-work');
  const plain = trainingPlan({ workDir, features: [], platform: 'linux', arch: 'x64' });
  assert.ok(plain.steps.some((step) => step.cache === ''), 'cold no-cache steps required');
  assert.ok(plain.steps.some((step) => step.cache === plain.cacheDir), 'isolated cache steps required');
  assert.ok(plain.steps.every((step) => step.cache === '' || step.cache === plain.cacheDir), 'no unisolated cache');
  assert.ok(plain.steps.some((step) => step.args.includes('wasm32') && step.args.includes('-O3')));
  assert.ok(plain.steps.some((step) => step.args[0] === 'doc'));
  assert.ok(plain.steps.some((step) => step.args[0] === 'fmt'));
  assert.ok(!plain.steps.some((step) => step.args.includes('--backend')));

  const fastX64 = trainingPlan({ workDir, features: ['fast-backend'], platform: 'win32', arch: 'x64' });
  const x64FastSteps = fastX64.steps.filter((step) => step.args.includes('--backend'));
  assert.equal(x64FastSteps.length, 2);
  assert.ok(x64FastSteps.every((step) => step.args[1] === fastX64.syn100Lib));

  const fastWinArm = trainingPlan({ workDir, features: ['fast-backend'], platform: 'win32', arch: 'arm64' });
  const winArmFast = fastWinArm.steps.filter((step) => step.args.includes('--backend'));
  assert.equal(winArmFast.length, 1);
  assert.ok(winArmFast[0].args.includes('wasm32'));
});
