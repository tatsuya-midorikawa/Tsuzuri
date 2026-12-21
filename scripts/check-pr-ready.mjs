// The local gate before a pull request (G50): reads the files that the branch changes against `--base`
// (default `origin/main`; committed, staged, unstaged and untracked), selects the static checks that those
// files call for, runs them all and exits 1 when any of them fails. It does not run the Rust tests or the
// end-to-end suites: those are T1 and T2 of AGENTS.md ("Verification").
//
// usage: node scripts/check-pr-ready.mjs [--base REF] [--list]
//   --list  print the selected checks without running them

import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const USAGE = 'usage: node scripts/check-pr-ready.mjs [--base REF] [--list]';
const node = (...args) => ({ command: process.execPath, args });
const slot = (...args) => node('scripts/slot.mjs', '--', ...args);
// On Windows `npm` is a batch file, which only a shell can start.
const npm = (...args) => ({ command: 'npm', args, cwd: 'vsc', shell: process.platform === 'win32' });

/** A script and the suite that tests it: a change of either side runs the suite. */
const SCRIPT_SUITES = [
    [/^(?:scripts\/repo-kb(?:\.mjs$|\/)|scripts\/check-guide-lite\.mjs$|tests\/repo_kb\.mjs$|tests\/fixtures\/repo_kb\/)/, node('tests/repo_kb.mjs')],
    [/^(?:scripts\/check-links|tests\/check_links)\.mjs$/, node('tests/check_links.mjs')],
    [/^(?:scripts\/gen-docs\.mjs$|tests\/gen_docs\.mjs$|tests\/fixtures\/gen-docs\/)/, node('tests/gen_docs.mjs')],
    [/^(?:scripts\/check-cli-docs|tests\/check_cli_docs)\.mjs$/, node('tests/check_cli_docs.mjs')],
    [/^(?:scripts|tests)\/slot\.mjs$/, node('tests/slot.mjs')],
    [/^(?:scripts\/build-pgo|tests\/build_pgo)\.mjs$/, node('tests/build_pgo.mjs')],
    [/^(?:scripts\/check-pr-ready|tests\/check_pr_ready)\.mjs$/, node('tests/check_pr_ready.mjs')],
    [/^\.(?:claude|agents|github)\/skills\/dev-velocity-audit\//, node('--test', '.claude/skills/dev-velocity-audit/scripts/audit-velocity.test.mjs')],
    [/^\.(?:claude|agents|github)\/skills\/vscode-publish\//, node('--test', '.claude/skills/vscode-publish/scripts/verify-release.test.mjs')],
];

/** The areas of the repository that `files` (paths relative to the root, `/`-separated) touch. */
export function areas(files) {
    const any = pattern => files.some(file => pattern.test(file));
    return {
        rust: any(/^(?:src|crates|tests|benches)\/.*\.rs$|(?:^|\/)Cargo\.toml$|^Cargo\.lock$|^build\.rs$/),
        runtime: any(/^src\/runtime\//),
        // `std/Tensor.tz` is assembled from `std/tensor/*.part` by the generator.
        tensor: any(/^std\/|^scripts\/gen-tensor-operators\.mjs$/),
        // What the generated blocks and the drift checks of `docs.yml` read (`Cargo.toml` holds the version they compare).
        docs: any(/^(?:docs|std|src|crates|benchmarks)\/|^README\.md$|^Cargo\.|^scripts\/(?:gen-docs|check-cli-docs)\.mjs$/),
        // The unit tests of `vsc/` also compare its keyword and module lists with these two files.
        vsc: any(/^vsc\/|^src\/lexer\.rs$|^crates\/tsuzuri-stdlib\/src\/lib\.rs$/),
        platforms: any(/^(?:\.github\/workflows|scripts\/toolchain|vsc\/scripts)\/|^vsc\/package\.json$|^tests\/(?:platforms|features)\.mjs$/),
    };
}

/**
 * The checks for a change, in the order they run. `files` are the changed paths that exist, `removed` the paths
 * the change deletes or renames away. `compiler` is a prebuilt `tsuzuri` to use in place of building the dev binary.
 */
export function selectChecks({ files, removed = [], compiler = null }) {
    const touched = areas([...files, ...removed]);
    const checks = [
        { name: 'repo-kb build', ...node('scripts/repo-kb.mjs', 'build') },
        { name: 'repo-kb warnings', manifest: 'target/repo-kb/manifest.json' },
        { name: 'repo-kb verify', ...node('scripts/repo-kb.mjs', 'verify') },
        { name: 'GUIDE-LITE references', ...node('scripts/check-guide-lite.mjs') },
    ];
    // Links into `docs/benchmarks.md` (the check of `docs.yml`) and into every Markdown file that the change edits,
    // moves or deletes: a link to a moved ticket or to a renamed heading is reported here.
    const pages = [...new Set(['docs/benchmarks.md', ...[...files, ...removed].filter(file => file.endsWith('.md'))])];
    checks.push({ name: 'links', ...node('scripts/check-links.mjs', ...pages.flatMap(page => ['--into', page])) });
    if (touched.rust) {
        checks.push({ name: 'cargo fmt', command: 'cargo', args: ['fmt', '--all', '--', '--check'] });
        checks.push({ name: 'cargo clippy', ...slot('cargo', 'clippy', '--locked', '--workspace', '--all-targets', '--', '-D', 'warnings') });
    }
    if (touched.runtime) checks.push({ name: 'runtime includes', command: 'sh', args: ['scripts/check-runtime-includes.sh'] });
    if (touched.tensor) checks.push({ name: 'tensor operators', ...node('scripts/gen-tensor-operators.mjs', '--check') });
    if (touched.docs) {
        // The generated blocks come from the compiler: build the dev binary so that a stale one is never read.
        if (!compiler) checks.push({ name: 'dev binary', ...slot('cargo', 'build', '--locked') });
        const env = { TSUZURI_BIN: compiler ?? resolve(root, 'target/debug', process.platform === 'win32' ? 'tsuzuri.exe' : 'tsuzuri') };
        checks.push({ name: 'generated docs', ...node('scripts/gen-docs.mjs', '--check'), env });
        checks.push({ name: 'CLI docs', ...node('scripts/check-cli-docs.mjs'), env });
    }
    if (touched.vsc) {
        for (const script of ['check-types', 'lint', 'test:unit']) checks.push({ name: `vsc ${script}`, ...npm('run', script) });
    }
    if (touched.platforms) checks.push({ name: 'platform contracts', ...node('tests/platforms.mjs') });
    for (const [pattern, suite] of SCRIPT_SUITES) {
        if ([...files, ...removed].some(file => pattern.test(file))) checks.push({ name: suite.args.at(-1), ...suite });
    }
    return checks;
}

/** The warnings that `repo-kb build` recorded, or the reason the manifest cannot be read. */
export function manifestWarnings(path) {
    try {
        const { warnings } = JSON.parse(readFileSync(path, 'utf8'));
        return Array.isArray(warnings) ? warnings.map(String) : [`${path}: no warnings array`];
    } catch (error) {
        return [`${path}: ${error.message}`];
    }
}

/** The paths that the branch changes against `base`: `files` exist, `removed` do not. */
export function changedFiles(base, cwd = root) {
    const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, stdio: ['ignore', 'pipe', 'pipe'] });
    const names = new Set(git('ls-files', '--others', '--exclude-standard', '-z').split('\0').filter(Boolean));
    for (const range of [[`${base}...HEAD`], ['HEAD']]) {
        // `--no-renames` lists a moved file as a deleted path and an added path.
        for (const name of git('diff', '--name-only', '--no-renames', '-z', ...range).split('\0')) if (name) names.add(name);
    }
    const all = [...names].sort();
    return { files: all.filter(file => existsSync(resolve(cwd, file))), removed: all.filter(file => !existsSync(resolve(cwd, file))) };
}

function execute(check) {
    if (check.manifest) {
        const warnings = manifestWarnings(resolve(root, check.manifest));
        return { ok: warnings.length === 0, output: warnings.join('\n') };
    }
    if (check.cwd === 'vsc' && !existsSync(resolve(root, 'vsc/node_modules'))) {
        return { ok: false, output: 'vsc/node_modules is missing: run `npm ci` in vsc/' };
    }
    const result = spawnSync(check.command, check.args, {
        cwd: resolve(root, check.cwd ?? '.'), env: { ...process.env, ...check.env }, shell: check.shell ?? false,
        encoding: 'utf8', maxBuffer: 256 * 1024 * 1024,
    });
    const output = `${result.stdout ?? ''}${result.stderr ?? ''}${result.error ? `${result.error.message}\n` : ''}`;
    return { ok: result.status === 0, output };
}

const shown = check => check.manifest ? `no warnings in ${check.manifest}`
    : `${check.cwd ? `(cd ${check.cwd}) ` : ''}${[check.command === process.execPath ? 'node' : check.command, ...check.args].join(' ')}`;

export function main(argv, { run = execute, changes = changedFiles, log = console.log } = {}) {
    let base = 'origin/main';
    let list = false;
    for (let index = 0; index < argv.length; index += 1) {
        if (argv[index] === '--base' && index + 1 < argv.length) base = argv[++index];
        else if (argv[index] === '--list') list = true;
        else {
            console.error(`check-pr-ready: unknown option '${argv[index]}'\n${USAGE}`);
            return 2;
        }
    }
    let changed;
    try {
        changed = changes(base);
    } catch (error) {
        console.error(`check-pr-ready: cannot read the changes against '${base}': ${String(error.stderr || error.message).trim().split('\n')[0]}`);
        return 2;
    }
    const checks = selectChecks({ ...changed, compiler: process.env.TSUZURI_BIN || null });
    log(`check-pr-ready: ${changed.files.length + changed.removed.length} changed files against ${base}, ${checks.length} checks`);
    if (list) {
        for (const check of checks) log(`${check.name}: ${shown(check)}`);
        return 0;
    }
    const failed = [];
    for (const check of checks) {
        const started = Date.now();
        const { ok, output } = run(check);
        log(`${ok ? 'ok  ' : 'FAIL'} ${check.name} (${((Date.now() - started) / 1000).toFixed(1)} s): ${shown(check)}`);
        if (ok) continue;
        failed.push(check.name);
        const lines = output.trimEnd().split('\n');
        log(lines.slice(-40).map(line => `     ${line}`).join('\n'));
    }
    log(failed.length ? `check-pr-ready: ${failed.length} of ${checks.length} checks failed: ${failed.join(', ')}` : `check-pr-ready: ${checks.length} checks passed`);
    return failed.length ? 1 : 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) process.exitCode = main(process.argv.slice(2));
