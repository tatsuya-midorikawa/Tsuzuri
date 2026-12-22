// Read-only diagnostic collector for the dev-velocity-audit skill.
// Inspects repository scale, quantitative thresholds, daily preventive rules, git hotspots,
// ticket numbering, and optional local T0 / GitHub Actions / PR telemetry.
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const defaultRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../..');

export const THRESHOLDS = Object.freeze({
  rsLinesWatch: 10_000,
  rsLinesTrigger: 15_000,
  tzLinesWatch: 3_000,
  tzLinesTrigger: 5_000,
  docBytesWatch: 400 * 1024,
  docBytesTrigger: 600 * 1024,
  maxCargoTestTargets: 12,
  targetDebugDepsFilesWatch: 5_000,
  t0ClippySecondsTrigger: 15,
  ciWorkflowMinutesTrigger: 25,
  prReviewRoundsWatch: 3,
  prReviewRoundsTrigger: 5,
});

function walkFiles(directory, predicate, results = []) {
  if (!existsSync(directory)) return results;
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    if (entry.name.startsWith('.')) continue;
    const full = path.join(directory, entry.name);
    if (entry.isDirectory()) {
      walkFiles(full, predicate, results);
    } else if (entry.isFile() && predicate(full, entry.name)) {
      results.push(full);
    }
  }
  return results;
}

function countLines(text) {
  if (text.length === 0) return 0;
  let count = 1;
  for (let i = 0; i < text.length; i++) {
    if (text.charCodeAt(i) === 10) count++;
  }
  if (text.endsWith('\n')) count--;
  return count;
}

function rel(root, targetPath) {
  return path.relative(root, targetPath).replace(/\\/g, '/');
}

function median(values) {
  if (!values.length) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

/**
 * The prefixes of each ticket series, in the order they fill up. An ID has two digits (`scripts/repo-kb/tickets.mjs`),
 * so the `G` series goes on as `GA` after `G99` (`_features/README.md`).
 */
const TICKET_SERIES = {
  PB: ['PB'],
  PR: ['PR'],
  PM: ['PM'],
  PX: ['PX'],
  G: ['G', ...Array.from('ABCDEFGHIJKLMNOPQRSTUVWXYZ', letter => `G${letter}`)],
};

function scanTickets(root) {
  const maxByPrefix = Object.fromEntries(Object.values(TICKET_SERIES).flat().map(prefix => [prefix, 0]));
  const openPerfs = [];
  const openFeatures = [];

  const scanDir = (relDir, openList) => {
    const absDir = path.join(root, relDir);
    if (!existsSync(absDir)) return;
    for (const entry of readdirSync(absDir, { withFileTypes: true })) {
      if (!entry.isFile() || !entry.name.endsWith('.md')) continue;
      if (['README.md', 'GUIDE.md', 'GUIDE-LITE.md'].includes(entry.name)) continue;
      const match = /^([A-Z]{1,2})([0-9]{2})-[a-z0-9][a-z0-9-]*\.md$/.exec(entry.name);
      if (!match) continue;
      const [, prefix, digits] = match;
      const num = Number(digits);
      if (prefix in maxByPrefix && num > maxByPrefix[prefix]) {
        maxByPrefix[prefix] = num;
      }
      if (openList) {
        const firstLine = readFileSync(path.join(absDir, entry.name), 'utf8').split(/\r?\n/, 1)[0] ?? '';
        openList.push({
          id: `${prefix}${digits}`,
          path: `${relDir}/${entry.name}`,
          title: firstLine.replace(/^#\s*/, '').trim(),
        });
      }
    }
  };

  scanDir('_perfs', openPerfs);
  scanDir('_perfs/_completed', null);
  scanDir('_features', openFeatures);
  scanDir('_features/_completed', null);

  openPerfs.sort((a, b) => a.id.localeCompare(b.id));
  openFeatures.sort((a, b) => a.id.localeCompare(b.id));
  const nextIds = Object.fromEntries(Object.entries(TICKET_SERIES).map(([series, prefixes]) => {
    const prefix = prefixes.find(candidate => maxByPrefix[candidate] < 99) ?? prefixes.at(-1);
    return [series, `${prefix}${String(maxByPrefix[prefix] + 1).padStart(2, '0')}`];
  }));
  return { openPerfs, openFeatures, nextIds };
}

function collectGitHotspots(root) {
  const result = spawnSync(
    'git',
    ['--no-pager', 'log', '--no-merges', '-n', '30', '--name-only', '--pretty=format:'],
    { cwd: root, encoding: 'utf8', timeout: 15_000 },
  );
  if (result.status !== 0) return [];
  const counts = new Map();
  for (const raw of result.stdout.split(/\r?\n/)) {
    const file = raw.trim();
    if (!file || !existsSync(path.join(root, file))) continue;
    counts.set(file, (counts.get(file) ?? 0) + 1);
  }
  return [...counts.entries()]
    .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
    .slice(0, 10)
    .map(([file, commits]) => ({ file, commits }));
}

function checkCargoAndTests(root) {
  const violations = [];
  const cargoPath = path.join(root, 'Cargo.toml');
  let testTargetCount = 0;
  let autotestsDisabled = false;
  const declaredTestNames = new Set();

  if (existsSync(cargoPath)) {
    const cargoText = readFileSync(cargoPath, 'utf8');
    autotestsDisabled = /^\s*autotests\s*=\s*false\b/m.test(cargoText);
    if (!autotestsDisabled) {
      violations.push({
        id: 'autotests_not_disabled',
        file: 'Cargo.toml',
        detail: 'Root Cargo.toml lacks `autotests = false`; new tests/*.rs files would spawn separate test binaries.',
      });
    }
    for (const block of cargoText.split('[[test]]').slice(1)) {
      testTargetCount++;
      const nameMatch = /^\s*name\s*=\s*"([^"]+)"/m.exec(block);
      if (nameMatch) declaredTestNames.add(nameMatch[1]);
    }
    if (testTargetCount > THRESHOLDS.maxCargoTestTargets) {
      violations.push({
        id: 'excess_test_targets',
        file: 'Cargo.toml',
        detail: `Root Cargo.toml declares ${testTargetCount} [[test]] targets (limit: ${THRESHOLDS.maxCargoTestTargets}).`,
      });
    }
  }

  const testsDir = path.join(root, 'tests');
  if (existsSync(testsDir)) {
    const suiteModRefs = new Set();
    for (const entry of readdirSync(testsDir, { withFileTypes: true })) {
      if (!entry.isFile() || !/^suite_.*\.rs$/.test(entry.name)) continue;
      const text = maskRustCommentsAndStrings(readFileSync(path.join(testsDir, entry.name), 'utf8'));
      for (const match of text.matchAll(/^\s*mod\s+([A-Za-z0-9_]+)\s*;/gm)) {
        suiteModRefs.add(match[1]);
      }
    }
    for (const entry of readdirSync(testsDir, { withFileTypes: true })) {
      if (!entry.isFile() || !entry.name.endsWith('.rs')) continue;
      const stem = entry.name.slice(0, -3);
      if (declaredTestNames.has(stem) || suiteModRefs.has(stem)) continue;
      violations.push({
        id: 'unregistered_integration_test',
        file: `tests/${entry.name}`,
        detail: `tests/${entry.name} is neither a declared [[test]] target nor registered via \`mod ${stem};\` in tests/suite_*.rs.`,
      });
    }
  }

  return { autotestsDisabled, testTargetCount, violations };
}

