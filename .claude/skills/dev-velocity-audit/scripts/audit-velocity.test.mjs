import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import * as path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { auditRepository, THRESHOLDS } from './audit-velocity.mjs';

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
  writeFileSync(path.join(root, 'src', 'kg', 'effects.rs'), '// delegates to builtin_facts\n');
  writeFileSync(path.join(root, 'src', 'pure_rules.rs'), '// delegates to builtin_facts\n');
  writeFileSync(path.join(root, 'crates', 'sub', 'src', 'lib.rs'), 'pub fn sub() {}\n');
  writeFileSync(path.join(root, 'std', 'tensor', '01-base.part'), 'def id :: i64 -> i64 = \\x -> x\n');
  // Assembled Tensor.tz exceeds tzLinesTrigger, but should be ignored because std/tensor/*.part exists.
  writeFileSync(path.join(root, 'std', 'Tensor.tz'), 'def x :: i64 = 1\n'.repeat(THRESHOLDS.tzLinesTrigger + 100));
  writeFileSync(path.join(root, 'docs', 'language', '01-intro.md'), '# Intro\n');
  writeFileSync(path.join(root, 'docs', 'language.md'), 'x'.repeat(THRESHOLDS.docBytesTrigger + 1024));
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

test('threshold triggers and preventive violations are deterministically detected', () => {
  const root = makeHealthyFixture();
  try {
    writeFileSync(
      path.join(root, 'Cargo.toml'),
      '[package]\nname = "demo"\nversion = "0.1.0"\n\n[[test]]\nname = "suite_core"\npath = "tests/suite_core.rs"\n',
    );
    writeFileSync(path.join(root, 'src', 'huge.rs'), '// line\n'.repeat(THRESHOLDS.rsLinesTrigger + 5));
    writeFileSync(path.join(root, 'std', 'Huge.tz'), '// line\n'.repeat(THRESHOLDS.tzLinesTrigger + 5));
    writeFileSync(path.join(root, 'tests', 'orphan.rs'), '#[test]\nfn pin() { assert_eq!(SOURCES.len(), 84); }\n');
    writeFileSync(path.join(root, 'src', 'pure_rules.rs'), '// standalone table without delegation\n');

    const report = auditRepository(root, { skipScripts: true });
    const triggerIds = report.triggers.map(t => t.id).sort();
    const violationIds = report.violations.map(v => v.id).sort();

    assert.deepEqual(triggerIds, ['rs_file_lines_exceeded', 'tz_file_lines_exceeded']);
    assert.deepEqual(violationIds, [
      'autotests_not_disabled',
      'duplicate_builtin_fact_table',
      'hardcoded_collection_count_pin',
      'unregistered_integration_test',
    ]);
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
});
