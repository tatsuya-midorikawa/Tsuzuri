// G50: the local gate before a pull request (`scripts/check-pr-ready.mjs`): which checks a change selects,
// the warnings of the repo-kb manifest, the changed files of a git tree, and the exit codes.
//
// usage: node tests/check_pr_ready.mjs

import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { areas, changedFiles, main, manifestWarnings, selectChecks } from '../scripts/check-pr-ready.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const scratch = mkdtempSync(join(tmpdir(), 'tsuzuri-check-pr-ready-'));
const test = (name, check) => {
    check();
    console.log(`check-pr-ready: ${name} passed`);
};
const names = selection => selectChecks(selection).map(check => check.name);
const ALWAYS = ['repo-kb build', 'repo-kb warnings', 'repo-kb verify', 'GUIDE-LITE references', 'links'];

try {
    test('a ticket-only change runs the knowledge base and link checks', () => {
        const selection = { files: ['_features/README.md', '_features/_completed/G50-x.md'], removed: ['_features/G50-x.md'] };
        assert.deepEqual(names(selection), ALWAYS);
        const links = selectChecks(selection).find(check => check.name === 'links');
        assert.deepEqual(links.args.slice(1), ['--into', 'docs/benchmarks.md', '--into', '_features/README.md',
            '--into', '_features/_completed/G50-x.md', '--into', '_features/G50-x.md']);
    });
    test('a documentation change builds the dev binary for the generated blocks', () => {
        assert.deepEqual(names({ files: ['docs/language.md'] }), [...ALWAYS, 'dev binary', 'generated docs', 'CLI docs']);
        const prebuilt = selectChecks({ files: ['README.md'], compiler: '/opt/tsuzuri' });
        assert.deepEqual(prebuilt.map(check => check.name), [...ALWAYS, 'generated docs', 'CLI docs']);
        assert.equal(prebuilt.at(-1).env.TSUZURI_BIN, '/opt/tsuzuri');
    });
    test('a compiler change runs the Rust lints and the documentation drift checks', () => {
        assert.deepEqual(names({ files: ['src/check.rs'] }),
            [...ALWAYS, 'cargo fmt', 'cargo clippy', 'dev binary', 'generated docs', 'CLI docs']);
        assert.ok(names({ files: ['src/runtime/tzroutine.c'] }).includes('runtime includes'));
        assert.ok(!names({ files: ['src/runtime/tzroutine.c'] }).includes('cargo clippy'));
        assert.ok(names({ files: ['std/Tensor.tz'] }).includes('tensor operators'));
        assert.deepEqual(names({ files: ['scripts/gen-tensor-operators.mjs'] }), [...ALWAYS, 'tensor operators']);
        assert.deepEqual(names({ files: ['crates/tsuzuri-fast-backend/Cargo.toml'] }),
            [...ALWAYS, 'cargo fmt', 'cargo clippy', 'dev binary', 'generated docs', 'CLI docs']);
        assert.deepEqual(names({ files: ['Cargo.toml'] }), [...ALWAYS, 'cargo fmt', 'cargo clippy', 'dev binary', 'generated docs', 'CLI docs']);
        assert.ok(names({ files: ['tests/suite_core.rs'] }).includes('cargo fmt'));
        assert.ok(!names({ files: ['tests/features.mjs'] }).includes('cargo fmt'));
        assert.ok(names({ files: ['tests/features.mjs'] }).includes('platform contracts'));
    });
    test('an extension change runs the extension checks and the platform contracts where they apply', () => {
        assert.deepEqual(names({ files: ['vsc/src/testing.ts'] }), [...ALWAYS, 'vsc check-types', 'vsc lint', 'vsc test:unit']);
        assert.ok(names({ files: ['vsc/scripts/toolchain.mjs'] }).includes('platform contracts'));
        assert.ok(names({ files: ['crates/tsuzuri-stdlib/src/lib.rs'] }).includes('vsc test:unit'));
        assert.ok(names({ files: ['src/lexer.rs'] }).includes('vsc test:unit'));
        assert.ok(!names({ files: ['src/check.rs'] }).includes('vsc test:unit'));
        assert.deepEqual(names({ files: ['.github/workflows/ci.yml'] }), [...ALWAYS, 'platform contracts']);
        assert.equal(selectChecks({ files: ['vsc/package.json'] }).find(check => check.name === 'vsc lint').cwd, 'vsc');
    });
    test('a script change runs the suite of that script', () => {
        assert.deepEqual(names({ files: ['scripts/repo-kb/brief.mjs'] }), [...ALWAYS, 'tests/repo_kb.mjs']);
        assert.deepEqual(names({ files: ['tests/check_pr_ready.mjs'] }), [...ALWAYS, 'tests/check_pr_ready.mjs']);
        assert.ok(names({ files: [], removed: ['scripts/check-links.mjs'] }).includes('tests/check_links.mjs'));
        assert.ok(names({ files: ['scripts/gen-docs.mjs'] }).includes('tests/gen_docs.mjs'));
        assert.ok(names({ files: ['tests/fixtures/gen-docs/std.md'] }).includes('tests/gen_docs.mjs'));
        assert.ok(names({ files: ['scripts/check-cli-docs.mjs'] }).includes('tests/check_cli_docs.mjs'));
        assert.deepEqual(names({ files: ['scripts/slot.mjs'] }), [...ALWAYS, 'tests/slot.mjs']);
        assert.deepEqual(names({ files: ['scripts/build-pgo.mjs'] }), [...ALWAYS, 'tests/build_pgo.mjs']);
        assert.ok(names({ files: ['.claude/skills/dev-velocity-audit/SKILL.md'] })
            .includes('.claude/skills/dev-velocity-audit/scripts/audit-velocity.test.mjs'));
        assert.ok(names({ files: ['.claude/skills/vscode-publish/SKILL.md'] })
            .includes('.claude/skills/vscode-publish/scripts/verify-release.test.mjs'));
        assert.ok(names({ files: ['.agents/skills/vscode-publish/SKILL.md'] })
            .includes('.claude/skills/vscode-publish/scripts/verify-release.test.mjs'));
        assert.ok(names({ files: ['.github/skills/vscode-publish/SKILL.md'] })
            .includes('.claude/skills/vscode-publish/scripts/verify-release.test.mjs'));
    });
    test('areas are independent of each other', () => {
        assert.deepEqual(areas(['AGENTS.md', '.github/copilot-instructions.md']),
            { rust: false, runtime: false, tensor: false, docs: false, vsc: false, platforms: false });
        assert.deepEqual(areas(['Cargo.lock']), { rust: true, runtime: false, tensor: false, docs: true, vsc: false, platforms: false });
    });
    test('manifest warnings fail the gate, and so does an unreadable manifest', () => {
        const manifest = join(scratch, 'manifest.json');
        writeFileSync(manifest, JSON.stringify({ warnings: [] }));
        assert.deepEqual(manifestWarnings(manifest), []);
        writeFileSync(manifest, JSON.stringify({ warnings: ['dep_unknown G50: X99'] }));
        assert.deepEqual(manifestWarnings(manifest), ['dep_unknown G50: X99']);
        writeFileSync(manifest, '{}');
        assert.equal(manifestWarnings(manifest).length, 1);
        assert.match(manifestWarnings(join(scratch, 'absent.json'))[0], /absent\.json/);
    });
    test('changed files cover commits, the index, the work tree and untracked files', () => {
        const repo = join(scratch, 'repo');
        mkdirSync(join(repo, 'docs'), { recursive: true });
        // The fixture commits must not depend on the signing settings of the machine.
        const git = (...args) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.invalid', '-c', 'commit.gpgsign=false', ...args], { cwd: repo, encoding: 'utf8' });
        git('init', '--quiet', '--initial-branch', 'main');
        for (const file of ['a.md', 'b.md', 'c.md', 'docs/d.md']) writeFileSync(join(repo, file), `${file}\n`);
        git('add', '.');
        git('commit', '--quiet', '-m', 'base');
        git('checkout', '--quiet', '-b', 'work');
        writeFileSync(join(repo, 'a.md'), 'committed\n');
        git('commit', '--quiet', '-am', 'change');
        writeFileSync(join(repo, 'b.md'), 'staged\n');
        git('add', 'b.md');
        renameSync(join(repo, 'docs/d.md'), join(repo, 'docs/e.md'));
        rmSync(join(repo, 'c.md'));
        assert.deepEqual(changedFiles('main', repo), { files: ['a.md', 'b.md', 'docs/e.md'], removed: ['c.md', 'docs/d.md'] });
        assert.throws(() => changedFiles('no-such-ref', repo));
    });
    test('the gate fails when one check fails and names it', () => {
        const lines = [];
        const options = {
            changes: () => ({ files: ['_features/README.md'], removed: [] }),
            run: check => (check.name === 'links' ? { ok: false, output: 'a.md: missing file b.md\n' } : { ok: true, output: '' }),
            log: line => lines.push(line),
        };
        assert.equal(main([], options), 1);
        assert.match(lines.join('\n'), /^FAIL links \(/m);
        assert.match(lines.join('\n'), /^ {5}a\.md: missing file b\.md$/m);
        assert.equal(lines.at(-1), 'check-pr-ready: 1 of 5 checks failed: links');
        lines.length = 0;
        assert.equal(main(['--base', 'main'], { ...options, run: () => ({ ok: true, output: '' }) }), 0);
        assert.equal(lines.at(0), 'check-pr-ready: 1 changed files against main, 5 checks');
        assert.equal(lines.at(-1), 'check-pr-ready: 5 checks passed');
    });
    test('--list prints the commands without running them, and an unknown flag is an error', () => {
        const script = join(root, 'scripts/check-pr-ready.mjs');
        const listed = spawnSync(process.execPath, [script, '--list', '--base', 'HEAD'], { cwd: root, encoding: 'utf8' });
        assert.equal(listed.status, 0, listed.stderr);
        assert.match(listed.stdout, /^repo-kb build: node scripts\/repo-kb\.mjs build$/m);
        assert.match(listed.stdout, /^repo-kb warnings: no warnings in target\/repo-kb\/manifest\.json$/m);
        const unknown = spawnSync(process.execPath, [script, '--x'], { cwd: root, encoding: 'utf8' });
        assert.equal(unknown.status, 2);
        assert.match(unknown.stderr, /^check-pr-ready: unknown option '--x'/);
        const missing = spawnSync(process.execPath, [script, '--base', 'no-such-ref'], { cwd: root, encoding: 'utf8' });
        assert.equal(missing.status, 2);
        assert.match(missing.stderr, /^check-pr-ready: cannot read the changes against 'no-such-ref'/);
    });
} finally {
    rmSync(scratch, { recursive: true, force: true });
}