function maskRustCommentsAndStrings(text) {
  const masked = text.split('');
  let i = 0;
  const blank = end => {
    for (; i < end; i++) {
      if (text[i] !== '\n') masked[i] = ' ';
    }
  };
  while (i < text.length) {
    if (text.startsWith('//', i)) {
      const end = text.indexOf('\n', i);
      blank(end < 0 ? text.length : end);
    } else if (text.startsWith('/*', i)) {
      let end = i + 2;
      let depth = 1;
      while (end < text.length && depth > 0) {
        if (text.startsWith('/*', end)) { depth++; end += 2; }
        else if (text.startsWith('*/', end)) { depth--; end += 2; }
        else end++;
      }
      blank(end);
    } else {
      const boundary = i === 0 || !/[A-Za-z0-9_]/.test(text[i - 1]);
      const raw = boundary && /^(?:br|r)(#{0,255})"/.exec(text.slice(i, i + 258));
      const quoted = text[i] === '"' || (boundary && text.startsWith('b"', i));
      if (raw) {
        const start = i + raw[0].length;
        const closer = `"${raw[1]}`;
        const closing = text.indexOf(closer, start);
        blank(closing < 0 ? text.length : closing + closer.length);
      } else if (quoted) {
        let end = i + (text[i] === 'b' ? 2 : 1);
        while (end < text.length) {
          if (text[end] === '\\') { end += 2; continue; }
          if (text[end++] === '"') break;
        }
        blank(Math.min(end, text.length));
      } else if (text[i] === "'") {
        const ch = /^'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|[^\n])|[^\\'\n])'/u.exec(text.slice(i, i + 32));
        if (ch) blank(i + ch[0].length);
        else i++;
      } else {
        i++;
      }
    }
  }
  return masked.join('');
}

