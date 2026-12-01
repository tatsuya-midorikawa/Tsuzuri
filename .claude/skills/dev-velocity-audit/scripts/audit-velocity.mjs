// Read-only diagnostic collector for the dev-velocity-audit skill.
// Inspects repository scale, quantitative thresholds, daily preventive rules, git hotspots,
// ticket numbering, and optional local T0 / GitHub Actions / PR telemetry.
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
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

function scanTickets(root) {
  const prefixes = ['PB', 'PR', 'PM', 'PX', 'G'];
  const maxByPrefix = Object.fromEntries(prefixes.map(prefix => [prefix, 0]));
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
  const nextIds = Object.fromEntries(
    prefixes.map(prefix => [prefix, `${prefix}${String(maxByPrefix[prefix] + 1).padStart(2, '0')}`]),
  );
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
      const text = readFileSync(path.join(testsDir, entry.name), 'utf8');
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

function checkRustPreventiveRules(root, rsFiles) {
  const violations = [];
  const pinPattern = /assert_eq!\s*\(\s*(?:(?:crate::)?(?:stdlib::)?SOURCES\.len\(\)|(?:crate::check::)?Builtin::ALL\.len\(\)|DiagnosticKind::ALL\.len\(\)|Capability::ALL\.len\(\))\s*,\s*\d+\b|assert_eq!\s*\(\s*\d+\s*,\s*(?:(?:crate::)?(?:stdlib::)?SOURCES\.len\(\)|(?:crate::check::)?Builtin::ALL\.len\(\)|DiagnosticKind::ALL\.len\(\)|Capability::ALL\.len\(\))/;

  for (const absPath of rsFiles) {
    const relPath = rel(root, absPath);
    const text = readFileSync(absPath, 'utf8');
    if (pinPattern.test(text)) {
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
    const text = readFileSync(full, 'utf8');
    if (!text.includes('builtin_facts')) {
      violations.push({
        id: 'duplicate_builtin_fact_table',
        file: consumer,
        detail: `${consumer} no longer delegates to crate::check::effects::builtin_facts.`,
      });
    }
  }

  return violations;
}

function checkSplitScripts(root) {
  const violations = [];
  const checks = [
    ['scripts/gen-tensor-operators.mjs', ['--check']],
    ['scripts/check-guide-lite.mjs', []],
    ['scripts/repo-kb.mjs', ['build']],
  ];
  const debugBin = path.join(root, 'target', 'debug', process.platform === 'win32' ? 'tsuzuri.exe' : 'tsuzuri');
  if (existsSync(debugBin)) {
    checks.unshift(['scripts/gen-docs.mjs', ['--check', '--bin', debugBin]]);
  }
  for (const [scriptRel, args] of checks) {
    const scriptAbs = path.join(root, scriptRel);
    if (!existsSync(scriptAbs)) continue;
    const res = spawnSync(process.execPath, [scriptAbs, ...args], {
      cwd: root,
      encoding: 'utf8',
      timeout: 60_000,
    });
    const combined = `${res.stdout ?? ''}\n${res.stderr ?? ''}`;
    if (res.status !== 0 || (scriptRel === 'scripts/repo-kb.mjs' && !combined.includes('warnings=0'))) {
      violations.push({
        id: 'split_assembly_drift',
        file: scriptRel,
        detail: `${scriptRel} ${args.join(' ')} failed: ${combined.trim().split('\n')[0]}`,
      });
    }
  }
  return violations;
}

function inspectTargetDebugDeps(root) {
  const depsDir = path.join(root, 'target', 'debug', 'deps');
  if (!existsSync(depsDir)) return null;
  const entries = readdirSync(depsDir);
  return {
    files: entries.length,
  };
}

function measureT0Clippy(root) {
  const started = Date.now();
  const slotScript = path.join(root, 'scripts', 'slot.mjs');
  const cmd = existsSync(slotScript) ? process.execPath : 'cargo';
  const args = existsSync(slotScript)
    ? [slotScript, '--', 'cargo', 'clippy', '--locked', '--workspace', '--lib', '--bins', '--', '-D', 'warnings']
    : ['clippy', '--locked', '--workspace', '--lib', '--bins', '--', '-D', 'warnings'];
  const res = spawnSync(cmd, args, { cwd: root, encoding: 'utf8', timeout: 300_000 });
  return {
    ok: res.status === 0,
    seconds: +((Date.now() - started) / 1000).toFixed(2),
  };
}

function collectGitHubTelemetry(root) {
  const telemetry = { available: false, ciMedianMinutes: null, recentPrs: [], warnings: [] };
  try {
    const runsRaw = execFileSync(
      'gh',
      ['run', 'list', '--workflow', 'ci.yml', '--status', 'completed', '--limit', '10', '--json', 'databaseId,conclusion,createdAt,updatedAt,event'],
      { cwd: root, encoding: 'utf8', timeout: 20_000, stdio: ['ignore', 'pipe', 'pipe'] },
    );
    const runs = JSON.parse(runsRaw);
    const durationsMin = runs
      .filter(r => r.conclusion === 'success' && r.createdAt && r.updatedAt)
      .map(r => (Date.parse(r.updatedAt) - Date.parse(r.createdAt)) / 60_000)
      .filter(n => Number.isFinite(n) && n > 0);
    telemetry.available = true;
    telemetry.ciMedianMinutes = durationsMin.length ? +median(durationsMin).toFixed(1) : null;

    const prsRaw = execFileSync(
      'gh',
      ['pr', 'list', '--state', 'merged', '--limit', '5', '--json', 'number,title,createdAt,mergedAt,labels'],
      { cwd: root, encoding: 'utf8', timeout: 20_000, stdio: ['ignore', 'pipe', 'pipe'] },
    );
    const prs = JSON.parse(prsRaw);
    telemetry.recentPrs = prs.map(pr => {
      const leadMinutes = pr.createdAt && pr.mergedAt
        ? +((Date.parse(pr.mergedAt) - Date.parse(pr.createdAt)) / 60_000).toFixed(1)
        : null;
      const labels = (pr.labels ?? []).map(l => l.name);
      return { number: pr.number, title: pr.title, leadMinutes, labels };
    });
    const fullLabelCount = telemetry.recentPrs.filter(pr => pr.labels.includes('ci:full')).length;
    if (telemetry.recentPrs.length >= 3 && fullLabelCount === telemetry.recentPrs.length) {
      telemetry.warnings.push('All 5 most recent merged PRs used `ci:full`; prefer narrow labels (`ci:targets`, `ci:windows`, `ci:vscode`) when changes are platform/subsystem-scoped.');
    }
  } catch {
    return telemetry;
  }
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

  const t0 = measureT0 ? measureT0Clippy(root) : null;
  if (t0 && t0.seconds > THRESHOLDS.t0ClippySecondsTrigger) {
    triggers.push({
      id: 't0_clippy_seconds_exceeded',
      file: 'Cargo.toml',
      value: t0.seconds,
      threshold: THRESHOLDS.t0ClippySecondsTrigger,
      action: 'Extract independent subsystems from root `tsuzuri` crate into workspace crates under crates/.',
    });
  }

  const github = withGitHub ? collectGitHubTelemetry(root) : null;
  if (github?.ciMedianMinutes !== null && github?.ciMedianMinutes !== undefined && github.ciMedianMinutes > THRESHOLDS.ciWorkflowMinutesTrigger) {
    triggers.push({
      id: 'ci_workflow_minutes_exceeded',
      file: '.github/workflows/ci.yml',
      value: github.ciMedianMinutes,
      threshold: THRESHOLDS.ciWorkflowMinutesTrigger,
      action: 'Increase `rust` slice count in .github/workflows/ci.yml or split slow suites in `checks (suites)`.',
    });
  }

  const cargoAudit = checkCargoAndTests(root);
  const rustViolations = checkRustPreventiveRules(root, [...rustCodeFiles, ...testRsFiles]);
  const scriptViolations = skipScripts ? [] : checkSplitScripts(root);
  const violations = [...cargoAudit.violations, ...rustViolations, ...scriptViolations];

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
    lines.push(`- T0 clippy: ${report.t0.seconds}s (ok=${report.t0.ok})`);
  }
  if (report.github?.available) {
    lines.push(`- ci.yml median duration: ${report.github.ciMedianMinutes ?? 'N/A'} min`);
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
