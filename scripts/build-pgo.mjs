// PB25: Builds a Profile-Guided Optimization (PGO) (and optionally Linux BOLT) optimized `tsuzuri`
// release compiler binary without changing default `cargo build` or PR CI behavior.
//
// usage:
//   node scripts/build-pgo.mjs [--features LIST]... [--out PATH] [--lto default|off|thin|fat]
//                              [--bolt] [--verify-against PATH] [--keep-temp]

import { execFileSync, spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';
import { writeProject } from '../benchmarks/build/generate.mjs';
import { connect, isDiagnostics, uriOf } from '../benchmarks/lsp/client.mjs';

export const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
export const suffix = process.platform === 'win32' ? '.exe' : '';
export const USAGE = 'usage: node scripts/build-pgo.mjs [--features LIST]... [--out PATH] [--lto default|off|thin|fat] [--bolt] [--verify-against PATH] [--keep-temp]';

export const EXAMPLE_PROJECTS = Object.freeze([
  'examples/hello',
  'examples/control',
  'examples/functional',
  'examples/polymorphism',
  'examples/computations',
  'examples/point',
  'examples/currying',
  'examples/tzroutines',
  'examples/io',
]);

export const FIXTURE_PROJECTS = Object.freeze([
  'tests/fixtures/json',
  'tests/fixtures/regex',
  'tests/fixtures/anonymous_unions',
  'tests/fixtures/list_fsharp',
  'tests/fixtures/array_fsharp',
  'tests/fixtures/vec_dotnet',
  'tests/fixtures/in_place_writes',
  'tests/fixtures/conventions',
]);

const VALID_LTO = new Set(['default', 'off', 'thin', 'fat']);

export function parseArgs(argv, cwd = process.cwd(), binarySuffix = suffix) {
  const options = {
    features: [],
    out: path.join(root, 'target', 'release', `tsuzuri${binarySuffix}`),
    lto: 'default',
    bolt: false,
    verifyAgainst: null,
    keepTemp: false,
    help: false,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === '--help' || arg === '-h') {
      options.help = true;
    } else if (arg === '--bolt') {
      options.bolt = true;
    } else if (arg === '--keep-temp') {
      options.keepTemp = true;
    } else if (arg === '--features' || arg === '--out' || arg === '--lto' || arg === '--verify-against') {
      const value = argv[++index];
      if (value === undefined || value === '') {
        throw new Error(`build-pgo: ${arg} requires a value\n${USAGE}`);
      }
      if (arg === '--features') {
        for (const item of value.split(',').map((part) => part.trim()).filter(Boolean)) {
          if (!options.features.includes(item)) options.features.push(item);
        }
      } else if (arg === '--out') {
        options.out = path.resolve(cwd, value);
      } else if (arg === '--lto') {
        if (!VALID_LTO.has(value)) {
          throw new Error(`build-pgo: invalid --lto '${value}' (expected default, off, thin, or fat)\n${USAGE}`);
        }
        options.lto = value;
      } else if (arg === '--verify-against') {
        options.verifyAgainst = path.resolve(cwd, value);
      }
    } else {
      throw new Error(`build-pgo: unknown option '${arg}'\n${USAGE}`);
    }
  }
  return options;
}

export function hasFastBackend(features) {
  return features.includes('fast-backend');
}

/**
 * Appends `extraFlags` to the existing Cargo Rustflags in `baseEnv` using `CARGO_ENCODED_RUSTFLAGS`
 * (separated by ASCII 0x1f), preserving any caller-supplied `RUSTFLAGS` (such as `+crt-static`)
 * without space-splitting paths containing spaces or backslashes.
 */
export function encodedRustflags(baseEnv, extraFlags) {
  const env = { ...baseEnv };
  let existing = [];
  if (env.CARGO_ENCODED_RUSTFLAGS !== undefined) {
    existing = env.CARGO_ENCODED_RUSTFLAGS.split('\x1f').filter(Boolean);
  } else if (env.RUSTFLAGS) {
    existing = env.RUSTFLAGS.trim().split(/\s+/).filter(Boolean);
  }
  delete env.RUSTFLAGS;
  const combined = [...existing, ...extraFlags];
  if (combined.length > 0) {
    env.CARGO_ENCODED_RUSTFLAGS = combined.join('\x1f');
  } else {
    delete env.CARGO_ENCODED_RUSTFLAGS;
  }
  return env;
}