function checkRustPreventiveRules(root, rsFiles) {
  const violations = [];
  const pinPattern = /assert_eq!\s*\(\s*(?:(?:crate::)?(?:stdlib::)?SOURCES\.len\(\)|(?:crate::check::)?Builtin::ALL\.len\(\)|DiagnosticKind::ALL\.len\(\)|Capability::ALL\.len\(\))\s*,\s*\d+\b|assert_eq!\s*\(\s*\d+\s*,\s*(?:(?:crate::)?(?:stdlib::)?SOURCES\.len\(\)|(?:crate::check::)?Builtin::ALL\.len\(\)|DiagnosticKind::ALL\.len\(\)|Capability::ALL\.len\(\))/;

  for (const absPath of rsFiles) {
    const relPath = rel(root, absPath);
    const masked = maskRustCommentsAndStrings(readFileSync(absPath, 'utf8'));
    if (pinPattern.test(masked)) {
      violations.push({
        id: 'hardcoded_collection_count_pin',
        file: relPath,
        detail: `${relPath} asserts a hardcoded integer literal against SOURCES/Builtin::ALL/DiagnosticKind::ALL/Capability::ALL length.`,
      });
    }
  }

  for (const consumer of ['src/kg/effects.rs', 'src/pure_rules.rs']) {
    const full = path.join(root, consumer);
    if (!existsSync(full)) continue;
    const masked = maskRustCommentsAndStrings(readFileSync(full, 'utf8'));
    const prodCode = masked.split(/#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]/)[0] ?? masked;
    if (!/\bbuiltin_facts\s*\(/.test(prodCode)) {
      violations.push({
        id: 'duplicate_builtin_fact_table',
        file: consumer,
        detail: `${consumer} no longer calls builtin_facts(...) in production code.`,
      });
    }
  }

  return violations;
}

function checkChapterParity(root) {
  const violations = [];
  for (const [targetRel, sliceDirRel] of [
    ['docs/language.md', 'docs/language'],
    ['docs/architecture.md', 'docs/architecture'],
  ]) {
    const sliceDir = path.join(root, sliceDirRel);
    if (!existsSync(sliceDir)) continue;
    const slices = readdirSync(sliceDir).filter(name => name.endsWith('.md')).sort();
    if (!slices.length) continue;
    const expected = slices.map(name => readFileSync(path.join(sliceDir, name), 'utf8')).join('');
    const targetAbs = path.join(root, targetRel);
    const actual = existsSync(targetAbs) ? readFileSync(targetAbs, 'utf8') : '';
    if (actual !== expected) {
      violations.push({
        id: 'split_assembly_drift',
        file: targetRel,
        detail: `${targetRel} differs from concatenated ${sliceDirRel}/*.md slices.`,
      });
    }
  }
  return violations;
}

function resolveCompilerBinary(root, explicitBin) {
  const exe = process.platform === 'win32' ? 'tsuzuri.exe' : 'tsuzuri';
  const configured = explicitBin !== undefined ? explicitBin : process.env.TSUZURI_BIN;
  if (configured !== undefined && configured !== '') {
    const resolved = path.resolve(root, configured);
    return existsSync(resolved)
      ? { path: resolved, missingReason: null }
      : { path: null, missingReason: `Configured TSUZURI_BIN not found at ${resolved}` };
  }
  for (const profile of ['release', 'debug']) {
    const candidate = path.join(root, 'target', profile, exe);
    if (existsSync(candidate)) return { path: candidate, missingReason: null };
  }
  return {
    path: null,
    missingReason: `No compiler binary found at TSUZURI_BIN, target/release/${exe}, or target/debug/${exe}`,
  };
}

const GEN_DOCS_ISOLATED_CHECK = `
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const [genDocsPath, rootDir, compilerPath] = process.argv.slice(2);
const mod = await import(pathToFileURL(genDocsPath).href);
const tempOut = mkdtempSync(join(tmpdir(), "tz-audit-gendocs-"));
try {
  const run = (args) => spawnSync(compilerPath, args, {
    cwd: rootDir,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    env: { ...process.env, TSUZURI_CACHE_DIR: "", TSUZURI_KG: "0" },
  });
  let explain;
  let catalog;
  let std;
  const context = {
    root: rootDir,
    hasExplain() { return (explain ??= run(["explain", "--catalog", "--json"]).status === 0); },
    catalog() {
      if (!catalog) {
        const res = run(["explain", "--catalog", "--json"]);
        if (res.status !== 0) throw new Error("explain --catalog --json failed: " + res.stderr);
        catalog = res.stdout.split("\\n").filter(Boolean);
      }
      return catalog;
    },
    std() {
      if (!std) {
        const docDir = join(tempOut, "std-doc");
        const res = run(["doc", join(rootDir, "std"), "-o", docDir]);
        if (res.status !== 0) throw new Error("tsuzuri doc std failed: " + res.stderr);
        const modules = {};
        for (const file of readdirSync(docDir)) {
          if (file.endsWith(".md") && file !== "index.md") {
            modules[file.slice(0, -3)] = mod.parseStdPage(readFileSync(join(docDir, file), "utf8"));
          }
        }
        std = modules;
      }
      return std;
    },
  };
  const chapterStale = mod.assembleChapters ? mod.assembleChapters(rootDir, { check: true }) : [];
  const { checked, stale, skipped } = mod.checkBlocks(context, {});
  for (const name of skipped) console.log("skip " + name);
  const allStale = [...chapterStale, ...stale];
  if (allStale.length > 0) {
    for (const report of allStale) console.error(report);
    process.exitCode = 1;
  } else {
    console.log("gen-docs: " + checked + " blocks checked, 0 stale");
  }
} finally {
  rmSync(tempOut, { recursive: true, force: true });
}
`;

function checkSplitScripts(root, options = {}) {
  const violations = [...checkChapterParity(root)];
  const incompleteChecks = [];

  // 1. Documentation generated-block check (`scripts/gen-docs.mjs`) using an isolated OS temp dir
  // so existing `target/gen-docs` artifacts are never deleted or overwritten during an audit.
  const genDocsAbs = path.join(root, 'scripts', 'gen-docs.mjs');
  if (existsSync(genDocsAbs)) {
    const compiler = resolveCompilerBinary(root, options.compilerBin);
    if (!compiler.path) {
      incompleteChecks.push({
        id: 'gen_docs_compiler_unavailable',
        file: 'scripts/gen-docs.mjs',
        detail: `${compiler.missingReason}; chapter slice parity was checked, but compiler-generated doc blocks could not be verified.`,
      });
    } else {
      const res = spawnSync(
        process.execPath,
        ['--input-type=module', '-e', GEN_DOCS_ISOLATED_CHECK, '--', '--isolated-check', genDocsAbs, root, compiler.path],
        {
          cwd: root,
          encoding: 'utf8',
          timeout: 60_000,
        },
      );
      const combined = `${res.stdout ?? ''}\n${res.stderr ?? ''}`;
      if (res.status !== 0) {
        violations.push({
          id: 'split_assembly_drift',
          file: 'scripts/gen-docs.mjs',
          detail: `scripts/gen-docs.mjs --check failed: ${combined.trim().split('\n')[0]}`,
        });
      } else {
        for (const line of (res.stdout ?? '').split(/\r?\n/)) {
          if (line.startsWith('skip ')) {
            incompleteChecks.push({
              id: 'gen_docs_block_skipped',
              file: 'scripts/gen-docs.mjs',
              detail: line.trim(),
            });
          }
        }
      }
    }
  }

  // 2. Tensor parts check and GUIDE-LITE check (read-only, compiler-free).
  for (const [scriptRel, args] of [
    ['scripts/gen-tensor-operators.mjs', ['--check']],
    ['scripts/check-guide-lite.mjs', []],
  ]) {
    const scriptAbs = path.join(root, scriptRel);
    if (!existsSync(scriptAbs)) {
      incompleteChecks.push({
        id: 'check_script_missing',
        file: scriptRel,
        detail: `${scriptRel} was not found.`,
      });
      continue;
    }
    const res = spawnSync(process.execPath, [scriptAbs, ...args], {
      cwd: root,
      encoding: 'utf8',
      timeout: 30_000,
    });
    if (res.status !== 0) {
      const combined = `${res.stdout ?? ''}\n${res.stderr ?? ''}`.trim();
      violations.push({
        id: 'split_assembly_drift',
        file: scriptRel,
        detail: `${scriptRel} ${args.join(' ')} failed: ${combined.split('\n')[0]}`,
      });
    }
  }

  // 3. Read-only repo-kb verification: never rebuilds the index during an audit, and inspects
  // existing manifest warnings directly.
  const repoKbAbs = path.join(root, 'scripts', 'repo-kb.mjs');
  if (existsSync(repoKbAbs)) {
    const res = spawnSync(process.execPath, [repoKbAbs, 'verify'], {
      cwd: root,
      encoding: 'utf8',
      timeout: 30_000,
    });
    if (res.status !== 0) {
      const combined = `${res.stdout ?? ''}\n${res.stderr ?? ''}`.trim();
      violations.push({
        id: 'split_assembly_drift',
        file: 'scripts/repo-kb.mjs',
        detail: `scripts/repo-kb.mjs verify failed: ${combined.split('\n')[0]}`,
      });
    } else {
      const manifestPath = path.join(root, 'target', 'repo-kb', 'manifest.json');
      try {
        const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
        if (Array.isArray(manifest.warnings) && manifest.warnings.length > 0) {
          violations.push({
            id: 'split_assembly_drift',
            file: 'target/repo-kb/manifest.json',
            detail: `repo-kb manifest contains ${manifest.warnings.length} warning(s): ${manifest.warnings[0]}`,
          });
        }
      } catch (error) {
        incompleteChecks.push({
          id: 'repo_kb_manifest_unreadable',
          file: 'target/repo-kb/manifest.json',
          detail: `Could not read repo-kb manifest warnings: ${error instanceof Error ? error.message : String(error)}`,
        });
      }
    }
  }

  return { violations, incompleteChecks };
}

function inspectTargetDebugDeps(root) {
  const depsDir = path.join(root, 'target', 'debug', 'deps');
  if (!existsSync(depsDir)) return null;
  const entries = readdirSync(depsDir);
  return {
    files: entries.length,
  };
}

const T0_PROBE_SCRIPT = `
const { spawn, spawnSync } = require("node:child_process");
const deadlineAt = Number(process.argv[1]);
const cmd = process.argv[2];
const args = process.argv.slice(3);
const remaining = deadlineAt - Date.now();
if (remaining <= 0) {
  process.stdout.write("__TZ_T0_TIMEOUT__=1\\n");
  process.exit(124);
}
const start = Date.now();
const isWin = process.platform === "win32";
const child = spawn(cmd, args, {
  stdio: ["ignore", "ignore", "pipe"],
  detached: !isWin,
});
const pgid = child.pid;
child.stderr.on("data", chunk => process.stderr.write(chunk));
let timedOut = false;
let finishing = false;
let childClosed = false;
let resolveChildClosed;
const childClosedPromise = new Promise(resolve => { resolveChildClosed = resolve; });

const sleep = ms => new Promise(r => setTimeout(r, ms));

function groupAlive() {
  if (!pgid || isWin) return false;
  try {
    process.kill(-pgid, 0);
    return true;
  } catch (err) {
    return err && err.code === "EPERM";
  }
}

function signalGroup(force) {
  if (!pgid) return;
  if (isWin) {
    spawnSync("taskkill", ["/PID", String(pgid), "/T", "/F"], { stdio: "ignore" });
  } else {
    const sig = force ? "SIGKILL" : "SIGTERM";
    try { process.kill(-pgid, sig); } catch {}
    try { process.kill(pgid, sig); } catch {}
  }
}

async function drainGroupAndExit(exitCode) {
  if (finishing) return;
  finishing = true;
  clearTimeout(timer);
  if (timedOut) {
    signalGroup(false);
    const graceDeadline = Date.now() + 200;
    while ((groupAlive() || !childClosed) && Date.now() < graceDeadline) {
      await sleep(20);
    }
    if (groupAlive() || !childClosed) {
      signalGroup(true);
      const killDeadline = Date.now() + 2000;
      while ((groupAlive() || !childClosed) && Date.now() < killDeadline) {
        await sleep(20);
      }
    }
    await Promise.race([childClosedPromise, sleep(200)]);
  }
  const elapsed = Date.now() - start;
  if (timedOut) {
    process.stdout.write("__TZ_T0_TIMEOUT__=1\\n");
  }
  process.stdout.write("__TZ_T0_MS__=" + elapsed + "\\n");
  process.exit(timedOut ? 124 : exitCode);
}

const timer = setTimeout(() => {
  timedOut = true;
  void drainGroupAndExit(124);
}, remaining);
timer.unref();

process.on("SIGTERM", () => { timedOut = true; void drainGroupAndExit(124); });
process.on("SIGINT", () => { timedOut = true; void drainGroupAndExit(124); });

child.on("error", err => {
  childClosed = true;
  resolveChildClosed();
  process.stderr.write(String(err) + "\\n");
  void drainGroupAndExit(1);
});

child.on("close", (code, signal) => {
  childClosed = true;
  resolveChildClosed();
  void drainGroupAndExit(code ?? (signal ? 1 : 0));
});
`;

export function measureT0Clippy(root, runnerOptions = {}) {
  const cold = runnerOptions.coldOverride ?? !existsSync(path.join(root, 'target', 'debug', '.fingerprint'));
  const cargoCmd = runnerOptions.cargoCmd ?? 'cargo';
  const cargoArgs = runnerOptions.cargoArgs ?? [
    'clippy', '--locked', '--workspace', '--lib', '--bins', '--', '-D', 'warnings',
  ];
  const timeoutMs = runnerOptions.timeoutMs ?? 300_000;
  const slotScript = runnerOptions.slotScript ?? path.join(root, 'scripts', 'slot.mjs');

  const outerStart = Date.now();
  const deadlineAt = outerStart + timeoutMs;
  const useSlot = existsSync(slotScript);
  const probeArgs = ['-e', T0_PROBE_SCRIPT, String(deadlineAt), cargoCmd, ...cargoArgs];
  const args = useSlot
    ? [slotScript, '--', process.execPath, ...probeArgs]
    : probeArgs;
  const res = spawnSync(process.execPath, args, {
    cwd: root,
    encoding: 'utf8',
    timeout: timeoutMs + 3_000,
    env: runnerOptions.env ?? process.env,
  });
  const totalMs = Date.now() - outerStart;
  const marker = /__TZ_T0_MS__=(\d+)/.exec(res.stdout ?? '');
  const innerMs = marker ? Number(marker[1]) : null;
  const innerTimedOut = (res.stdout ?? '').includes('__TZ_T0_TIMEOUT__=1');
  const timedOut = Boolean(innerTimedOut || res.error?.code === 'ETIMEDOUT' || res.signal);
  return {
    ok: res.status === 0 && !timedOut && innerMs !== null,
    cold,
    timedOut,
    seconds: innerMs !== null ? +(innerMs / 1000).toFixed(2) : null,
    queueSeconds: innerMs !== null ? +Math.max(0, (totalMs - innerMs) / 1000).toFixed(2) : +(totalMs / 1000).toFixed(2),
  };
}

function collectGitHubTelemetry(root, ghOptions = {}) {
  const ghCmd = ghOptions.ghCmd ?? 'gh';
  const telemetry = {
    available: false,
    runsAvailable: false,
    prsAvailable: false,
    ciMedianMinutes: null,
    recentPrs: [],
    prReviewRounds: null,
    warnings: [],
    errors: [],
  };
  try {
    const runsRaw = execFileSync(
      ghCmd,
      ['run', 'list', '--workflow', 'ci.yml', '--status', 'completed', '--limit', '10', '--json', 'databaseId,conclusion,createdAt,updatedAt,event'],
      { cwd: root, encoding: 'utf8', timeout: 20_000, stdio: ['ignore', 'pipe', 'pipe'] },
    );
    const runs = JSON.parse(runsRaw);
    const durationsMin = runs
      .filter(r => r.conclusion === 'success' && r.createdAt && r.updatedAt)
      .map(r => (Date.parse(r.updatedAt) - Date.parse(r.createdAt)) / 60_000)
      .filter(n => Number.isFinite(n) && n > 0);
    telemetry.runsAvailable = true;
    telemetry.ciMedianMinutes = durationsMin.length ? +median(durationsMin).toFixed(1) : null;
  } catch (error) {
    telemetry.errors.push({
      stage: 'ci_runs',
      message: (error instanceof Error ? error.message : String(error)).split('\n')[0],
    });
  }

  try {
    const prsRaw = execFileSync(
      ghCmd,
      ['pr', 'list', '--state', 'merged', '--limit', '5', '--json', 'number,title,createdAt,mergedAt,labels'],
      { cwd: root, encoding: 'utf8', timeout: 20_000, stdio: ['ignore', 'pipe', 'pipe'] },
    );
    const prs = JSON.parse(prsRaw);
    telemetry.prsAvailable = true;
    telemetry.recentPrs = prs.map(pr => {
      const leadMinutes = pr.createdAt && pr.mergedAt
        ? +((Date.parse(pr.mergedAt) - Date.parse(pr.createdAt)) / 60_000).toFixed(1)
        : null;
      const labels = (pr.labels ?? []).map(l => l.name);
      return { number: pr.number, title: pr.title, leadMinutes, labels, reviewRounds: null };
    });
    const fullLabelCount = telemetry.recentPrs.filter(pr => pr.labels.includes('ci:full')).length;
    if (telemetry.recentPrs.length >= 3 && fullLabelCount === telemetry.recentPrs.length) {
      telemetry.warnings.push(`All ${telemetry.recentPrs.length} most recent merged PRs used \`ci:full\`; prefer narrow labels (\`ci:targets\`, \`ci:windows\`, \`ci:vscode\`) when changes are platform/subsystem-scoped.`);
    }
  } catch (error) {
    telemetry.errors.push({
      stage: 'merged_prs',
      message: (error instanceof Error ? error.message : String(error)).split('\n')[0],
    });
  }

  // One review submitted by the Copilot reviewer is one round; replies of the author are reviews of their own login.
  // `gh pr view` pages through every review of a pull request, while `gh pr list --json reviews` stops at 100.
  try {
    for (const pr of telemetry.recentPrs) {
      const reviewsRaw = execFileSync(
        ghCmd,
        ['pr', 'view', String(pr.number), '--json', 'reviews'],
        { cwd: root, encoding: 'utf8', timeout: 20_000, maxBuffer: 64 * 1024 * 1024, stdio: ['ignore', 'pipe', 'pipe'] },
      );
      pr.reviewRounds = (JSON.parse(reviewsRaw).reviews ?? [])
        .filter(r => (r.author?.login ?? '').startsWith('copilot-pull-request-reviewer')).length;
    }
    const rounds = telemetry.recentPrs.map(pr => pr.reviewRounds).filter(n => n > 0);
    if (rounds.length) {
      telemetry.prReviewRounds = { reviewedPrs: rounds.length, median: +median(rounds).toFixed(1), max: Math.max(...rounds) };
    }
  } catch (error) {
    telemetry.errors.push({
      stage: 'pr_reviews',
      message: (error instanceof Error ? error.message : String(error)).split('\n')[0],
    });
  }

  telemetry.available = telemetry.runsAvailable && telemetry.prsAvailable;
  return telemetry;
}

export function auditRepository(root = defaultRoot, options = {}) {
  const {
    measureT0 = false,
    withGitHub = false,
    skipScripts = false,
  } = options;

  const rustCodeFiles = [
    ...walkFiles(path.join(root, 'src'), p => p.endsWith('.rs')),
    ...walkFiles(path.join(root, 'crates'), p => p.endsWith('.rs')),
  ];
  const testRsFiles = walkFiles(path.join(root, 'tests'), p => p.endsWith('.rs'));
  const hasTensorParts = existsSync(path.join(root, 'std', 'tensor'))
    && readdirSync(path.join(root, 'std', 'tensor')).some(name => name.endsWith('.part'));
  const stdFiles = walkFiles(
    path.join(root, 'std'),
    p => /\.(tz|tt|tc|part)$/.test(p) && !(hasTensorParts && rel(root, p) === 'std/Tensor.tz'),
  );
  const hasDocLanguageSlices = existsSync(path.join(root, 'docs', 'language'));
  const hasDocArchSlices = existsSync(path.join(root, 'docs', 'architecture'));
  const docFiles = walkFiles(path.join(root, 'docs'), p => {
    if (!p.endsWith('.md')) return false;
    const r = rel(root, p);
    if (hasDocLanguageSlices && r === 'docs/language.md') return false;
    if (hasDocArchSlices && r === 'docs/architecture.md') return false;
    if (r === 'docs/benchmarks.md') return false;
    return true;
  });

  const rsRanked = rustCodeFiles
    .map(p => ({ file: rel(root, p), lines: countLines(readFileSync(p, 'utf8')) }))
    .sort((a, b) => b.lines - a.lines || a.file.localeCompare(b.file));
  const tzRanked = stdFiles
    .map(p => ({ file: rel(root, p), lines: countLines(readFileSync(p, 'utf8')) }))
    .sort((a, b) => b.lines - a.lines || a.file.localeCompare(b.file));
  const docRanked = docFiles
    .map(p => ({ file: rel(root, p), bytes: statSync(p).size }))
    .sort((a, b) => b.bytes - a.bytes || a.file.localeCompare(b.file));

  const triggers = [];
  const watches = [];

  for (const item of rsRanked) {
    if (item.lines > THRESHOLDS.rsLinesTrigger) {
      triggers.push({
        id: 'rs_file_lines_exceeded',
        file: item.file,
        value: item.lines,
        threshold: THRESHOLDS.rsLinesTrigger,
        action: 'Split cohesive submodules or extract a workspace crate under crates/.',
      });
    } else if (item.lines > THRESHOLDS.rsLinesWatch) {
      watches.push({ id: 'rs_file_lines_watch', file: item.file, value: item.lines, threshold: THRESHOLDS.rsLinesWatch });
    }
  }

  for (const item of tzRanked) {
    if (item.lines > THRESHOLDS.tzLinesTrigger) {
      triggers.push({
        id: 'tz_file_lines_exceeded',
        file: item.file,
        value: item.lines,
        threshold: THRESHOLDS.tzLinesTrigger,
        action: 'Split into deterministic .part slices with a --check assembly script or separate module.',
      });
    } else if (item.lines > THRESHOLDS.tzLinesWatch) {
      watches.push({ id: 'tz_file_lines_watch', file: item.file, value: item.lines, threshold: THRESHOLDS.tzLinesWatch });
    }
  }

  for (const item of docRanked) {
    if (item.bytes > THRESHOLDS.docBytesTrigger) {
      triggers.push({
        id: 'doc_file_bytes_exceeded',
        file: item.file,
        value: item.bytes,
        threshold: THRESHOLDS.docBytesTrigger,
        action: 'Split large Markdown specification into smaller chapter files assembled by scripts/gen-docs.mjs.',
      });
    } else if (item.bytes > THRESHOLDS.docBytesWatch) {
      watches.push({ id: 'doc_file_bytes_watch', file: item.file, value: item.bytes, threshold: THRESHOLDS.docBytesWatch });
    }
  }

  const targetDeps = inspectTargetDebugDeps(root);
  if (targetDeps && targetDeps.files > THRESHOLDS.targetDebugDepsFilesWatch) {
    watches.push({
      id: 'target_debug_deps_stale_files_watch',
      file: 'target/debug/deps',
      value: targetDeps.files,
      threshold: THRESHOLDS.targetDebugDepsFilesWatch,
    });
  }

  const t0 = measureT0 ? measureT0Clippy(root, options.t0RunnerOptions) : null;
  if (t0 && t0.ok && !t0.cold && t0.seconds !== null && t0.seconds > THRESHOLDS.t0ClippySecondsTrigger) {
    triggers.push({
      id: 't0_clippy_seconds_exceeded',
      file: 'Cargo.toml',
      value: t0.seconds,
      threshold: THRESHOLDS.t0ClippySecondsTrigger,
      action: 'Extract independent subsystems from root `tsuzuri` crate into workspace crates under crates/.',
    });
  }

  const github = withGitHub ? collectGitHubTelemetry(root, options.ghOptions) : null;
  if (github?.ciMedianMinutes !== null && github?.ciMedianMinutes !== undefined && github.ciMedianMinutes > THRESHOLDS.ciWorkflowMinutesTrigger) {
    triggers.push({
      id: 'ci_workflow_minutes_exceeded',
      file: '.github/workflows/ci.yml',
      value: github.ciMedianMinutes,
      threshold: THRESHOLDS.ciWorkflowMinutesTrigger,
      action: 'Increase `rust` slice count in .github/workflows/ci.yml or split slow suites in `checks (suites)`.',
    });
  }

  const reviewRounds = github?.prReviewRounds?.median ?? null;
  if (reviewRounds !== null && reviewRounds > THRESHOLDS.prReviewRoundsTrigger) {
    triggers.push({
      id: 'pr_review_rounds_exceeded',
      file: '.github/copilot-instructions.md',
      value: reviewRounds,
      threshold: THRESHOLDS.prReviewRoundsTrigger,
      action: 'Run `node scripts/check-pr-ready.mjs` before opening a pull request, settle the review within three rounds (AGENTS.md, CI), and tighten .github/copilot-instructions.md where the extra rounds were speculative.',
    });
  } else if (reviewRounds !== null && reviewRounds > THRESHOLDS.prReviewRoundsWatch) {
    watches.push({ id: 'pr_review_rounds_watch', file: '.github/copilot-instructions.md', value: reviewRounds, threshold: THRESHOLDS.prReviewRoundsWatch });
  }

  const cargoAudit = checkCargoAndTests(root);
  const rustViolations = checkRustPreventiveRules(root, [...rustCodeFiles, ...testRsFiles]);
  const scriptChecks = skipScripts
    ? { violations: checkChapterParity(root), incompleteChecks: [] }
    : checkSplitScripts(root, options);
  const incompleteChecks = [...scriptChecks.incompleteChecks];
  if (github?.errors?.length) {
    for (const err of github.errors) {
      incompleteChecks.push({
        id: `github_${err.stage}_unavailable`,
        file: '.github/workflows/ci.yml',
        detail: `GitHub telemetry (${err.stage}) failed: ${err.message}`,
      });
    }
  }
  if (t0 && !t0.ok) {
    incompleteChecks.push({
      id: 't0_clippy_failed',
      file: 'Cargo.toml',
      detail: t0.timedOut
        ? 'T0 clippy timed out before completing; fix hang/slot contention before evaluating T0 threshold.'
        : 'T0 clippy exited non-zero; fix compile/lint errors before evaluating T0 threshold.',
    });
  } else if (t0?.cold) {
    incompleteChecks.push({
      id: 't0_clippy_cold_target',
      file: 'target/debug/.fingerprint',
      detail: `T0 clippy ran against a cold target directory (${t0.seconds}s); re-run once warm to evaluate incremental T0 threshold.`,
    });
  }
  const violations = [...cargoAudit.violations, ...rustViolations, ...scriptChecks.violations];

  return {
    thresholds: THRESHOLDS,
    scale: {
      rustFileCount: rustCodeFiles.length,
      rustTotalLines: rsRanked.reduce((sum, x) => sum + x.lines, 0),
      stdFileCount: stdFiles.length,
      stdTotalLines: tzRanked.reduce((sum, x) => sum + x.lines, 0),
      cargoTestTargets: cargoAudit.testTargetCount,
      autotestsDisabled: cargoAudit.autotestsDisabled,
      targetDebugDeps: targetDeps,
      topRustFiles: rsRanked.slice(0, 10),
      topStdFiles: tzRanked.slice(0, 8),
      topDocFiles: docRanked.slice(0, 6),
    },
    t0,
    github,
    hotspots: collectGitHotspots(root),
    tickets: scanTickets(root),
    triggers,
    watches,
    violations,
    incompleteChecks,
  };
}

export function renderMarkdownReport(report) {
  const lines = [
    '# Development Velocity Audit Report',
    '',
    `- Rust files: ${report.scale.rustFileCount} (${report.scale.rustTotalLines} lines)`,
    `- Std files (active slices): ${report.scale.stdFileCount} (${report.scale.stdTotalLines} lines)`,
    `- Cargo [[test]] targets: ${report.scale.cargoTestTargets} (autotestsDisabled=${report.scale.autotestsDisabled})`,
  ];
  if (report.scale.targetDebugDeps) {
    lines.push(`- target/debug/deps: ${report.scale.targetDebugDeps.files} entries`);
  }
  if (report.t0) {
    lines.push(`- T0 clippy: ${report.t0.seconds ?? 'N/A'}s (queue=${report.t0.queueSeconds}s, ok=${report.t0.ok})`);
  }
  if (report.github?.runsAvailable) {
    lines.push(`- ci.yml median duration: ${report.github.ciMedianMinutes ?? 'N/A'} min`);
  }
  if (report.github?.prReviewRounds) {
    const rounds = report.github.prReviewRounds;
    lines.push(`- Copilot review rounds per merged PR: median ${rounds.median}, max ${rounds.max} (${rounds.reviewedPrs} reviewed PRs)`);
  }
  if (report.github?.warnings?.length) {
    lines.push(`- GitHub warnings: ${report.github.warnings.length}`);
    for (const gw of report.github.warnings) {
      lines.push(`  - [GITHUB WARNING] ${gw}`);
    }
  }
  lines.push(`- Next ticket IDs: PB=${report.tickets.nextIds.PB}, G=${report.tickets.nextIds.G}, PR=${report.tickets.nextIds.PR}, PM=${report.tickets.nextIds.PM}`);
  lines.push(`- Triggers fired: ${report.triggers.length}`);
  for (const t of report.triggers) {
    lines.push(`  - [TRIGGER] ${t.id}: ${t.file} (${t.value} > ${t.threshold}) -> ${t.action}`);
  }
  lines.push(`- Preventive rule violations: ${report.violations.length}`);
  for (const v of report.violations) {
    lines.push(`  - [VIOLATION] ${v.id}: ${v.file} — ${v.detail}`);
  }
  if (report.incompleteChecks?.length) {
    lines.push(`- Incomplete checks: ${report.incompleteChecks.length}`);
    for (const ic of report.incompleteChecks) {
      lines.push(`  - [INCOMPLETE] ${ic.id}: ${ic.file} — ${ic.detail}`);
    }
  }
  if (report.watches.length) {
    lines.push(`- Advisory watches: ${report.watches.length}`);
    for (const w of report.watches) {
      lines.push(`  - [WATCH] ${w.id}: ${w.file} (${w.value} > ${w.threshold})`);
    }
  }
  return lines.join('\n') + '\n';
}

export function parseArgs(argv) {
  const options = { root: defaultRoot, json: false, measureT0: false, withGitHub: false, skipScripts: false };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--json') options.json = true;
    else if (arg === '--measure-t0') options.measureT0 = true;
    else if (arg === '--with-github') options.withGitHub = true;
    else if (arg === '--skip-scripts') options.skipScripts = true;
    else if (arg === '--root') {
      const value = argv[++i];
      if (!value) throw new Error('--root requires a directory path');
      options.root = path.resolve(value);
    } else {
      throw new Error(`Usage: audit-velocity.mjs [--root DIR] [--json] [--measure-t0] [--with-github] [--skip-scripts]`);
    }
  }
  return options;
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  try {
    const opts = parseArgs(process.argv.slice(2));
    const report = auditRepository(opts.root, opts);
    if (opts.json) {
      process.stdout.write(JSON.stringify(report, null, 2) + '\n');
    } else {
      process.stdout.write(renderMarkdownReport(report));
    }
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
