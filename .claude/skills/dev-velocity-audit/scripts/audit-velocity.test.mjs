import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import * as path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { auditRepository, renderMarkdownReport, THRESHOLDS } from './audit-velocity.mjs';

const repository = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../..');
const scriptPath = fileURLToPath(new URL('./audit-velocity.mjs', import.meta.url));

function makeHealthyFixture() {
  const root = mkdtempSync(path.join(tmpdir(), 'tz-vel-audit-'));
  mkdirSync(path.join(root, 'src', 'kg'), { recursive: true });
  mkdirSync(path.join(root, 'crates', 'sub', 'src'), { recursive: true });
  mkdirSync(path.join(root, 'std', 'tensor'), { recursive: true });
  mkdirSync(path.join(root, 'tests'), { recursive: true });
  mkdirSync(path.join(root, 'docs', 'language'), { recursive: true });
  mkdirSync(path.join(root, '_perfs', '_completed'), { recursive: true });
  mkdirSync(path.join(root, '_features', '_completed'), { recursive: true });

  writeFileSync(
    path.join(root, 'Cargo.toml'),
    '[workspace]\nmembers = [".", "crates/sub"]\n[package]\nname = "demo"\nversion = "0.1.0"\nautotests = false\n\n[[test]]\nname = "suite_core"\npath = "tests/suite_core.rs"\n',
  );
  writeFileSync(path.join(root, 'src', 'lib.rs'), 'pub fn ok() {}\n');
  writeFileSync(
    path.join(root, 'src', 'kg', 'effects.rs'),
    '/// Delegates to effects::builtin_facts.\npub fn lookup(b: u8) { crate::check::effects::builtin_facts(b); }\n',
  );
  writeFileSync(
    path.join(root, 'src', 'pure_rules.rs'),
    '/// Delegates to effects::builtin_facts.\npub fn impure(b: u8) { crate::check::effects::builtin_facts(b); }\n',
  );
  writeFileSync(path.join(root, 'crates', 'sub', 'src', 'lib.rs'), 'pub fn sub() {}\n');
  writeFileSync(path.join(root, 'std', 'tensor', '01-base.part'), 'def id :: i64 -> i64 = \\x -> x\n');
  // Assembled Tensor.tz exceeds tzLinesTrigger, but should be ignored because std/tensor/*.part exists.
  writeFileSync(path.join(root, 'std', 'Tensor.tz'), 'def x :: i64 = 1\n'.repeat(THRESHOLDS.tzLinesTrigger + 100));
  const chapterText = '# Intro\n\nBody.\n';
  writeFileSync(path.join(root, 'docs', 'language', '01-intro.md'), chapterText);
  // Matching concatenated chapter output (parity holds) even though assembled file is present.
  writeFileSync(path.join(root, 'docs', 'language.md'), chapterText);
  writeFileSync(path.join(root, 'tests', 'suite_core.rs'), 'mod sample;\n');
  writeFileSync(path.join(root, 'tests', 'sample.rs'), '#[test]\nfn works() {}\n');
  writeFileSync(path.join(root, '_perfs', 'PB10-open.md'), '# PB10: Open perf ticket\n');
  writeFileSync(path.join(root, '_perfs', '_completed', 'PB25-done.md'), '# PB25: Done perf ticket\n');
  writeFileSync(path.join(root, '_features', '_completed', 'G46-done.md'), '# G46: Done feature ticket\n');
  return root;
}