/** Applies `--lto` settings via Cargo release profile environment variables without editing Cargo.toml. */
export function applyLtoEnv(baseEnv, lto) {
  const env = { ...baseEnv };
  if (lto === 'off') {
    env.CARGO_PROFILE_RELEASE_LTO = 'false';
  } else if (lto === 'thin') {
    env.CARGO_PROFILE_RELEASE_LTO = 'thin';
    env.CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1';
  } else if (lto === 'fat') {
    env.CARGO_PROFILE_RELEASE_LTO = 'fat';
    env.CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1';
  }
  return env;
}

/**
 * Constructs the Cargo environment for Pass 1 (instrumentation) and Pass 2 (profile-use).
 * Both passes must use identical LTO/codegen-unit/linker settings so Cargo produces matching `-C metadata`
 * crate disambiguators and LLVM IR module IDs; otherwise profile counters fail to match.
 */
export function passEnvs(baseEnv, { profrawDir, mergedProfile, lto = 'default', bolt = false, linkerFlags = [] }) {
  const ltoEnv = {
    ...applyLtoEnv(baseEnv, lto),
    CARGO_INCREMENTAL: '0',
    // LLVM BOLT requires an unstripped symbol table alongside `--emit-relocs`; set on both passes
    // so Cargo computes matching `-C metadata` crate disambiguators.
    ...(bolt ? { CARGO_PROFILE_RELEASE_STRIP: 'none' } : {}),
  };
  const pass1 = encodedRustflags(ltoEnv, [...linkerFlags, `-Cprofile-generate=${profrawDir}`]);
  const pass2Flags = [
    ...linkerFlags,
    `-Cprofile-use=${mergedProfile}`,
    '-Cllvm-args=-pgo-warn-missing-function',
    ...(bolt ? ['-Clink-arg=-Wl,--emit-relocs'] : []),
  ];
  const pass2 = encodedRustflags(ltoEnv, pass2Flags);
  return { pass1, pass2 };
}

/**
 * On `aarch64-pc-windows-msvc`, Microsoft `link.exe` inserts 3 zero padding bytes between the
 * `.lprfn$A` sentinel and `.lprfn$M` payload, corrupting LLVM's profiling runtime on exit and
 * causing `0xC0000005` crashes / `symbol name is empty` merge errors (rust-lang/rust#156675,
 * llvm/llvm-project#243922). Linking both PGO passes with Rust's bundled `rust-lld` avoids it.
 */
export function resolveWinArm64LinkerFlags({
  env = process.env,
  run = captureCommand,
  exists = existsSync,
  platform = process.platform,
  arch = process.arch,
} = {}) {
  if (!(platform === 'win32' && arch === 'arm64')) {
    return [];
  }
  const targetLibdir = run('rustc', ['--print', 'target-libdir'], env).trim();
  if (!targetLibdir) {
    throw new Error('build-pgo: `rustc --print target-libdir` returned empty output');
  }
  const rustLld = path.win32.join(path.win32.dirname(targetLibdir), 'bin', 'rust-lld.exe');
  if (!exists(rustLld)) {
    throw new Error(
      `build-pgo: bundled rust-lld.exe not found at ${rustLld}. `
      + 'PGO on Windows ARM64 requires rust-lld to avoid Microsoft link.exe profile section padding '
      + '(rust-lang/rust#156675, llvm/llvm-project#243922).',
    );
  }
  return [`-Clinker=${rustLld}`, '-Clinker-flavor=lld-link'];
}