test('healthy repository fixture passes with zero triggers/violations and computes next ticket IDs', () => {
  const root = makeHealthyFixture();
  try {
    const report = auditRepository(root, { skipScripts: true });
    assert.deepEqual(report.triggers, []);
    assert.deepEqual(report.violations, []);
    assert.equal(report.tickets.nextIds.PB, 'PB26');
    assert.equal(report.tickets.nextIds.G, 'G47');
    assert.equal(report.tickets.openPerfs.length, 1);
    assert.equal(report.tickets.openPerfs[0].id, 'PB10');
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('the G ticket series goes on with a second letter when its two digits run out', () => {
  const root = makeHealthyFixture();
  try {
    for (const [last, next] of [['G98', 'G99'], ['G99', 'GA01'], ['GA61', 'GA62'], ['GA99', 'GB01']]) {
      writeFileSync(path.join(root, '_features', '_completed', `${last}-done.md`), `# ${last}: Done feature ticket\n`);
      assert.equal(auditRepository(root, { skipScripts: true }).tickets.nextIds.G, next);
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('threshold triggers and preventive violations are deterministically detected', () => {
  const root = makeHealthyFixture();
  try {
    writeFileSync(
      path.join(root, 'Cargo.toml'),
      '[package]\nname = "demo"\nversion = "0.1.0"\n\n[[test]]\nname = "suite_core"\npath = "tests/suite_core.rs"\n',
    );
    writeFileSync(path.join(root, 'src', 'huge.rs'), '// line\n'.repeat(THRESHOLDS.rsLinesTrigger + 5));
    writeFileSync(path.join(root, 'std', 'Huge.tz'), '// line\n'.repeat(THRESHOLDS.tzLinesTrigger + 5));
    // Block-commented `mod orphan;` inside suite_core.rs must NOT count as registering `tests/orphan.rs`.
    writeFileSync(path.join(root, 'tests', 'suite_core.rs'), 'mod sample;\n/*\nmod orphan;\n*/\n');
    writeFileSync(path.join(root, 'tests', 'orphan.rs'), '#[test]\nfn pin() { assert_eq!(SOURCES.len(), 84); }\n');
    // Keep `builtin_facts` in doc comments and string literals, but remove the actual call!
    writeFileSync(
      path.join(root, 'src', 'pure_rules.rs'),
      '/// Still mentions effects::builtin_facts in comments.\npub fn impure() -> &\'static str { "builtin_facts(x)" }\n',
    );
    // Introduce chapter parity drift in docs/language.md.
    writeFileSync(path.join(root, 'docs', 'language.md'), '# Stale assembled doc\n');

    const report = auditRepository(root, { skipScripts: true });
    const triggerIds = report.triggers.map(t => t.id).sort();
    const violationIds = report.violations.map(v => v.id).sort();

    assert.deepEqual(triggerIds, ['rs_file_lines_exceeded', 'tz_file_lines_exceeded']);
    assert.deepEqual(violationIds, [
      'autotests_not_disabled',
      'duplicate_builtin_fact_table',
      'hardcoded_collection_count_pin',
      'split_assembly_drift',
      'unregistered_integration_test',
    ]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('missing compiler reports incomplete check without hiding chapter drift, and repo-kb verify stays read-only', () => {
  const root = makeHealthyFixture();
  try {
    mkdirSync(path.join(root, 'scripts'), { recursive: true });
    writeFileSync(path.join(root, 'scripts', 'gen-docs.mjs'), '// stub\n');
    writeFileSync(path.join(root, 'scripts', 'gen-tensor-operators.mjs'), 'process.exit(0);\n');
    writeFileSync(path.join(root, 'scripts', 'check-guide-lite.mjs'), 'process.exit(0);\n');
    writeFileSync(
      path.join(root, 'scripts', 'repo-kb.mjs'),
      'if (process.argv[2] !== "verify") process.exit(2); process.exit(0);\n',
    );
    mkdirSync(path.join(root, 'target', 'repo-kb'), { recursive: true });
    writeFileSync(
      path.join(root, 'target', 'repo-kb', 'manifest.json'),
      JSON.stringify({ warnings: ['ticket_id_mismatch _perfs/PB99.md'] }),
    );

    const report = auditRepository(root, { compilerBin: '' });
    assert.ok(report.incompleteChecks.some(c => c.id === 'gen_docs_compiler_unavailable'));
    assert.ok(report.violations.some(v => v.id === 'split_assembly_drift' && v.file === 'target/repo-kb/manifest.json'));

    // Even when a compiler is supplied and `gen-docs.mjs` runs, an existing `target/gen-docs` directory is preserved untouched.
    mkdirSync(path.join(root, 'target', 'gen-docs', 'std-doc'), { recursive: true });
    const sentinel = path.join(root, 'target', 'gen-docs', 'std-doc', 'keep.md');
    writeFileSync(sentinel, 'preserve-me\n');
    writeFileSync(
      path.join(root, 'scripts', 'gen-docs.mjs'),
      'export function assembleChapters() { return []; }\nexport function parseStdPage() { return []; }\nexport function checkBlocks(ctx) { ctx.std(); return { checked: 1, stale: [], skipped: [] }; }\n',
    );
    const fakeCompiler = path.join(root, 'fake-tsuzuri.sh');
    if (process.platform !== 'win32') {
      writeFileSync(fakeCompiler, '#!/bin/sh\nmkdir -p "$3"\necho "# M" > "$3/Array.md"\nexit 0\n');
      chmodSync(fakeCompiler, 0o755);
      const reportWithBin = auditRepository(root, { compilerBin: fakeCompiler });
      assert.equal(readFileSync(sentinel, 'utf8'), 'preserve-me\n', 'existing target/gen-docs/std-doc contents must remain untouched');
      assert.equal(reportWithBin.incompleteChecks.some(c => c.id === 'gen_docs_compiler_unavailable'), false);

      // Stale generated blocks also clean up the isolated temp directory via finally (no tz-audit-gendocs-* leak).
      const customTmp = mkdtempSync(path.join(tmpdir(), 'tz-gendocs-leakcheck-'));
      const prevTmpDir = process.env.TMPDIR;
      try {
        process.env.TMPDIR = customTmp;
        writeFileSync(
          path.join(root, 'scripts', 'gen-docs.mjs'),
          'export function assembleChapters() { return []; }\nexport function parseStdPage() { return []; }\nexport function checkBlocks(ctx) { ctx.std(); return { checked: 1, stale: ["stale docs/language.md"], skipped: [] }; }\n',
        );
        const staleReport = auditRepository(root, { compilerBin: fakeCompiler });
        assert.ok(staleReport.violations.some(v => v.id === 'split_assembly_drift' && v.file === 'scripts/gen-docs.mjs'));
        assert.deepEqual(readdirSync(customTmp).filter(n => n.startsWith('tz-audit-gendocs-')), []);
      } finally {
        if (prevTmpDir === undefined) delete process.env.TMPDIR;
        else process.env.TMPDIR = prevTmpDir;
        rmSync(customTmp, { recursive: true, force: true });
      }
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('T0 timing excludes slot queue wait and does not fire crate-extraction trigger on failed runs', () => {
  const root = makeHealthyFixture();
  try {
    const slotScript = path.join(root, 'fake-slot.mjs');
    writeFileSync(
      slotScript,
      [
        'import { spawnSync } from "node:child_process";',
        'const sep = process.argv.indexOf("--");',
        'const [cmd, ...args] = process.argv.slice(sep + 1);',
        'await new Promise(r => setTimeout(r, 250));',
        'const res = spawnSync(cmd, args, { stdio: "inherit" });',
        'process.exit(res.status ?? 1);',
      ].join('\n'),
    );

    const okReport = auditRepository(root, {
      skipScripts: true,
      measureT0: true,
      t0RunnerOptions: {
        coldOverride: false,
        slotScript,
        cargoCmd: process.execPath,
        cargoArgs: ['-e', 'process.exit(0)'],
      },
    });
    assert.equal(okReport.t0.ok, true);
    assert.ok(okReport.t0.queueSeconds >= 0.2, `expected queueSeconds >= 0.2, got ${okReport.t0.queueSeconds}`);
    assert.ok(okReport.t0.seconds < 0.2, `expected inner seconds < 0.2, got ${okReport.t0.seconds}`);

    const failedReport = auditRepository(root, {
      skipScripts: true,
      measureT0: true,
      t0RunnerOptions: {
        coldOverride: false,
        slotScript,
        cargoCmd: process.execPath,
        cargoArgs: ['-e', 'process.exit(1)'],
      },
    });
    assert.equal(failedReport.t0.ok, false);
    assert.equal(failedReport.triggers.some(t => t.id === 't0_clippy_seconds_exceeded'), false);
    assert.equal(failedReport.incompleteChecks.some(c => c.id === 't0_clippy_failed'), true);

    // Timeout kills the entire Cargo/descendant process tree BEFORE releasing the slot or returning,
    // even when BOTH the direct child and its grandchild ignore SIGTERM and keep stderr open.
    const childPidFile = path.join(root, 'child.pid');
    const grandchildPidFile = path.join(root, 'grandchild.pid');
    const fakeCargoScript = path.join(root, 'fake-cargo.mjs');
    writeFileSync(
      fakeCargoScript,
      [
        'import { spawn } from "node:child_process";',
        'import { writeFileSync } from "node:fs";',
        'process.on("SIGTERM", () => {});',
        `writeFileSync(${JSON.stringify(childPidFile)}, String(process.pid));`,
        `const gc = spawn(process.execPath, ["-e", "process.on('SIGTERM', () => {}); setTimeout(() => {}, 30000)"], { stdio: ["ignore", "ignore", "inherit"] });`,
        `writeFileSync(${JSON.stringify(grandchildPidFile)}, String(gc.pid));`,
        'setTimeout(() => {}, 30000);',
      ].join('\n'),
    );
    const timedOutReport = auditRepository(root, {
      skipScripts: true,
      measureT0: true,
      t0RunnerOptions: {
        coldOverride: false,
        slotScript,
        timeoutMs: 600,
        cargoCmd: process.execPath,
        cargoArgs: [fakeCargoScript],
      },
    });
    assert.equal(timedOutReport.t0.timedOut, true);
    assert.equal(timedOutReport.t0.ok, false);
    const cPid = Number(readFileSync(childPidFile, 'utf8').trim());
    const gcPid = Number(readFileSync(grandchildPidFile, 'utf8').trim());
    assert.ok(Number.isInteger(cPid) && cPid > 0 && Number.isInteger(gcPid) && gcPid > 0);
    assert.throws(() => process.kill(cPid, 0), /ESRCH/, 'SIGTERM-ignoring child process must be dead before measureT0Clippy returns');
    assert.throws(() => process.kill(gcPid, 0), /ESRCH/, 'grandchild process must be dead before measureT0Clippy returns');
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('GitHub partial failures and label warnings are surfaced in both JSON and Markdown reports', () => {
  if (process.platform === 'win32') return;
  const root = makeHealthyFixture();
  try {
    const partialGh = path.join(root, 'partial-gh.sh');
    writeFileSync(
      partialGh,
      [
        '#!/bin/sh',
        'if [ "$1" = "run" ]; then',
        '  echo \'[{"databaseId":1,"conclusion":"success","createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-01T00:12:00Z"}]\'',
        '  exit 0',
        'fi',
        'echo "gh pr list auth error" >&2',
        'exit 1',
      ].join('\n'),
    );
    chmodSync(partialGh, 0o755);

    const partial = auditRepository(root, {
      skipScripts: true,
      withGitHub: true,
      ghOptions: { ghCmd: partialGh },
    });
    assert.equal(partial.github.available, false);
    assert.equal(partial.github.runsAvailable, true);
    assert.equal(partial.github.prsAvailable, false);
    assert.ok(partial.incompleteChecks.some(c => c.id === 'github_merged_prs_unavailable'));
    const partialMd = renderMarkdownReport(partial);
    assert.match(partialMd, /ci\.yml median duration: 12 min/);
    assert.match(partialMd, /\[INCOMPLETE\] github_merged_prs_unavailable/);

    const warnGh = path.join(root, 'warn-gh.sh');
    writeFileSync(
      warnGh,
      [
        '#!/bin/sh',
        'if [ "$1" = "run" ]; then',
        '  echo \'[{"databaseId":1,"conclusion":"success","createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-01T00:10:00Z"}]\'',
        'else',
        '  echo \'[{"number":1,"title":"a","createdAt":"2026-12-01T00:00:00Z","mergedAt":"2026-12-01T00:20:00Z","labels":[{"name":"ci:full"}]},{"number":2,"title":"b","createdAt":"2026-12-01T00:00:00Z","mergedAt":"2026-12-01T00:20:00Z","labels":[{"name":"ci:full"}]},{"number":3,"title":"c","createdAt":"2026-12-01T00:00:00Z","mergedAt":"2026-12-01T00:20:00Z","labels":[{"name":"ci:full"}]}]\'',
        'fi',
      ].join('\n'),
    );
    chmodSync(warnGh, 0o755);

    const warned = auditRepository(root, {
      skipScripts: true,
      withGitHub: true,
      ghOptions: { ghCmd: warnGh },
    });
    assert.equal(warned.github.available, true);
    assert.equal(warned.github.warnings.length, 1);
    const warnedMd = renderMarkdownReport(warned);
    assert.match(warnedMd, /\[GITHUB WARNING\].*ci:full/);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('Copilot review rounds per merged PR are counted, watched above 3 and triggered above 5', () => {
  if (process.platform === 'win32') return;
  const root = makeHealthyFixture();
  try {
    const review = login => `{"author":{"login":"${login}"},"state":"COMMENTED"}`;
    const audit = (name, roundsByPr) => {
      const gh = path.join(root, `${name}-gh.sh`);
      const prs = Object.keys(roundsByPr)
        .map(n => `{"number":${n},"title":"t","createdAt":"2026-12-01T00:00:00Z","mergedAt":"2026-12-01T00:20:00Z","labels":[]}`);
      writeFileSync(
        gh,
        [
          '#!/bin/sh',
          'if [ "$1" = "run" ]; then echo "[]"; exit 0; fi',
          `if [ "$2" = "list" ]; then echo '[${prs.join(',')}]'; exit 0; fi`,
          'case "$3" in',
          ...Object.entries(roundsByPr).map(([n, rounds]) => rounds === null
            ? `  ${n}) echo "gh pr view failed" >&2; exit 1 ;;`
            : `  ${n}) echo '{"reviews":[${[...Array(rounds).fill(review('copilot-pull-request-reviewer')), review('author'), review('author')].join(',')}]}' ;;`),
          'esac',
        ].join('\n'),
      );
      chmodSync(gh, 0o755);
      return auditRepository(root, { skipScripts: true, withGitHub: true, ghOptions: { ghCmd: gh } });
    };

    const healthy = audit('healthy', { 1: 1, 2: 3, 3: 0, 4: 2 });
    assert.deepEqual(healthy.github.recentPrs.map(pr => pr.reviewRounds), [1, 3, 0, 2]);
    assert.deepEqual(healthy.github.prReviewRounds, { reviewedPrs: 3, median: 2, max: 3 });
    assert.ok(![...healthy.triggers, ...healthy.watches].some(item => item.id.startsWith('pr_review_rounds')));
    assert.match(renderMarkdownReport(healthy), /Copilot review rounds per merged PR: median 2, max 3 \(3 reviewed PRs\)/);

    const watched = audit('watched', { 1: 4, 2: 4, 3: 25 });
    assert.deepEqual(watched.watches.filter(w => w.id === 'pr_review_rounds_watch').map(w => [w.value, w.threshold]), [[4, THRESHOLDS.prReviewRoundsWatch]]);
    assert.ok(!watched.triggers.some(t => t.id === 'pr_review_rounds_exceeded'));

    const fired = audit('fired', { 1: 6, 2: 13, 3: 25 });
    assert.deepEqual(fired.triggers.filter(t => t.id === 'pr_review_rounds_exceeded').map(t => [t.value, t.threshold]), [[13, THRESHOLDS.prReviewRoundsTrigger]]);
    assert.ok(!fired.watches.some(w => w.id === 'pr_review_rounds_watch'));
    assert.match(renderMarkdownReport(fired), /\[TRIGGER\] pr_review_rounds_exceeded: \.github\/copilot-instructions\.md \(13 > 5\)/);

    const unreviewed = audit('unreviewed', { 1: 0, 2: 0 });
    assert.equal(unreviewed.github.prReviewRounds, null);

    const failed = audit('failed', { 1: 2, 2: null });
    assert.equal(failed.github.prReviewRounds, null);
    assert.equal(failed.github.available, true);
    assert.ok(failed.incompleteChecks.some(c => c.id === 'github_pr_reviews_unavailable'));
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('CLI rejects unknown flags and succeeds in --json mode on the live repository', () => {
  const bad = spawnSync(process.execPath, [scriptPath, '--invalid-flag'], { encoding: 'utf8', timeout: 15_000 });
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /Usage: audit-velocity\.mjs/);

  const ok = spawnSync(process.execPath, [scriptPath, '--root', repository, '--skip-scripts', '--json'], {
    encoding: 'utf8',
    timeout: 30_000,
  });
  assert.ifError(ok.error);
  assert.equal(ok.status, 0, ok.stderr);
  const parsed = JSON.parse(ok.stdout);
  assert.deepEqual(parsed.violations, []);
  assert.equal(parsed.scale.autotestsDisabled, true);
  // `scripts/repo-kb/tickets.mjs` reads no other shape of ID.
  for (const id of Object.values(parsed.tickets.nextIds)) assert.match(id, /^[A-Z]{1,2}[0-9]{2}$/);
});