function captureCommand(command, args, env = process.env) {
  return execFileSync(command, args, { cwd: root, env, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
}

/**
 * Resolves `llvm-profdata` matching the active `rustc` toolchain.
 * Uses `LLVM_PROFDATA` when explicitly set; otherwise requires Rust's bundled
 * `<target-libdir>/../bin/llvm-profdata` to avoid LLVM major-version profile mismatches.
 */
export function resolveLlvmProfdata({
  env = process.env,
  run = captureCommand,
  exists = existsSync,
  platform = process.platform,
} = {}) {
  const exe = platform === 'win32' ? '.exe' : '';
  const explicit = env.LLVM_PROFDATA;
  if (explicit !== undefined && explicit !== '') {
    const check = spawnSync(explicit, ['--version'], { env, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
    if (check.error || check.status !== 0) {
      throw new Error(`build-pgo: LLVM_PROFDATA '${explicit}' could not be executed: ${check.error?.message ?? check.stderr?.trim() ?? `exit ${check.status}`}`);
    }
    return explicit;
  }
  const targetLibdir = run('rustc', ['--print', 'target-libdir'], env).trim();
  if (!targetLibdir) {
    throw new Error('build-pgo: `rustc --print target-libdir` returned empty output');
  }
  const pathApi = platform === 'win32' ? path.win32 : path.posix;
  const candidate = pathApi.join(pathApi.dirname(targetLibdir), 'bin', `llvm-profdata${exe}`);
  if (!exists(candidate)) {
    throw new Error(
      `build-pgo: bundled llvm-profdata not found at ${candidate}. `
      + 'Install the matching Rust LLVM tools with `rustup component add llvm-tools` '
      + '(or set LLVM_PROFDATA to an llvm-profdata built from the same LLVM major version as `rustc -vV`).',
    );
  }
  return candidate;
}

function checkExecutable(command, args, env) {
  const result = spawnSync(command, args, { env, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
  return !result.error && result.status === 0;
}

/** Resolves `llvm-bolt` and `merge-fdata` on Linux when `--bolt` is explicitly requested. */
export function resolveBoltTools({
  env = process.env,
  platform = process.platform,
  exists = existsSync,
  canRun = checkExecutable,
} = {}) {
  if (platform !== 'linux') {
    throw new Error(`build-pgo: --bolt is only supported on Linux (current platform: ${platform}).`);
  }
  const boltCandidates = env.LLVM_BOLT
    ? [env.LLVM_BOLT]
    : [...(env.LLVM_PREFIX ? [path.posix.join(env.LLVM_PREFIX, 'bin', 'llvm-bolt')] : []), 'llvm-bolt'];
  const llvmBolt = boltCandidates.find((candidate) => (candidate.includes('/') ? exists(candidate) : canRun(candidate, ['--version'], env)));
  if (!llvmBolt) {
    throw new Error('build-pgo: --bolt requires `llvm-bolt` on PATH (or set LLVM_BOLT / LLVM_PREFIX).');
  }
  const mergeCandidates = env.MERGE_FDATA
    ? [env.MERGE_FDATA]
    : [
      ...(llvmBolt.includes('/') ? [path.posix.join(path.posix.dirname(llvmBolt), 'merge-fdata')] : []),
      ...(env.LLVM_PREFIX ? [path.posix.join(env.LLVM_PREFIX, 'bin', 'merge-fdata')] : []),
      'merge-fdata',
    ];
  const mergeFdata = mergeCandidates.find((candidate) => (candidate.includes('/') ? exists(candidate) : canRun(candidate, ['--help'], env)));
  if (!mergeFdata) {
    throw new Error('build-pgo: --bolt requires `merge-fdata` alongside `llvm-bolt` (or set MERGE_FDATA).');
  }
  return { llvmBolt, mergeFdata };
}

function runStep(command, args, { env = process.env, cwd = root, quiet = false } = {}) {
  const result = spawnSync(command, args, {
    cwd,
    env,
    encoding: 'utf8',
    maxBuffer: 256 * 1024 * 1024,
    stdio: quiet ? ['ignore', 'pipe', 'pipe'] : 'inherit',
  });
  if (result.error) {
    throw new Error(`build-pgo: failed to start ${command}: ${result.error.message}`);
  }
  if (result.status !== 0) {
    const details = quiet ? `\n${result.stdout ?? ''}${result.stderr ?? ''}` : '';
    throw new Error(`build-pgo: ${command} ${args.join(' ')} exited with ${result.status ?? result.signal}${details}`);
  }
  return result;
}

function cargoBuildArgs(targetDir, features) {
  const args = ['build', '--release', '--locked', '--bin', 'tsuzuri', '--target-dir', targetDir];
  if (features.length > 0) {
    args.push('--features', features.join(','));
  }
  return args;
}

function writeLibrarySyntheticProject(dir, modules) {
  writeProject(dir, modules);
  const calls = Array.from({ length: modules }, (_, index) => `    state = Module${index}.run state`).join('\n');
  // Pure export entry with no IO runtime so `--backend fast -O0 --emit object` works on Windows COFF as well as POSIX.
  writeFileSync(
    path.join(dir, 'Main.tz'),
    `export def run_all :: i64u -> i64u = \\seed ->\n    let mut state = seed\n${calls}\n    state\n`,
  );
}

/**
 * Balanced compiler training workload (15-30 s target): exercises parsing, checking,
 * monomorphization, ownership, native/WASM O0/O3 LLVM emission (including PB14 pruning and PB15 dedup),
 * frontend/KG caches, stdlib documentation, formatting, diagnostics catalog, LSP sessions,
 * and (when enabled) fast-backend object translation without requiring an external C compiler/linker.
 */
export function trainingPlan({
  repoRoot = root,
  workDir,
  features = [],
  platform = process.platform,
  arch = process.arch,
}) {
  const syn100 = path.join(workDir, 'syn100');
  const syn100Lib = path.join(workDir, 'syn100-lib');
  const cacheDir = path.join(workDir, 'cache');
  const kgDir = path.join(workDir, 'kg');
  const outDir = path.join(workDir, 'train-out');
  const steps = [];

  for (const rel of EXAMPLE_PROJECTS) {
    const project = path.join(repoRoot, rel);
    const slug = rel.replace(/[\\/]/g, '_');
    steps.push({ label: `check ${rel}`, args: ['check', project, '--no-kg'], cache: '' });
    steps.push({
      label: `emit-o3 ${rel}`,
      args: ['build', project, '--emit', 'llvm', '-O3', '--cpu', 'generic', '--no-cache', '--no-kg', '-o', path.join(outDir, `${slug}.ll`)],
      cache: '',
    });
  }

  const webPhysics = path.join(repoRoot, 'examples/web/Physics.tz');
  steps.push({ label: 'check examples/web/Physics.tz', args: ['check', webPhysics, '--no-kg'], cache: '' });
  steps.push({
    label: 'emit-wasm examples/web/Physics.tz',
    args: ['build', webPhysics, '--emit', 'llvm', '-O3', '--target', 'wasm32', '--no-cache', '--no-kg', '-o', path.join(outDir, 'web_physics.ll')],
    cache: '',
  });

  // Synthetic 100 modules: cold parse/check, isolated cache write + hit, native & wasm32 O0/O3 IR emission.
  steps.push({ label: 'check syn100 cold', args: ['check', syn100, '--no-kg'], cache: '' });
  steps.push({ label: 'check syn100 cache+kg write', args: ['check', syn100], cache: cacheDir, kg: kgDir });
  steps.push({ label: 'check syn100 cache+kg hit', args: ['check', syn100], cache: cacheDir, kg: kgDir });
  steps.push({
    label: 'emit syn100 native O0',
    args: ['build', syn100, '--emit', 'llvm', '-O0', '--cpu', 'generic', '--no-cache', '--no-kg', '-o', path.join(outDir, 'syn100-o0.ll')],
    cache: '',
  });
  steps.push({
    label: 'emit syn100 native O3 (dedup)',
    args: ['build', syn100, '--emit', 'llvm', '-O3', '--cpu', 'generic', '--no-cache', '--no-kg', '-o', path.join(outDir, 'syn100-o3.ll')],
    cache: '',
  });
  steps.push({
    label: 'emit syn100 wasm32 O0',
    args: ['build', syn100, '--emit', 'llvm', '-O0', '--target', 'wasm32', '--no-cache', '--no-kg', '-o', path.join(outDir, 'syn100-wasm-o0.ll')],
    cache: '',
  });
  steps.push({
    label: 'emit syn100 wasm32 O3 (pruning)',
    args: ['build', syn100, '--emit', 'llvm', '-O3', '--target', 'wasm32', '--no-cache', '--no-kg', '-o', path.join(outDir, 'syn100-wasm-o3.ll')],
    cache: '',
  });

  if (hasFastBackend(features)) {
    steps.push({
      label: 'fast-backend syn100-lib wasm32 object',
      args: ['build', syn100Lib, '--backend', 'fast', '-O0', '--target', 'wasm32', '--emit', 'object', '--no-cache', '--no-kg', '-o', path.join(outDir, 'syn100-fast-wasm.o')],
      cache: '',
    });
    // Windows AArch64 does not support Cranelift native object emission (PB24).
    if (!(platform === 'win32' && arch === 'arm64')) {
      steps.push({
        label: 'fast-backend syn100-lib native object',
        args: ['build', syn100Lib, '--backend', 'fast', '-O0', '--emit', 'object', '--no-cache', '--no-kg', '-o', path.join(outDir, 'syn100-fast-native.o')],
        cache: '',
      });
    }
  }

  // Full stdlib check + doc generation.
  steps.push({ label: 'doc std', args: ['doc', path.join(repoRoot, 'std'), '-o', path.join(outDir, 'std-doc')], cache: '' });

  // Diverse fixtures: JSON, regex, unions, collections, borrowing, conventions (cold + cached).
  for (const rel of FIXTURE_PROJECTS) {
    const project = path.join(repoRoot, rel);
    steps.push({ label: `check ${rel} cold`, args: ['check', project, '--json', '--no-kg'], cache: '' });
    steps.push({ label: `check ${rel} cached`, args: ['check', project, '--json', '--no-kg'], cache: cacheDir });
  }

  // Formatter and diagnostic catalog.
  steps.push({ label: 'fmt --check', args: ['fmt', '--check', path.join(repoRoot, 'examples/polymorphism/Main.tz')], cache: '' });
  steps.push({ label: 'explain --catalog', args: ['explain', '--catalog', '--json'], cache: '' });

  return { syn100, syn100Lib, cacheDir, kgDir, outDir, steps };
}

async function runLspTraining(binary, projectDir, baseEnv) {
  const env = { ...baseEnv };
  delete env.TSUZURI_TIME_PASSES;
  const lsp = connect(binary, { env });
  try {
    await lsp.initialize(projectDir);
    const mainFile = path.join(projectDir, 'Main.tz');
    const text = readFileSync(mainFile, 'utf8');
    const uri = uriOf(mainFile);
    lsp.notify('textDocument/didOpen', { textDocument: { uri, languageId: 'tsuzuri', version: 1, text } });
    await lsp.wait(isDiagnostics(uri, 1));
    const tokens1 = await lsp.request('textDocument/semanticTokens/full', { textDocument: { uri } }).response;
    if (!Array.isArray(tokens1.result?.data)) {
      throw new Error(`build-pgo: LSP semanticTokens/full failed: ${JSON.stringify(tokens1.error)}`);
    }
    await lsp.request('textDocument/documentSymbol', { textDocument: { uri } }).response;
    await lsp.request('textDocument/inlayHint', {
      textDocument: { uri },
      range: { start: { line: 0, character: 0 }, end: { line: 30, character: 0 } },
    }).response;

    lsp.notify('textDocument/didChange', {
      textDocument: { uri, version: 2 },
      contentChanges: [{ text: `${text}\n// training edit\n` }],
    });
    const tokens2 = await lsp.request('textDocument/semanticTokens/full', { textDocument: { uri } }).response;
    if (!Array.isArray(tokens2.result?.data)) {
      throw new Error(`build-pgo: LSP semanticTokens/full after edit failed: ${JSON.stringify(tokens2.error)}`);
    }
    await lsp.request('textDocument/completion', {
      textDocument: { uri },
      position: { line: 0, character: 0 },
    }).response;
    await lsp.request('textDocument/hover', {
      textDocument: { uri },
      position: { line: 0, character: 0 },
    }).response;

    const exit = await lsp.shutdown();
    if (exit.code !== 0) {
      throw new Error(`build-pgo: LSP training server exited with ${exit.code ?? exit.signal}:\n${lsp.stderr}`);
    }
  } finally {
    if (!lsp.exitInfo) {
      await lsp.shutdown().catch(() => {});
    }
  }
}

async function runTrainingWorkload(binary, workDir, features, extraEnv = {}) {
  const plan = trainingPlan({ repoRoot: root, workDir, features });
  mkdirSync(plan.outDir, { recursive: true });
  mkdirSync(plan.cacheDir, { recursive: true });
  mkdirSync(plan.kgDir, { recursive: true });
  if (!existsSync(plan.syn100)) {
    writeProject(plan.syn100, 100);
  }
  if (hasFastBackend(features) && !existsSync(plan.syn100Lib)) {
    writeLibrarySyntheticProject(plan.syn100Lib, 100);
  }
  const started = Date.now();
  for (const step of plan.steps) {
    const env = { ...process.env, ...extraEnv, TSUZURI_CACHE_DIR: step.cache };
    if (step.kg) env.TSUZURI_KG_DIR = step.kg;
    else delete env.TSUZURI_KG_DIR;
    runStep(binary, step.args, { env, quiet: true });
  }
  const lspEnv = { ...process.env, ...extraEnv, TSUZURI_CACHE_DIR: plan.cacheDir };
  await runLspTraining(binary, plan.syn100, lspEnv);
  await runLspTraining(binary, path.join(root, 'tests/fixtures/json'), lspEnv);
  const elapsed = ((Date.now() - started) / 1000).toFixed(1);
  console.log(`build-pgo: training workload finished (${plan.steps.length} CLI steps + 2 LSP sessions, ${elapsed} s)`);
}

function smokeCheck(binary, workDir) {
  const version = runStep(binary, ['--version'], { quiet: true }).stdout.trim();
  const helloIr = path.join(workDir, 'smoke-hello.ll');
  runStep(binary, ['build', path.join(root, 'examples/hello'), '--emit', 'llvm', '-O3', '--cpu', 'generic', '--no-cache', '--no-kg', '-o', helloIr], {
    env: { ...process.env, TSUZURI_CACHE_DIR: '' },
    quiet: true,
  });
  const irSize = statSync(helloIr).size;
  if (irSize === 0) {
    throw new Error('build-pgo: smoke check produced an empty LLVM IR file');
  }
  console.log(`build-pgo: smoke check passed (${version}, hello IR ${irSize} bytes)`);
}

function verifyByteParity(candidateBinary, baselineBinary, workDir, features) {
  if (!existsSync(baselineBinary)) {
    throw new Error(`build-pgo: --verify-against binary not found: ${baselineBinary}`);
  }
  const verifyDir = path.join(workDir, 'verify');
  const syn20 = path.join(verifyDir, 'syn20');
  mkdirSync(verifyDir, { recursive: true });
  writeProject(syn20, 20);
  const targets = [
    ...EXAMPLE_PROJECTS.map((rel) => [rel.replace(/[\\/]/g, '_'), path.join(root, rel)]),
    ['syn20', syn20],
  ];
  const env = { ...process.env, TSUZURI_CACHE_DIR: '' };
  let compared = 0;
  for (const [slug, project] of targets) {
    for (const [mode, extraArgs] of [
      ['o0', ['--emit', 'llvm', '-O0', '--cpu', 'generic']],
      ['o3', ['--emit', 'llvm', '-O3', '--cpu', 'generic']],
      ['wasm', ['--emit', 'llvm', '-O0', '--target', 'wasm32']],
    ]) {
      const baseOut = path.join(verifyDir, `${slug}-${mode}-base.ll`);
      const candOut = path.join(verifyDir, `${slug}-${mode}-pgo.ll`);
      const args = (output) => ['build', project, ...extraArgs, '--no-cache', '--no-kg', '-o', output];
      runStep(baselineBinary, args(baseOut), { env, quiet: true });
      runStep(candidateBinary, args(candOut), { env, quiet: true });
      const baseBytes = readFileSync(baseOut);
      const candBytes = readFileSync(candOut);
      if (!baseBytes.equals(candBytes)) {
        throw new Error(`build-pgo: IR mismatch for ${slug} (${mode}): baseline ${baseBytes.length} bytes vs candidate ${candBytes.length} bytes`);
      }
      compared += 1;
    }
  }
  if (hasFastBackend(features)) {
    const syn20Lib = path.join(verifyDir, 'syn20-lib');
    writeLibrarySyntheticProject(syn20Lib, 20);
    const fastModes = [['wasm', ['--backend', 'fast', '-O0', '--target', 'wasm32', '--emit', 'object']]];
    if (!(process.platform === 'win32' && process.arch === 'arm64')) {
      fastModes.push(['native', ['--backend', 'fast', '-O0', '--emit', 'object']]);
    }
    for (const [mode, extraArgs] of fastModes) {
      const baseOut = path.join(verifyDir, `syn20-fast-${mode}-base.o`);
      const candOut = path.join(verifyDir, `syn20-fast-${mode}-pgo.o`);
      const args = (output) => ['build', syn20Lib, ...extraArgs, '--no-cache', '--no-kg', '-o', output];
      runStep(baselineBinary, args(baseOut), { env, quiet: true });
      runStep(candidateBinary, args(candOut), { env, quiet: true });
      if (!readFileSync(baseOut).equals(readFileSync(candOut))) {
        throw new Error(`build-pgo: fast-backend ${mode} object mismatch for syn20-lib`);
      }
      compared += 1;
    }
  }
  console.log(`build-pgo: byte-for-byte parity verified across ${compared} artifacts against ${baselineBinary}`);
}

/**
 * Publishes `source` to `destination` via a same-directory temporary file and atomic rename,
 * avoiding `ETXTBSY` on Linux when `destination` is currently executing (e.g., LSP or `serve`).
 */
export function installBinary(source, destination, platform = process.platform) {
  const dir = path.dirname(destination);
  mkdirSync(dir, { recursive: true });
  const staged = path.join(dir, `.${path.basename(destination)}.${process.pid}.tmp`);
  try {
    copyFileSync(source, staged);
    if (platform !== 'win32') {
      chmodSync(staged, 0o755);
    }
    renameSync(staged, destination);
  } catch (error) {
    rmSync(staged, { force: true });
    throw error;
  }
}

export async function buildPgo(options) {
  const totalStart = Date.now();
  const llvmProfdata = resolveLlvmProfdata();
  const boltTools = options.bolt ? resolveBoltTools() : null;
  const linkerFlags = resolveWinArm64LinkerFlags();
  console.log(`build-pgo: using llvm-profdata at ${llvmProfdata}`);
  if (linkerFlags.length > 0) {
    console.log(`build-pgo: using bundled rust-lld for Windows ARM64 PGO (${linkerFlags.join(' ')})`);
  }

  const targetRoot = path.join(root, 'target');
  mkdirSync(targetRoot, { recursive: true });
  const workDir = mkdtempSync(path.join(targetRoot, 'pgo-'));
  const profrawDir = path.join(workDir, 'profraw');
  const genTargetDir = path.join(workDir, 'target-gen');
  const useTargetDir = path.join(workDir, 'target-use');
  const mergedProfile = path.join(workDir, 'merged.profdata');
  mkdirSync(profrawDir, { recursive: true });

  const { pass1: genEnv, pass2: useEnv } = passEnvs(process.env, {
    profrawDir,
    mergedProfile,
    lto: options.lto,
    bolt: Boolean(boltTools),
    linkerFlags,
  });

  try {
    // Pass 1: Instrumented release build (same LTO settings as Pass 2 so crate metadata hashes match).
    const pass1Start = Date.now();
    console.log(`build-pgo: [1/4] building instrumented compiler (lto=${options.lto})...`);
    runStep('cargo', cargoBuildArgs(genTargetDir, options.features), { env: genEnv });
    const genBinary = path.join(genTargetDir, 'release', `tsuzuri${suffix}`);
    console.log(`build-pgo: [1/4] instrumented build finished (${((Date.now() - pass1Start) / 1000).toFixed(1)} s)`);

    // Training pass.
    console.log('build-pgo: [2/4] running training workload...');
    const profilePattern = path.join(profrawDir, 'tsuzuri-%p-%m.profraw');
    await runTrainingWorkload(genBinary, workDir, options.features, { LLVM_PROFILE_FILE: profilePattern });

    // Merge raw profiles.
    const profrawFiles = readdirSync(profrawDir)
      .filter((name) => name.endsWith('.profraw'))
      .sort()
      .map((name) => path.join(profrawDir, name));
    if (profrawFiles.length === 0) {
      throw new Error(`build-pgo: training produced no .profraw files in ${profrawDir}`);
    }
    console.log(`build-pgo: [3/4] merging ${profrawFiles.length} raw profiles...`);
    runStep(llvmProfdata, ['merge', '-o', mergedProfile, ...profrawFiles], { quiet: true });
    const mergedBytes = statSync(mergedProfile).size;
    console.log(`build-pgo: [3/4] merged profile: ${mergedProfile} (${(mergedBytes / 1024).toFixed(1)} KiB)`);
    // Reclaim Pass 1 build artifacts before Pass 2 to halve peak disk usage on CI runners.
    if (!options.keepTemp) {
      rmSync(genTargetDir, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
    }

    // Pass 2: PGO-optimized release build.
    const pass2Start = Date.now();
    console.log(`build-pgo: [4/4] building PGO-optimized compiler (lto=${options.lto})...`);
    runStep('cargo', cargoBuildArgs(useTargetDir, options.features), { env: useEnv });
    let finalBinary = path.join(useTargetDir, 'release', `tsuzuri${suffix}`);
    console.log(`build-pgo: [4/4] PGO build finished (${((Date.now() - pass2Start) / 1000).toFixed(1)} s)`);

    if (boltTools) {
      const boltStart = Date.now();
      const boltDir = path.join(workDir, 'bolt');
      mkdirSync(boltDir, { recursive: true });
      const boltInst = path.join(boltDir, 'tsuzuri.bolt-inst');
      const boltOpt = path.join(boltDir, 'tsuzuri.bolt');
      const fdataPrefix = path.join(boltDir, 'prof.fdata');
      const mergedFdata = path.join(boltDir, 'merged.fdata');
      console.log('build-pgo: [BOLT] instrumenting PGO binary...');
      runStep(boltTools.llvmBolt, [
        finalBinary,
        '-instrument',
        '--instrumentation-file-append-pid',
        `--instrumentation-file=${fdataPrefix}`,
        '-o', boltInst,
      ]);
      console.log('build-pgo: [BOLT] running training workload on BOLT-instrumented binary...');
      await runTrainingWorkload(boltInst, path.join(boltDir, 'train'), options.features);
      const fdataFiles = readdirSync(boltDir)
        .filter((name) => name.startsWith('prof.fdata'))
        .sort()
        .map((name) => path.join(boltDir, name));
      if (fdataFiles.length === 0) {
        throw new Error(`build-pgo: BOLT training produced no fdata files in ${boltDir}`);
      }
      runStep(boltTools.mergeFdata, [...fdataFiles, '-o', mergedFdata], { quiet: true });
      console.log(`build-pgo: [BOLT] optimizing binary with ${fdataFiles.length} profiles...`);
      runStep(boltTools.llvmBolt, [
        finalBinary,
        '-o', boltOpt,
        `-data=${mergedFdata}`,
        '-reorder-blocks=ext-tsp',
        '-reorder-functions=cdsort',
        '-split-functions',
        '-dyno-stats',
      ]);
      finalBinary = boltOpt;
      console.log(`build-pgo: [BOLT] finished (${((Date.now() - boltStart) / 1000).toFixed(1)} s)`);
    }

    // Verify before installing into options.out so a failing check never overwrites an existing binary
    // and `--verify-against target/release/tsuzuri` works even when `--out` uses the default path.
    smokeCheck(finalBinary, workDir);
    if (options.verifyAgainst) {
      verifyByteParity(finalBinary, options.verifyAgainst, workDir, options.features);
    }
    installBinary(finalBinary, options.out);
    const outSize = statSync(options.out).size;
    const totalSec = ((Date.now() - totalStart) / 1000).toFixed(1);
    console.log(`build-pgo: wrote ${options.out} (${(outSize / (1024 * 1024)).toFixed(2)} MiB) in ${totalSec} s`);
    return { out: options.out, size: outSize, workDir };
  } finally {
    if (options.keepTemp) {
      console.log(`build-pgo: kept temporary directory ${workDir}`);
    } else {
      rmSync(workDir, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
    }
  }
}

export async function main(argv) {
  const options = parseArgs(argv);
  if (options.help) {
    console.log(USAGE);
    return 0;
  }
  await buildPgo(options);
  return 0;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).then(
    (code) => { process.exitCode = code; },
    (error) => {
      console.error(error?.message ?? error);
      process.exitCode = 1;
    },
  );
}
