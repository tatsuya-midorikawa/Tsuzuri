import assert from 'node:assert/strict';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { spawn, spawnSync } from 'node:child_process';
import { setTimeout as delay } from 'node:timers/promises';
import { dirname, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { parseMarkdown, splitRow } from '../scripts/repo-kb/markdown.mjs';
import { cp, inputText, MAX_INPUT_BYTES, slug } from '../scripts/repo-kb/text.mjs';
import { expandCell, inputFiles, listFiles } from '../scripts/repo-kb/repo.mjs';
import { scanRust, diagSites, kindRegistry, publicItems } from '../scripts/repo-kb/rust.mjs';
import { classify, filterPhase, parseDeps, parseFilesCell, parseTicket, roleHeading } from '../scripts/repo-kb/tickets.mjs';
import { mentions, parseDecisions } from '../scripts/repo-kb/decisions.mjs';
import { parseModuleTables } from '../scripts/repo-kb/modules.mjs';
import { indexTests } from '../scripts/repo-kb/tests-index.mjs';
import { indexDocs } from '../scripts/repo-kb/docs-index.mjs';
import { build, collect, isFresh, loadKb } from '../scripts/repo-kb/build.mjs';
import { ticketText, decisionText, filesText, diagText, searchText, sectionText } from '../scripts/repo-kb/query.mjs';
import { brief, cut, CURRENT_CAPS, STAGES } from '../scripts/repo-kb/brief.mjs';
import { ciLabelsForFiles, ciLabelsForTicket, fetchOpenPrs, isMacosTicket, isWindowsTicket, pathsOverlap, planTrain, trainText } from '../scripts/repo-kb/train.mjs';
import { checkGuideLite } from '../scripts/check-guide-lite.mjs';
import { checkNodeVersion } from '../scripts/repo-kb.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const mini = resolve(root, 'tests/fixtures/repo_kb/mini');
const tests = [];
function test(name, run) { tests.push({ name, run }); }

test('markdown_headings_ignore_fenced_lines', () => {
    const md = parseMarkdown('# A\n```\n## not\n```\n~~~\n### also\n~~~\n## B');
    assert.deepEqual(md.headings.map(h => [h.title, h.level, h.line, h.end]), [['A', 1, 1, 8], ['B', 2, 8, 8]]);
    assert.equal(cp('a😀'), 2);
});
test('markdown_table_splits_on_unescaped_pipes_outside_code', () => {
    assert.deepEqual(splitRow('| a \\| b | `x|y` | c |'), ['a | b', '`x|y`', 'c']);
});
test('slug_matches_check_docs', () => {
    const seen = new Map();
    assert.deepEqual(['ムーブ後の使用エラー（E1012）', 'Phase 1: 差分', 'X', 'X'].map(s => slug(s, seen)),
        ['ムーブ後の使用エラーe1012', 'phase-1-差分', 'x', 'x-1']);
    for (const file of ['docs/language.md', 'docs/architecture.md', 'docs/stability.md']) {
        const path = resolve(root, file);
        for (const newline of ['\n', '\r\n']) {
            const source = readFileSync(path, 'utf8').replace(/\r\n/g, '\n').replace(/\n/g, newline);
            const duplicates = new Map();
            const expected = [];
            for (const line of source.replace(/\r\n/g, '\n').replace(/^```[^\n]*\n[\s\S]*?^```\s*$/gm, '').split('\n')) {
                const m = /^#{1,6} (.+)$/.exec(line);
                if (!m) continue;
                const base = m[1].toLowerCase().replace(/[^\p{L}\p{M}\p{N}\s_-]/gu, '').replace(/ /g, '-');
                const n = duplicates.get(base) ?? 0;
                expected.push(n ? `${base}-${n}` : base);
                duplicates.set(base, n + 1);
            }
            const actualSeen = new Map();
            assert.deepEqual(parseMarkdown(source).headings.map(h => slug(h.title, actualSeen)), expected);
        }
    }
});
test('list_files_falls_back_to_walk', () => {
    const files = listFiles(mini);
    assert.ok(files.includes('README.md'));
    assert.ok(!files.some(p => p.startsWith('target/') || p.startsWith('.git/')));
    assert.deepEqual(files, [...files].sort());
});

const rust = () => readFileSync(resolve(mini, 'src/check.rs'), 'utf8');
test('rust_scan_masks_comments_strings_and_chars', () => {
    const { code } = scanRust(rust());
    assert.equal(code.length, rust().length);
    assert.ok(!/E1001|E1002|fn fake/.test(code));
});
test('rust_scan_handles_raw_strings_and_lifetimes', () => {
    const { code, literals } = scanRust('let a = r##"x"#y"##; let b: &\'a str = "";');
    assert.deepEqual(literals.map(l => l.value), ['x"#y', '']);
    assert.ok(code.includes("'a"));
});
test('rust_diag_sites_skip_cfg_test_modules', () => {
    const sites = diagSites(rust());
    assert.equal(sites.find(s => s.code === 'E1999').test, true);
    assert.equal(sites.filter(s => !s.test).length, 6);
});
test('rust_diag_sites_name_impl_and_fn', () => {
    assert.deepEqual(diagSites(rust()).filter(s => !s.test).map(s => [s.code, s.line, s.function]),
        [['E1004', 4, null], ['E1005', 15, 'Checker::value_expression'], ['E1012', 16, 'Checker::value_expression'],
            ['W1006', 26, 'Rule::check'], ['W1006', 31, 'warn_copy'], ['E1013', 45, 'after_tests']]);
    assert.equal(diagSites('fn error(x: impl Into<String>) { diag("E0002"); }')[0].function, 'error');
});
test('rust_public_items_list_signature_lines', () => {
    assert.deepEqual(publicItems(rust()).map(s => s.line), [8, 13, 24, 30, 44]);
});
test('public_symbol_names_skip_declaration_modifiers', () => {
    const text = 'pub const fn unix() {}\npub static mut SHARED: i32 = 0;\npub unsafe extern "C" fn external() {}\npub async unsafe fn promised() {}\npub union Payload { value: i32 }\n';
    assert.deepEqual(publicItems(text).map(s => s.name), ['unix', 'SHARED', 'external', 'promised', 'Payload']);
});

const context = () => {
    const files = listFiles(mini);
    return { root: mini, files, fileSet: new Set(files), ticketIds: new Set(['A01', 'B02', 'C03', 'PB04', 'PX05']),
        decisionIds: new Set(['D-01', 'D-02', 'D-03']), warnings: [] };
};
const ticket = path => parseTicket(context(), `_features/${path}`, path.includes('_completed/'));
test('ticket_classification_by_file_name', () => {
    assert.deepEqual(['README.md', 'GUIDE.md', 'GUIDE-LITE.md', 'A01-alpha.md', 'A01-appendix.md', 'A01-appendix-more.md', 'notes.md'].map(classify),
        [null, null, null, { kind: 'ticket', id: 'A01' }, { kind: 'appendix', id: 'A01' }, { kind: 'appendix', id: 'A01' }, { kind: 'skip' }]);
});
test('ticket_meta_table_both_separator_forms', () => {
    assert.equal(ticket('A01-alpha.md').priority, 'P1');
    assert.equal(ticket('_completed/B02-beta.md').priority, 'P2');
    assert.match(readFileSync(resolve(root, '_features/_completed/G22-diagnostic-v2.md'), 'utf8'), /\| 優先度 \| P0（/);
});
test('ticket_meta_table_without_blank_line_after_title', () => {
    assert.equal(ticket('_completed/B02-beta.md').files[0].path, 'src/check.rs');
    assert.equal(ticket('_completed/C03-gamma.md').id, 'C03');
});
test('ticket_size_and_state_with_notes', () => {
    assert.deepEqual([ticket('A01-alpha.md').size, ticket('_completed/B02-beta.md').size, ticket('_completed/C03-gamma.md').size], ['M', 'XL', 'L']);
    assert.equal(ticket('_completed/C03-gamma.md').state_cell, 'done');
    assert.ok(ticket('A01-alpha.md').size_note.startsWith('全体 M'));
});
test('ticket_state_conflict_is_reported_and_location_wins', () => {
    const ctx = context();
    const t = parseTicket(ctx, '_features/_completed/B02-beta.md', true);
    assert.equal(t.state, 'done');
    assert.equal(t.state_cell, 'todo');
    assert.match(ctx.warnings[0], /^state_conflict B02:/);
});
test('ticket_in_progress_and_blocked_states', () => scratch(async dir => {
    cpSync(mini, dir, { recursive: true });
    const path = '_features/A01-alpha.md';
    const source = readFileSync(resolve(dir, path), 'utf8');
    for (const state of ['doing', 'blocked']) {
        writeFileSync(resolve(dir, path), source.replace('| 状態 | todo |', `| 状態 | ${state}（詳細） |`));
        const ctx = { ...context(), root: dir };
        const t = parseTicket(ctx, path, false);
        assert.equal(t.state, state);
        assert.equal(t.state_cell, state);
        assert.ok(!ctx.warnings.some(w => w === 'ticket_field_invalid A01: state'));
    }
}));
test('ticket_rejected_state_belongs_under_completed', () => scratch(async dir => {
    cpSync(mini, dir, { recursive: true });
    const closed = '_features/_completed/C03-gamma.md';
    writeFileSync(resolve(dir, closed), readFileSync(resolve(dir, closed), 'utf8').replace('| 状態 | done（Phase 1・2） |', '| 状態 | rejected（詳細） |'));
    const open = '_features/A01-alpha.md';
    writeFileSync(resolve(dir, open), readFileSync(resolve(dir, open), 'utf8').replace('| 状態 | todo |', '| 状態 | rejected（詳細） |'));
    const ctx = { ...context(), root: dir };
    const rejected = parseTicket(ctx, closed, true);
    assert.equal(rejected.state, 'rejected');
    assert.equal(rejected.state_cell, 'rejected');
    assert.deepEqual(ctx.warnings, []);
    assert.equal(parseTicket(ctx, open, false).state, 'rejected');
    assert.deepEqual(ctx.warnings, ["state_conflict A01: cell 'rejected', but the file is not under _completed/"]);
}));
test('deps_table_forms', () => {
    const known = new Set(['A01', 'A03', 'E01', 'E02', 'B01', 'G02', 'A15', 'G19', 'A17', 'G22', 'G23', 'F02', 'E05']);
    for (const [s, expected] of [
        ['–', []], ['なし', []], ['E02, B01', [['E02', false], ['B01', false]]],
        ['(A01)', [['A01', true]]],
        ['G02, 弱依存 A03, 弱依存 E01（`W1002` の非公開判定）', [['G02', false], ['A03', true], ['E01', true]]],
        ['F02, E05, B01（`Gpu.request` が `Result` を返すため）', [['F02', false], ['E05', false], ['B01', false]]],
        ['A15（done）、G19（done。edition）、(A17)。A19 は別件', [['A15', false], ['G19', false], ['A17', true]]],
        ['G22 の Phase 1（…）。… 弱い依存: [G23](G23.md)（…）', [['G22', false], ['G23', true]]],
    ]) assert.deepEqual(parseDeps(s, known).map(d => [d.id, d.weak]), expected, s);
});
test('files_cell_forms', () => {
    const ctx = context();
    assert.deepEqual(parseFilesCell('`src/check.rs` `src/new.rs` `src/*.rs` `tests/fixtures/` `Checker::name`', ctx),
        [{ path: 'src/check.rs', exists: true }, { path: 'src/new.rs', exists: false }, { path: 'src/control.rs', exists: true },
            { path: 'src/diagnostic_kinds.rs', exists: true }, { path: 'src/lib.rs', exists: true }, { path: 'src/ownership.rs', exists: true },
            { path: 'src/recursion.rs', exists: true }, { path: 'tests/fixtures/', exists: true }]);
    assert.deepEqual(parseFilesCell('`src/{check,lib}.rs`', ctx).map(f => f.path), ['src/check.rs', 'src/lib.rs']);
});
test('files_cell_accepts_any_extension', () => {
    const base = context();
    const files = [...base.files, '.gitignore'];
    const ctx = { ...base, files, fileSet: new Set(files) };
    const cell = '`benchmarks/results.html` `std/tensor/01-types-and-views.part` `tests/objc_blocks_host.m` `guide/AGENTS.md.tmpl` `src/runtime/tsuzuri.natvis` `benchmarks/apps/reference.zig` `.gitignore` `check.rs` `Array.fold` `Checker::name` `src/check.rs:12`';
    assert.deepEqual(parseFilesCell(cell, ctx), [
        { path: 'benchmarks/results.html', exists: false },
        { path: 'std/tensor/01-types-and-views.part', exists: false },
        { path: 'tests/objc_blocks_host.m', exists: false },
        { path: 'guide/AGENTS.md.tmpl', exists: false },
        { path: 'src/runtime/tsuzuri.natvis', exists: false },
        { path: 'benchmarks/apps/reference.zig', exists: false },
        { path: '.gitignore', exists: true },
    ]);
});
test('every_tracked_path_can_be_named_in_a_files_cell', () => {
    const files = listFiles(root);
    const ctx = { files, fileSet: new Set(files) };
    const named = files.filter(p => /^[A-Za-z0-9_./-]+$/.test(p)
        && (!p.includes('/') || /\.[A-Za-z0-9]+$/.test(p.slice(p.lastIndexOf('/') + 1))));
    assert.ok(named.length > 0);
    for (const p of named) {
        assert.deepEqual(expandCell(p, ctx), [{ path: p, exists: true }], p);
    }
});
test('ticket_sections_roles_and_aliases', () => {
    assert.equal(roleHeading(parseMarkdown('## 確定した仕様\nbody'), 'spec').title, '確定した仕様');
    assert.equal(roleHeading(parseMarkdown('## 確定した仕様\nbody'), 'quick'), undefined);
});
test('ticket_sections_bug_ticket_aliases', () => {
    const bug = parseMarkdown('## 観測\na\n## 結果を消す・出さない判定（`vsc/src/workflow.ts`）\nb\n## 仮説（どれも確かめていない）\nc\n## 進め方\nd');
    assert.deepEqual(['current', 'spec', 'design', 'steps'].map(role => roleHeading(bug, role).title),
        ['観測', '結果を消す・出さない判定（`vsc/src/workflow.ts`）', '仮説（どれも確かめていない）', '進め方']);
    for (const [role, titles] of [['current', ['原因', '背景', '現象']], ['spec', ['現行の判定']],
        ['design', ['解決方針', '直し方', '修正方針', '推定される原因（確かめていない）']], ['steps', ['調査と修正の手順']]]) {
        for (const title of titles) assert.equal(roleHeading(parseMarkdown(`## ${title}\nbody`), role).title, title);
    }
    const both = parseMarkdown('## 観測\na\n## 仮説\nb\n## 進め方\nc\n## 現状（HEAD で確認）\nd\n## 設計\ne\n## 実装手順\nf');
    assert.deepEqual(['current', 'design', 'steps'].map(role => roleHeading(both, role).title), ['現状（HEAD で確認）', '設計', '実装手順']);
    assert.equal(roleHeading(parseMarkdown('## 概要\n### 観測\nbody'), 'current'), undefined);
});
test('ticket_headings_index_has_levels_lines_chars', () => {
    const t = ticket('A01-alpha.md');
    assert.deepEqual(t.headings[0], { level: 2, title: '実装者向け早見', line: 13, end: 14, chars: 24 });
    assert.ok(t.headings.every(h => h.level === 2 || h.level === 3));
});
test('mentions_filter_unknown_ids', () => {
    assert.deepEqual(mentions('A01 A64 D-01〜D-03 E1012 `src/check.rs` `src/missing.rs`', context()),
        { tickets: ['A01'], decisions: ['D-01', 'D-02', 'D-03'], diags: ['E1012'], files: ['src/check.rs'] });
});

test('decisions_parse_and_ranges', () => {
    const ds = parseDecisions(readFileSync(resolve(mini, '_features/GUIDE.md'), 'utf8'));
    assert.deepEqual(ds.map(d => d.id), ['D-01', 'D-02', 'D-03']);
    assert.ok(ds[1].text.includes('| rule | one |'));
});
test('decisions_skip_fenced_headings', () => {
    assert.ok(!parseDecisions(readFileSync(resolve(mini, '_features/GUIDE.md'), 'utf8')).some(d => d.id === 'D-99'));
});
test('module_tables_resolve_relative_names_and_globs', () => {
    const rows = parseModuleTables('docs/architecture.md', readFileSync(resolve(mini, 'docs/architecture.md'), 'utf8'), context());
    assert.deepEqual(rows[1].files.map(f => f.path), ['src/control.rs', 'src/recursion.rs']);
    assert.deepEqual(rows[2].files.map(f => f.path), ['src/runtime/string.ll', 'src/runtime/heap-native.ll', 'src/runtime/heap-wasm.ll', 'src/runtime/utf8string.ll']);
    assert.deepEqual(rows[3].dirs, ['std/']);
    assert.deepEqual(rows[3].missing, ['src/missing.rs']);
});
test('tests_index_rust_mjs_and_suites', () => {
    const rows = indexTests(context());
    assert.equal(rows.find(t => t.name === 'alpha').count, 2);
    assert.ok(rows.find(t => t.name === 'run').compiler_arg);
    assert.equal(rows.find(t => t.name === 'helper').command, '');
    assert.equal(rows.find(t => t.name === 'storage').fixture, 'tests/fixtures/storage/Storage.tz');
});
test('docs_index_headings_and_anchors', () => {
    const row = indexDocs(context()).find(d => d.path.endsWith('ownership/rules.md'));
    assert.deepEqual(row.headings.map(h => h.anchor), ['x', 'x-1']);
});
test('diagnostics_index_merges_sites_docs_and_mentions', () => {
    const row = collect(mini).diagnostics.find(d => d.code === 'E1012');
    assert.equal(row.site_count, 3);
    assert.equal(row.meaning, 'ムーブ後の使用');
    assert.ok(row.tickets.includes('A01'));
    assert.ok(row.decisions.includes('D-02'));
});
test('kind_registry_reads_rows_outside_comments_and_tests', () => {
    assert.deepEqual(kindRegistry(readFileSync(resolve(mini, 'src/diagnostic_kinds.rs'), 'utf8')), [
        { variant: 'UseAfterMove', id: 'use_after_move', code: 'E1012' },
        { variant: 'AssignToImmutablePlace', id: 'assign_to_immutable_place', code: 'E1012' },
        { variant: 'BorrowConflict', id: 'borrow_conflict', code: 'E1014' }]);
});
test('kind_sites_name_functions_and_skip_comments', () => {
    const variants = new Map([['UseAfterMove', { id: 'use_after_move', code: 'E1012' }],
        ['AssignToImmutablePlace', { id: 'assign_to_immutable_place', code: 'E1012' }]]);
    assert.deepEqual(diagSites(readFileSync(resolve(mini, 'src/ownership.rs'), 'utf8'), variants).map(s => [s.code, s.kind, s.line, s.function, s.test]),
        [['E1012', 'use_after_move', 5, 'read_place', false], ['E1012', 'assign_to_immutable_place', 9, 'write_place', false],
            ['E1012', 'use_after_move', 20, 'reports', true]]);
});
test('diagnostics_follow_the_kind_registry', () => {
    const kb = collect(mini);
    const row = kb.diagnostics.find(d => d.code === 'E1012');
    assert.deepEqual(Object.keys(row), ['code', 'meaning', 'site_count', 'sites', 'pages', 'tickets', 'decisions', 'kinds']);
    assert.equal(row.meaning, 'ムーブ後の使用');
    assert.deepEqual(row.kinds, ['assign_to_immutable_place', 'use_after_move']);
    assert.deepEqual(row.sites, [
        { path: 'src/check.rs', function: 'Checker::value_expression', line: 16, kind: '' },
        { path: 'src/ownership.rs', function: 'read_place', line: 5, kind: 'use_after_move' },
        { path: 'src/ownership.rs', function: 'write_place', line: 9, kind: 'assign_to_immutable_place' }]);
    const registered = kb.diagnostics.find(d => d.code === 'E1014');
    assert.deepEqual([registered.meaning, registered.kinds, registered.site_count], ['', ['borrow_conflict'], 0]);
    assert.ok(!kb.diagnostics.some(d => d.code === 'E1015'));
    assert.deepEqual(['E1001', 'E1002', 'E1003', 'E1004'].map(code => kb.diagnostics.find(d => d.code === code)?.meaning),
        ['名前と型', '名前と型', '名前と型', '']);
});
test('diag_and_search_accept_kind_ids', () => scratch(dir => {
    const kb = fixtureKb();
    const text = diagText(kb, 'E1012');
    assert.equal(diagText(kb, 'use_after_move'), text);
    assert.match(text, /^E1012 ムーブ後の使用\nkinds: assign_to_immutable_place use_after_move\nsites \(3\):\n/);
    assert.match(text, /\n  src\/ownership\.rs:read_place L5 use_after_move\n/);
    assert.match(diagText(kb, 'E1014'), /^E1014 \(no row in compiler\/diagnostics\.md\)\nkinds: borrow_conflict\nsites \(0\):\n/);
    assert.equal(diagText(kb, 'commented_out'), null);
    assert.match(searchText(kb, ['borrow_conflict']), /^diagnostic\tE1014\tborrow_conflict$/m);
    const json = cli('diag', 'assign_to_immutable_place', '--json', '--root', mini, '--out', dir);
    assert.equal(json.status, 0, json.stderr);
    assert.equal(JSON.parse(json.stdout).code, 'E1012');
}));
test('guide_lite_check_accepts_registered_kinds', () => scratch(dir => {
    cpSync(mini, dir, { recursive: true });
    writeFileSync(resolve(dir, '_features/GUIDE-LITE.md'), '# Guide\n`E1014` `assign_to_immutable_place` `commented_out_kind`\n');
    assert.deepEqual(checkGuideLite({ root: dir }, collect(dir)).failures,
        ['FAIL symbol commented_out_kind — no fn, mjs mention or diagnostic kind (line 2)']);
}));

async function scratch(run) {
    const base = resolve(root, 'target/scratch');
    mkdirSync(base, { recursive: true });
    const dir = mkdtempSync(resolve(base, 'repo-kb-test-'));
    try { return await run(dir); } finally { rmSync(dir, { recursive: true, force: true }); }
}
const cli = (...args) => spawnSync(process.execPath, [resolve(root, 'scripts/repo-kb.mjs'), ...args], { encoding: 'utf8' });
test('build_writes_files_in_fixed_key_order', () => scratch(async dir => {
    await build(mini, dir);
    assert.equal(readdirSync(dir).length, 8);
    const row = JSON.parse(readFileSync(resolve(dir, 'tickets.jsonl'), 'utf8').split('\n')[0]);
    assert.deepEqual(Object.keys(row), ['id', 'title', 'path', 'completed', 'priority', 'size', 'size_note', 'state', 'state_cell', 'state_raw',
        'deps', 'deps_raw', 'followers_raw', 'files', 'refs', 'appendices', 'chars', 'headings']);
}));
test('build_is_byte_identical_twice', () => scratch(async dir => {
    await build(mini, dir);
    const files = readdirSync(dir);
    const before = files.map(f => readFileSync(resolve(dir, f), 'utf8'));
    await build(mini, dir);
    assert.deepEqual(files.map(f => readFileSync(resolve(dir, f), 'utf8')), before);
}));
test('build_refuses_foreign_directory', () => scratch(async dir => {
    writeFileSync(resolve(dir, 'x.txt'), 'precious');
    await assert.rejects(build(mini, dir), /not a repo-kb directory/);
    assert.equal(cli('build', '--root', mini, '--out', dir).status, 3);
    assert.equal(readFileSync(resolve(dir, 'x.txt'), 'utf8'), 'precious');
}));
test('verify_detects_stale_input', () => scratch(async dir => {
    cpSync(mini, resolve(dir, 'repo'), { recursive: true });
    const input = resolve(dir, 'repo');
    const out = resolve(dir, 'out');
    await build(input, out);
    assert.ok(await isFresh(input, out));
    writeFileSync(resolve(input, 'README.md'), '# Changed\n');
    assert.equal(await isFresh(input, out), false);
    const result = cli('verify', '--root', input, '--out', out);
    assert.equal(result.status, 1);
    assert.match(result.stdout, /stale/);
}));
let realKb;
function real() { return realKb ??= collect(root); }
test('build_real_repo_invariants', () => {
    const kb = real();
    assert.ok(kb.tickets.length >= 125);
    assert.ok(kb.decisions.length >= 58);
    assert.equal(new Set(kb.tickets.map(t => t.id)).size, kb.tickets.length);
    assert.ok(kb.manifest.warnings.every(w => w.startsWith('state_conflict ')), kb.manifest.warnings.join('\n'));
    for (const t of kb.tickets) for (const d of t.deps) assert.ok(kb.tickets.some(other => other.id === d.id));
    const readme = readFileSync(resolve(root, '_features/README.md'), 'utf8');
    for (const m of readme.matchAll(/^\s*([A-Z]{1,2}\d{2})\s*(-->|-\.->)\s*([A-Z]{1,2}\d{2})/gm)) {
        assert.ok(kb.tickets.find(t => t.id === m[3])?.deps.some(d => d.id === m[1] && d.weak === (m[2] === '-.->')), m[0]);
    }
    assert.ok(kb.tests.filter(t => t.kind === 'suite').every(t => t.fixture_exists));
    const suites = kb.tests.filter(t => t.kind === 'suite').map(t => t.name);
    assert.deepEqual(suites, [...suites].sort());
    assert.ok(kb.modules.every(m => !m.missing.length));
});
test('real_diagnostics_match_the_kind_catalog', () => {
    const kb = real();
    // The generated block is `tsuzuri explain --catalog` as a table; gen-docs --check keeps it equal to the registry.
    const page = readFileSync(resolve(root, 'docs/language.md'), 'utf8').replace(/\r\n/g, '\n');
    const block = /^<!-- generated:diagnostic-kinds -->\n([\s\S]*?)^<!-- \/generated:diagnostic-kinds -->$/m.exec(page)[1];
    const catalog = new Map([...block.matchAll(/^\| `([EW][0-9]{4})` \| (.+) \|$/gm)].map(m => [m[1], { row: m[2], kinds: [...m[2].matchAll(/`([a-z0-9_]+)`/g)].map(k => k[1]) }]));
    assert.ok(catalog.size >= 60, `${catalog.size} codes in the catalog`);
    assert.deepEqual(kb.diagnostics.filter(d => d.kinds.length).map(d => d.code), [...catalog.keys()].sort());
    for (const [code, { row, kinds }] of catalog) {
        const d = kb.diagnostics.find(d => d.code === code);
        assert.deepEqual(d.kinds, kinds, code);
        assert.notEqual(d.meaning, row, `${code}: the kind list is not a meaning`);
        assert.ok(d.meaning && !d.meaning.includes('<!--'), `${code}: the reference table gives every registered code a meaning`);
    }
    assert.ok(!kb.diagnostics.some(d => d.sites.some(s => s.path === 'src/diagnostic_kinds.rs')));
    const e1012 = kb.diagnostics.find(d => d.code === 'E1012');
    assert.match(e1012.meaning, /所有権 move 後の不正な再利用/);
    assert.ok(e1012.sites.some(s => s.path === 'src/ownership.rs' && s.kind === 'use_after_move' && s.function), JSON.stringify(e1012.sites.slice(0, 5)));
    const kindSites = kb.diagnostics.flatMap(d => d.sites.filter(s => s.kind));
    assert.ok(kindSites.length >= 500, `${kindSites.length} kind sites`);
    assert.ok(kindSites.every(s => s.function !== null), 'every kind site is inside a function');
});

const fixtureKb = () => collect(mini);
test('ticket_lookup_text_format', () => {
    const text = ticketText(fixtureKb(), 'A01');
    assert.match(text, /^A01 A01: Alpha feature\npath: _features\/A01-alpha.md\nstate: todo/);
    assert.match(text, /depends: B02 done; C03 done \(weak\)/);
    assert.match(text, /headings:\n  2 実装者向け早見 L13-L14 \(24 chars\)/);
});
test('decision_lookup_by_number_forms', () => {
    const kb = fixtureKb();
    for (const id of ['D-02', 'd-02', '2', '02']) assert.equal(decisionText(kb, id), decisionText(kb, 'D-02'));
    assert.equal(decisionText(kb, 'D-99'), null);
});
test('files_lookup_matches_cell_and_mentions', () => {
    const kb = fixtureKb();
    assert.match(filesText(kb, 'src/check.rs'), /A01 \(_features\/A01-alpha.md\) cell/);
    assert.match(filesText(kb, 'src/'), /D-02 mention/);
});
test('diag_lookup_lists_sites_and_mentions', () => {
    assert.match(diagText(fixtureKb(), 'E1012'), /src\/check.rs:Checker::value_expression L16/);
    assert.equal(diagText(fixtureKb(), 'E9999'), null);
});
test('search_matches_all_words_case_insensitive', () => {
    assert.match(searchText(fixtureKb(), ['ALPHA', 'feature']), /^ticket\tA01\t/);
    assert.equal(searchText(fixtureKb(), ['zzz']), '(no matches)');
});
test('section_command_prints_exact_section', () => {
    const kb = fixtureKb();
    const ctx = context();
    assert.match(sectionText(ctx, kb, 'A01', 'spec'), /^=== SECTION A01 仕様 /);
    assert.match(sectionText(ctx, kb, 'A01', '設計'), /設計の本文。$/);
    assert.equal(sectionText(ctx, kb, 'A01', 'nope'), null);
});
test('phase_filter_sticky_in_steps', () => {
    const text = sectionText(context(), fixtureKb(), 'A01', 'steps', 1);
    assert.match(text, /前文。/);
    assert.match(text, /Phase 1 に属す。/);
    assert.ok(!text.includes('**手順 2: 仕上げ。**'));
    assert.match(text, /\[Phase 2 omitted:/);
});
test('phase_filter_non_sticky_in_spec', () => {
    const text = sectionText(context(), fixtureKb(), 'A01', 'spec', 2);
    assert.ok(!text.includes('Phase 1 の仕様。'));
    assert.match(text, /Phase 2 の仕様。/);
    assert.match(text, /どの Phase にも要る。/);
    assert.equal(filterPhase('## Spec\nplain', 1), '## Spec\nplain');
});

const pack = (ctx, kb, id, opts = {}) => brief(ctx, kb, id, { phase: 1, maxChars: 24000, lite: true, with: [], ...opts });
test('brief_contains_required_parts_in_order', () => {
    const text = pack(context(), fixtureKb(), 'A01');
    let previous = -1;
    for (const title of ['REPO-KB BRIEF', 'HOW TO USE THIS PACK', 'CONTENTS', 'TICKET A01 / quick', 'TICKET A01 / start',
        'TICKET A01 / spec', 'TICKET A01 / design', 'TICKET A01 / steps', 'TICKET A01 / tests', 'TICKET A01 / accept',
        'INTERFACES', 'TESTS AND COMMANDS', 'GUIDE-LITE', 'END']) {
        const index = text.indexOf(`=== ${title}`);
        assert.ok(index > previous, title);
        previous = index;
    }
});
test('brief_respects_max_chars_for_every_fixture_ticket', () => {
    const kb = fixtureKb();
    for (const t of kb.tickets) for (const maxChars of [16000, 24000, 60000]) {
        assert.ok(cp(pack(context(), kb, t.id, { maxChars })) <= maxChars);
    }
});
test('brief_truncation_stages_follow_the_table', () => {
    const ctx = context();
    ctx.texts = new Map([['_features/A01-alpha.md', '# A01: Alpha\n## 仕様\n' + 'long\n'.repeat(4000)]]);
    const kb = fixtureKb();
    assert.match(pack(ctx, kb, 'A01', { maxChars: 14000 }), /\[shortened:/);
    assert.ok(!pack(ctx, kb, 'A01', { maxChars: 60000 }).includes('[shortened:'));
    assert.equal(STAGES[2].spec, 9000);
    assert.equal(STAGES[5].quick, 2000);
    assert.equal(cut('a😀\nb', 2, 'section A01 spec').text.startsWith('a😀'), true);
});
const bugTicket = body => new Map([['_features/A01-alpha.md', `# A01: Alpha\n## 観測\n${body}## 推定される原因（確かめていない）\n原因の本文。\n`
    + '## 進め方\n手順の本文。\n## 受け入れ条件\n- [ ] 全部。\n']]);
test('brief_includes_bug_ticket_sections', () => {
    const ctx = context();
    ctx.texts = bugTicket('観測の本文。\n');
    const text = pack(ctx, fixtureKb(), 'A01');
    let previous = -1;
    for (const title of ['TICKET A01 / current: 観測 ', 'TICKET A01 / design: 推定される原因（確かめていない） ', 'TICKET A01 / steps: 進め方 ',
        'TICKET A01 / accept: 受け入れ条件 ']) {
        const index = text.indexOf(`=== ${title}`);
        assert.ok(index > previous, title);
        previous = index;
    }
    for (const body of ['観測の本文。', '原因の本文。', '手順の本文。']) assert.ok(text.includes(body), body);
    assert.match(sectionText(ctx, fixtureKb(), 'A01', 'current'), /^=== SECTION A01 観測 /);
    assert.equal(pack(ctx, fixtureKb(), 'A01', { with: ['current'] }), text);
});
test('brief_shortens_current_with_a_pointer', () => {
    const ctx = context();
    ctx.texts = bugTicket('long\n'.repeat(4000));
    const text = pack(ctx, fixtureKb(), 'A01', { maxChars: 16000 });
    assert.ok(cp(text) <= 16000);
    assert.match(text, /^current TICKET A01 \/ current: 観測 \d+\/20005 shortened$/m);
    assert.match(text, /\[shortened: \d+ of 20005 chars; rest: node scripts\/repo-kb\.mjs section A01 current --phase 1\]/);
    assert.ok(text.includes('原因の本文。') && text.includes('手順の本文。'));
});
test('brief_current_takes_only_the_room_the_other_parts_leave', () => {
    const kb = fixtureKb();
    const source = inputText(context(), '_features/A01-alpha.md').replace('## 仕様\n', '## 仕様\n' + 'long\n'.repeat(4000));
    const others = text => text.split('=== CONTENTS ===\n')[1].split('\n===')[0].split('\n').filter(line => !line.startsWith('current '));
    for (const maxChars of [16000, 18000, 24000, 60000]) {
        const without = context();
        without.texts = new Map([['_features/A01-alpha.md', source]]);
        const withCurrent = context();
        withCurrent.texts = new Map([['_features/A01-alpha.md', `${source}## 現状\nD-03 ${'now\n'.repeat(2000)}`]]);
        const text = pack(withCurrent, kb, 'A01', { maxChars, lite: false });
        assert.ok(cp(text) <= maxChars, String(maxChars));
        assert.deepEqual(others(text), others(pack(without, kb, 'A01', { maxChars, lite: false })), String(maxChars));
        assert.match(text, /^current TICKET A01 \/ current: 現状 \d+\/\d+ (?:full|shortened|omitted)$/m);
    }
    assert.deepEqual(CURRENT_CAPS, [...CURRENT_CAPS].sort((a, b) => b - a));
    assert.equal(CURRENT_CAPS.at(-1), 0);
    assert.ok(STAGES.every(stage => !('current' in stage)));
});
test('brief_no_lite_option', () => {
    const text = pack(context(), fixtureKb(), 'A01', { lite: false });
    assert.ok(!text.includes('=== GUIDE-LITE'));
    assert.ok(cp(text) < cp(pack(context(), fixtureKb(), 'A01')));
});
test('brief_is_deterministic', () => {
    const kb = fixtureKb();
    assert.equal(pack(context(), kb, 'A01'), pack(context(), kb, 'A01'));
});
test('brief_rejects_too_small_max_chars', () => {
    for (const n of ['15999', 'x']) assert.equal(cli('brief', 'A01', '--max-chars', n).status, 2);
});
test('brief_real_repo_all_tickets_default_and_16000', () => {
    const kb = real();
    const ctx = { root };
    for (const t of kb.tickets) for (const maxChars of [24000, 16000]) {
        const first = pack(ctx, kb, t.id, { maxChars });
        assert.ok(cp(first) <= maxChars, `${t.id} ${maxChars}`);
        assert.equal(first, pack(ctx, kb, t.id, { maxChars }));
    }
});

test('guide_lite_check_accepts_fixture', () => {
    const result = checkGuideLite(context(), fixtureKb(), '_features/GUIDE-LITE.md');
    assert.deepEqual(result.failures, []);
    assert.ok(result.checked >= 6);
});
test('guide_lite_check_reports_each_class', () => scratch(dir => {
    cpSync(mini, dir, { recursive: true });
    const content = [
        '`src/missing.rs` `missing.mjs` `missing/` `node scripts/missing.mjs` `E9999` D-99 §3.1',
        '[bad](missing.md) [bad anchor](GUIDE.md#missing)', '`Options::validate` `Checker::missing` `MISSING_CONST` `missing_test_name` X99',
    ].join('\n');
    writeFileSync(resolve(dir, '_features/GUIDE-LITE.md'), content);
    const ctx = { ...context(), root: dir };
    const result = checkGuideLite(ctx, fixtureKb(), '_features/GUIDE-LITE.md');
    for (const token of ['src/missing.rs', 'missing.mjs', 'missing/', 'scripts/missing.mjs', 'E9999', 'D-99', '3.1', 'missing.md', 'GUIDE.md#missing',
        'Options::validate', 'Checker::missing', 'MISSING_CONST', 'missing_test_name', 'X99']) {
        assert.ok(result.failures.some(f => f.includes(token)), `${token}: ${result.failures.join('\n')}`);
    }
    assert.ok(result.failures.every(f => /^FAIL .+ \(line [123]\)$/.test(f)), result.failures.join('\n'));
}));
test('guide_lite_planned_entry_fails_when_it_exists', () => {
    const ctx = context();
    ctx.files.push('guide/README.md');
    assert.ok(checkGuideLite(ctx, fixtureKb(), '_features/GUIDE-LITE.md', ['guide/']).failures.some(f => f.includes('now exists; remove it from PLANNED')));
});

test('cli_exit_codes', async () => {
    for (const args of [[], ['bad'], ['build', '--bad'], ['ticket'], ['section', 'A01'], ['build', 'extra']]) {
        assert.equal(cli(...args).status, 2, args.join(' '));
    }
    await scratch(dir => {
        assert.equal(cli('brief', 'NOPE', '--root', mini, '--out', dir).status, 1);
        assert.equal(cli('build', '--root', resolve(dir, 'missing')).status, 3);
    });
});
test('outputs_have_no_absolute_paths_or_timestamps', () => scratch(async dir => {
    const kb = await build(mini, dir);
    const text = readdirSync(dir).map(f => readFileSync(resolve(dir, f), 'utf8')).join('\n') + pack(context(), kb, 'A01');
    assert.ok(!text.includes(root));
    assert.ok(!text.includes(dir));
    assert.ok(!/20[0-9]{2}-[0-9]{2}-[0-9]{2}T/.test(text));
}));
test('node_version_gate', () => {
    assert.throws(() => checkNodeVersion('18.20.0'), /Node.js 20 or later is required/);
    checkNodeVersion('20.19.6');
    checkNodeVersion('24.0.0');
});

for (const missing of [false, true]) test(missing ? 'concurrent_queries_initialize_a_missing_cache' : 'concurrent_stale_queries_use_independent_temporary_paths', () => scratch(async dir => {
    cpSync(mini, resolve(dir, 'repo'), { recursive: true });
    const repo = resolve(dir, 'repo');
    const out = resolve(dir, 'out');
    if (!missing) {
        await build(repo, out);
        writeFileSync(resolve(repo, 'README.md'), '# Changed concurrently\n');
    }
    const query = () => new Promise((done, reject) => {
        const child = spawn(process.execPath, [resolve(root, 'scripts/repo-kb.mjs'), 'ticket', 'A01', '--root', repo, '--out', out], { stdio: ['ignore', 'pipe', 'pipe'] });
        let errors = '';
        child.stderr.on('data', chunk => { errors += chunk; });
        child.on('error', reject);
        child.on('exit', code => code === 0 ? done() : reject(new Error(errors)));
    });
    await Promise.all(Array.from({ length: 8 }, query));
    assert.equal(readdirSync(out).length, 8);
    assert.ok(await isFresh(repo, out));
}));
test('overlapping_builders_publish_complete_source_generations', () => scratch(async dir => {
    cpSync(mini, dir, { recursive: true });
    const out = resolve(dir, 'target/cache');
    await build(dir, out);
    const barriers = resolve(dir, 'target/barriers');
    mkdirSync(barriers, { recursive: true });
    const flag = name => resolve(barriers, name);
    const workers = [];
    const worker = role => {
        // A pauses before tickets, B after tickets: without locking their generations are spliced.
        const code = `
import fs from 'node:fs';
import { basename, join } from 'node:path';
import { syncBuiltinESMExports } from 'node:module';
const flag = name => join(${JSON.stringify(barriers)}, name);
const wait = name => {
    const deadline = Date.now() + 120000;
    while (!fs.existsSync(flag(name))) {
        if (Date.now() > deadline) throw new Error('barrier timed out: ' + name);
        Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 10);
    }
};
const rename = fs.renameSync;
fs.renameSync = (from, to) => {
    if (basename(to) !== 'tickets.jsonl') return rename(from, to);
    if (${JSON.stringify(role)} === 'a') {
        fs.writeFileSync(flag('a-ready'), '');
        wait('release-a');
        return rename(from, to);
    }
    const result = rename(from, to);
    fs.writeFileSync(flag('b-ready'), '');
    wait('release-b');
    return result;
};
const mkdir = fs.mkdirSync;
fs.mkdirSync = (path, ...args) => {
    if (${JSON.stringify(role)} === 'b' && String(path).endsWith('.repo-kb-lock')) fs.writeFileSync(flag('b-lock'), '');
    return mkdir(path, ...args);
};
syncBuiltinESMExports();
const { build } = await import(${JSON.stringify(pathToFileURL(resolve(root, 'scripts/repo-kb/build.mjs')).href)});
await build(${JSON.stringify(dir)}, ${JSON.stringify(out)});
`;
        const child = spawn(process.execPath, ['--input-type=module', '-e', code], { stdio: ['ignore', 'ignore', 'pipe'] });
        let errors = '';
        child.stderr.on('data', chunk => { errors += chunk; });
        const done = new Promise((accept, reject) => {
            child.on('error', reject);
            child.on('exit', status => status === 0 ? accept() : reject(new Error(errors || `worker exited ${status}`)));
        });
        done.catch(() => {});
        const item = { child, done };
        workers.push(item);
        return item;
    };
    const wait = async (predicate, active) => {
        const deadline = Date.now() + 120000;
        while (!predicate()) {
            assert.ok(Date.now() < deadline, 'worker barrier timed out');
            assert.ok(active.every(w => w.child.exitCode === null), 'worker exited before its barrier');
            await delay(10);
        }
    };
    try {
        const a = worker('a');
        await wait(() => existsSync(flag('a-ready')), [a]);
        assert.equal(existsSync(resolve(out, 'manifest.json')), false, 'interrupted publication must not leave a valid old manifest');
        const ticket = resolve(dir, '_features/A01-alpha.md');
        writeFileSync(ticket, readFileSync(ticket, 'utf8').replace('Alpha', 'Changed Alpha'));
        const b = worker('b');
        await wait(() => existsSync(flag('b-lock')) || existsSync(flag('b-ready')), [a, b]);
        writeFileSync(flag('release-a'), '');
        await a.done;
        await wait(() => existsSync(flag('b-ready')), [b]);
        writeFileSync(flag('release-b'), '');
        await b.done;
        assert.ok(await isFresh(dir, out));
        const cached = await loadKb(out);
        assert.equal(cached.tickets.find(t => t.id === 'A01').title, collect(dir).tickets.find(t => t.id === 'A01').title);
    } finally {
        for (const { child } of workers) if (child.exitCode === null) child.kill();
        await Promise.allSettled(workers.map(w => w.done));
    }
}));
test('cache_readers_wait_for_generation_publication', () => scratch(async dir => {
    const out = resolve(dir, 'cache');
    await build(mini, out);
    const lock = `${out}.repo-kb-lock`;
    mkdirSync(lock);
    let completed = false;
    const read = Promise.resolve(loadKb(out)).then(kb => { completed = true; return kb; });
    try {
        await Promise.resolve();
        assert.equal(completed, false);
    } finally {
        rmSync(lock, { recursive: true, force: true });
    }
    assert.ok((await read).tickets.some(t => t.id === 'A01'));
}));
test('in_tree_output_is_not_its_own_input', () => scratch(async dir => {
    cpSync(mini, dir, { recursive: true });
    const out = resolve(dir, 'kb-output');
    await build(dir, out);
    assert.ok(await isFresh(dir, out));
    assert.equal(cli('ticket', 'A01', '--root', dir, '--out', out, '--no-refresh').status, 0);
    assert.equal(spawnSync('git', ['init', '-q'], { cwd: dir }).status, 0);
    assert.ok(await isFresh(dir, out));
    await build(dir, out);
    assert.ok(await isFresh(dir, out));
}));
test('indexed_filter_runner_command_is_runnable', () => {
    const row = real().tests.find(t => t.path === 'tests/repo_kb.mjs');
    assert.equal(row.compiler_arg, false);
    assert.equal(row.command, 'node tests/repo_kb.mjs');
});
test('compiler_paths_are_detected_in_find_and_slice_runners', () => {
    for (const path of ['tests/compact_strings.mjs', 'tests/compact_strings_raw.mjs', 'tests/small_allocator.mjs']) {
        const row = real().tests.find(t => t.path === path);
        assert.equal(row.compiler_arg, true, path);
        assert.equal(row.command, `node ${path} target/debug/tsuzuri`);
    }
});
test('indexed_target_selector_runner_uses_valid_default', () => {
    const row = real().tests.find(t => t.path === 'tests/wasm_heap.mjs');
    assert.equal(row.compiler_arg, false);
    assert.equal(row.command, 'node tests/wasm_heap.mjs');
});
test('indexed_child_only_harness_is_not_a_standalone_command', () => {
    const row = real().tests.find(t => t.path === 'tests/os-wasi-host.mjs');
    assert.equal(row.helper, true);
    assert.equal(row.command, '');
});
test('manual_comparison_runner_does_not_advertise_missing_inputs', () => {
    const row = real().tests.find(t => t.path === 'tests/display_parse_exhaustive.mjs');
    assert.equal(row.helper, false);
    assert.equal(row.command, '');
});
test('oversized_suite_source_is_not_read_or_indexed', () => scratch(async dir => {
    cpSync(mini, dir, { recursive: true });
    const path = resolve(dir, 'tests/features.mjs');
    const source = readFileSync(path, 'utf8') + '\n//' + 'x'.repeat(8 * 1024 * 1024);
    writeFileSync(path, source);
    const out = resolve(dir, 'kb-output');
    const kb = await build(dir, out);
    assert.ok(kb.manifest.warnings.includes('file_too_large tests/features.mjs'));
    assert.ok(!kb.tests.some(t => t.path === 'tests/features.mjs'));
    writeFileSync(path, source.replace('storage', 'renamed'));
    assert.ok(await isFresh(dir, out));
}));
test('source_size_transitions_preserve_the_captured_content_hash', () => scratch(async dir => {
    cpSync(mini, dir, { recursive: true });
    const out = resolve(dir, 'target/cache');
    const readme = resolve(dir, 'README.md');
    const small = '# Captured README\n';
    const oversized = 'x'.repeat(MAX_INPUT_BYTES + 1);
    for (const [before, after] of [[small, oversized], [oversized, small]]) {
        writeFileSync(readme, before);
        const snapshot = await build(dir, out);
        const files = listFiles(dir);
        const texts = new Map(inputFiles(files).flatMap(path => {
            const text = inputText({ root: dir }, path);
            return text === null ? [] : [[path, text]];
        }));
        writeFileSync(readme, after);
        const indexed = collect(dir, { files, texts });
        writeFileSync(resolve(out, 'manifest.json'), JSON.stringify(indexed.manifest));
        assert.equal(await isFresh(dir, out), false, 'a later size transition must make the captured snapshot stale');
        assert.equal(indexed.manifest.input_sha256, snapshot.manifest.input_sha256);
        assert.deepEqual(indexed.docs, snapshot.docs);
    }
}));
test('required_guide_size_failure_is_not_silently_hidden', () => {
    const ctx = context();
    ctx.texts = new Map([['_features/GUIDE-LITE.md', 'x'.repeat(MAX_INPUT_BYTES + 1)]]);
    assert.throws(() => pack(ctx, fixtureKb(), 'A01'), /GUIDE-LITE.*8 MiB/);
    assert.throws(() => checkGuideLite(ctx, fixtureKb()), /GUIDE input.*8 MiB/);
    assert.ok(pack(ctx, fixtureKb(), 'A01', { lite: false }));
});
test('ticket_entry_points_skip_sources_that_exceed_admission', () => scratch(dir => {
    cpSync(mini, dir, { recursive: true });
    const kb = collect(dir);
    writeFileSync(resolve(dir, '_features/A01-alpha.md'), 'x'.repeat(MAX_INPUT_BYTES + 1));
    const ctx = { root: dir };
    for (const role of ['spec', 'commands', 'symbols']) assert.equal(sectionText(ctx, kb, 'A01', role), null);
    assert.equal(pack(ctx, kb, 'A01'), null);
}));
test('source_admission_enforces_utf8_byte_boundary_on_disk_and_cache', () => scratch(dir => {
    const boundary = '\u{10000}'.repeat(MAX_INPUT_BYTES / 4);
    const ctx = { root: dir, texts: new Map([['at', boundary], ['over', boundary + 'x']]) };
    assert.ok(inputText(ctx, 'at') === boundary);
    assert.equal(inputText(ctx, 'over'), null);
    const path = resolve(dir, 'source.rs');
    writeFileSync(path, boundary);
    assert.ok(inputText({ root: dir }, 'source.rs') === boundary);
    writeFileSync(path, boundary + 'x');
    assert.equal(inputText({ root: dir }, 'source.rs'), null);
}));
test('getter_backed_suite_cases_are_indexed', () => {
    for (const name of ['regex', 'unicode']) {
        const suite = real().tests.find(t => t.kind === 'suite' && t.name === name);
        assert.ok(suite);
        assert.equal(suite.cases, true, `${name} exposes cases through a getter`);
    }
});
test('wrapped_suite_and_returned_metadata_are_indexed', () => {
    const suite = real().tests.find(t => t.kind === 'suite' && t.name === 'list_chunks');
    assert.ok(suite);
    assert.equal(suite.cases, true);
    assert.equal(suite.traps, true);
    assert.equal(suite.inspect, true);
    assert.equal(suite.fixture, 'tests/fixtures/list_chunks');
    assert.equal(suite.command, 'node tests/features.mjs target/debug/tsuzuri list_chunks');
});
test('checker_skips_oversized_rust_and_javascript', () => scratch(async dir => {
    cpSync(mini, dir, { recursive: true });
    const padding = ' '.repeat(8 * 1024 * 1024);
    writeFileSync(resolve(dir, 'src/oversized.rs'), padding + '\npub const ONLY_OVERSIZED_CONSTANT: i32 = 1;\n');
    writeFileSync(resolve(dir, 'tests/oversized.mjs'), padding + '\nconst oversized_js_symbol_name = 1;\n');
    writeFileSync(resolve(dir, '_features/GUIDE-LITE.md'), '# Guide\n`ONLY_OVERSIZED_CONSTANT`\n`oversized_js_symbol_name`\n');
    const result = checkGuideLite({ root: dir }, collect(dir));
    assert.equal(result.failures.length, 2);
    assert.ok(result.failures.some(f => f.includes('ONLY_OVERSIZED_CONSTANT')));
    assert.ok(result.failures.some(f => f.includes('oversized_js_symbol_name')));
}));
test('symbol_queries_and_briefs_skip_oversized_sources', () => scratch(async dir => {
    cpSync(mini, dir, { recursive: true });
    writeFileSync(resolve(dir, 'src/check.rs'), ' '.repeat(8 * 1024 * 1024) + '\npub fn oversized_declaration() {}\n');
    const ctx = { root: dir };
    const kb = collect(dir);
    const recovered = sectionText(ctx, kb, 'A01', 'symbols');
    assert.ok(!recovered.includes('oversized_declaration'));
    assert.match(recovered, /PUBLIC SYMBOLS src\/lib\.rs/);
    const text = pack(ctx, kb, 'A01');
    assert.ok(!text.includes('oversized_declaration'));
    assert.match(text, /PUBLIC SYMBOLS src\/lib\.rs/);
}));
test('literal_h3_section_is_retrievable', () => {
    const text = sectionText(context(), fixtureKb(), 'A01', '停止条件');
    assert.match(text, /=== SECTION A01 停止条件/);
    assert.match(text, /E1012/);
});
test('literal_section_names_use_the_same_phase_filter_as_roles', () => {
    const kb = fixtureKb();
    for (const [role, title] of [['steps', '実装手順'], ['spec', '仕様']]) {
        assert.equal(sectionText(context(), kb, 'A01', title, 1), sectionText(context(), kb, 'A01', role, 1));
    }
});
test('interface_recovery_names_each_contributing_section', () => {
    const ctx = context();
    ctx.texts = new Map([
        ['_features/A01-alpha.md', '# A01: Alpha\n## 前提とする他チケットのインターフェース\n' + 'own\n'.repeat(5000)],
        ['_features/_completed/B02-beta.md', '# B02: Beta\n## 他チケットへの提供インターフェース\n' + 'provided\n'.repeat(5000)],
    ]);
    const text = pack(ctx, fixtureKb(), 'A01', { maxChars: 16000 });
    assert.match(text, /section A01 needs/);
    assert.match(text, /section B02 gives/);
});
test('cited_const_function_is_prioritized_beyond_the_first_ten_symbols', () => {
    const ctx = context();
    const original = readFileSync(resolve(mini, '_features/A01-alpha.md'), 'utf8');
    const code = Array.from({ length: 12 }, (_, i) => `pub fn early_${i}() {}`).join('\n') + '\npub const fn unix() {}\n';
    ctx.texts = new Map([['_features/A01-alpha.md', original + '\nPlatform::unix\n'], ['src/check.rs', code]]);
    const recovered = sectionText(ctx, fixtureKb(), 'A01', 'symbols');
    assert.match(recovered, /pub const fn unix/);
    assert.equal((recovered.match(/pub fn early_/g) ?? []).length, 9);
    assert.match(pack(ctx, fixtureKb(), 'A01'), /pub const fn unix/);
});
test('symbol_recovery_reads_every_contributing_source', () => {
    const ctx = context();
    const original = readFileSync(resolve(mini, '_features/A01-alpha.md'), 'utf8');
    ctx.texts = new Map([['_features/A01-alpha.md', original.replace('共通。D-01〜D-03。', 'long\n'.repeat(5000))]]);
    const text = pack(ctx, fixtureKb(), 'A01', { maxChars: 16000 });
    assert.match(text, /rest: node scripts\/repo-kb\.mjs section A01 symbols/);
    const recovered = sectionText(ctx, fixtureKb(), 'A01', 'symbols');
    assert.match(recovered, /PUBLIC SYMBOLS src\/check\.rs/);
    assert.match(recovered, /PUBLIC SYMBOLS src\/lib\.rs/);
    assert.match(recovered, /pub (?:fn|struct|enum)/);
});
test('command_recovery_returns_complete_generated_list', () => {
    const ctx = context();
    const kb = fixtureKb();
    const text = sectionText(ctx, kb, 'A01', 'commands');
    assert.match(text, /cargo test --locked --test alpha/);
    assert.match(text, /node tests\/features\.mjs target\/debug\/tsuzuri storage/);
});

test('train_partitions_disjoint_lanes_and_respects_exclusions_and_hotspots', () => {
    const mk = (id, opts = {}) => ({
        id,
        title: opts.title ?? `${id}: feature`,
        path: opts.path ?? `_features/${id}-item.md`,
        completed: opts.completed ?? false,
        state: opts.state ?? (opts.completed ? 'done' : 'todo'),
        priority: opts.priority ?? 'P1',
        size: opts.size ?? 'M',
        deps: opts.deps ?? [],
        files: (opts.files ?? []).map(path => ({ path, exists: true })),
        refs: { files: opts.refFiles ?? [] },
    });
    const kb = {
        tickets: [
            mk('D01', { completed: true, files: ['src/shared_done.rs'] }),
            mk('A01', { size: 'S', files: ['src/builtins.rs', 'docs/language.md', '_features/README.md'], deps: [{ id: 'A02', weak: true }] }),
            mk('A02', { size: 'M', files: ['src/builtins.rs', 'tests/arrays.rs'] }),
            mk('B01', { size: 'S', files: ['src/parser.rs', 'docs/language.md', 'tests/parser.rs'] }),
            mk('C01', { size: 'S', files: ['src/shared_done.rs', 'src/kg/index.rs'] }),
            mk('F16', { size: 'S', files: ['src/simd_lane.rs'] }),
            mk('W99', { size: 'S', files: ['src/w99.rs'] }),
            mk('E01', { size: 'S', files: ['src/runtime/net.c'] }),
            mk('M01', { size: 'S', files: ['src/objc.rs'] }),
            mk('G01', { size: 'S', title: 'G01: darwin-arm64 runner flake', files: ['tests/flake.rs'] }),
            mk('W01', { size: 'S', files: ['src/win_only.rs'] }),
            mk('G02', { size: 'S', title: 'G02: Windows MSVC ホストで bytes スイートが失敗する', files: ['tests/features.mjs'] }),
            mk('X01', { size: 'S', files: ['src/in_flight.rs'] }),
            mk('X02', { size: 'S', files: ['src/in_flight.rs', 'src/other.rs'] }),
            mk('Y01', { size: 'S', files: ['src/pr_locked.rs'] }),
            mk('Z01', { size: 'S', deps: [{ id: 'A01', weak: false }], files: ['src/unmet.rs'] }),
            mk('R01', { completed: true, state: 'rejected', files: ['src/rejected.rs'] }),
            mk('Z02', { size: 'S', deps: [{ id: 'R01', weak: false }], files: ['src/unmet_rejected.rs'] }),
        ],
        tests: [
            { kind: 'rust_test', path: 'tests/arrays.rs', command: 'cargo test --locked --test suite_stdlib arrays::' },
            { kind: 'rust_test', path: 'tests/parser.rs', command: 'cargo test --locked --test suite_frontend parser::' },
        ],
    };
    const plan = planTrain(kb, {
        limit: 5,
        lanes: 3,
        excludeIds: ['d01', 'x01'],
        noMacos: true,
        noWindows: true,
        openPrs: [
            { number: 10, title: 'feat: f16 cast work', headRefName: 'fix/f16-cast', files: [{ path: 'src/pr_locked.rs' }, { path: 'docs/language.md' }] },
            { number: 11, title: 'feat: wip', headRefName: 'feat/w99-branch', files: [] },
        ],
    });
    // A01, B01, C01, F16, A02 are P1 with empty ciLabels; lowercase f16 does NOT falsely exclude ticket F16, whereas feat/w99-branch excludes W99.
    assert.deepEqual(plan.selected.map(t => t.id), ['A01', 'B01', 'C01', 'F16', 'A02']);
    assert.deepEqual(plan.ciLabels, []);
    assert.equal(plan.lanes.length, 3);
    // A01 weakly depends on A02 and shares src/builtins.rs -> same lane, ordered A02 -> A01; docs/language.md does NOT merge B01 into that lane.
    const builtinLane = plan.lanes.find(l => l.ticketIds.includes('A01'));
    assert.deepEqual(builtinLane.ticketIds, ['A02', 'A01']);
    assert.deepEqual(builtinLane.suites, ['suite_stdlib']);
    assert.ok(plan.deferredHotspots.includes('docs/language.md'));
    assert.ok(plan.excluded.skipped.some(s => s.id === 'X02' && s.reason === 'file_conflict_with_excluded'));
    assert.ok(plan.excluded.skipped.some(s => s.id === 'Y01' && s.reason === 'file_conflict_with_excluded'));
    assert.ok(plan.excluded.skipped.some(s => s.id === 'Z01' && s.reason === 'unmet_deps:A01'));
    assert.ok(plan.excluded.skipped.some(s => s.id === 'Z02' && s.reason === 'unmet_deps:R01'));
    assert.ok(plan.excluded.skipped.some(s => s.id === 'W01' && s.reason === 'windows'));
    assert.ok(plan.excluded.skipped.some(s => s.id === 'G02' && s.reason === 'windows'));
    assert.equal(isMacosTicket(kb.tickets.find(t => t.id === 'M01')), true);
    assert.equal(isMacosTicket(kb.tickets.find(t => t.id === 'G01')), true);
    assert.equal(isWindowsTicket(kb.tickets.find(t => t.id === 'W01')), true);
    assert.equal(isWindowsTicket(kb.tickets.find(t => t.id === 'G02')), true);
    assert.equal(isWindowsTicket({ id: 'M12', path: '_features/M12-gpu-presentation-to-window.md', title: 'M12: window presentation' }), false);
    assert.deepEqual(ciLabelsForTicket(kb.tickets.find(t => t.id === 'G02'), ['tests/features.mjs']), ['ci:windows']);
    const withWin = planTrain(kb, { limit: 10, lanes: 3, noMacos: true, noWindows: false });
    assert.ok(withWin.selected.some(t => t.id === 'W01') && withWin.selected.some(t => t.id === 'G02'));
    assert.deepEqual(ciLabelsForFiles(['src/runtime/net.c', 'vsc/src/extension.ts']), ['ci:full']);

    // Real repository invariant: assigned lanes never overlap on any code file.
    const realPlan = planTrain(real(), { limit: 10, lanes: 3, noMacos: true });
    for (let i = 0; i < realPlan.lanes.length; i++) {
        for (let j = i + 1; j < realPlan.lanes.length; j++) {
            for (const fa of realPlan.lanes[i].codeFiles) {
                for (const fb of realPlan.lanes[j].codeFiles) {
                    assert.equal(pathsOverlap(fa, fb), false, `lane overlap between ${fa} and ${fb}`);
                }
            }
        }
    }
    assert.match(trainText(realPlan), /^=== TRAIN PLAN /);
});

test('train_shared_gates_glob_directories_and_paginated_prs', () => {
    // Shared cross-platform paths and bare/slash directories classify all required gates.
    for (const shared of ['scripts/toolchain/bundle.mjs', 'scripts/toolchain/', 'scripts/toolchain', 'src/runtime/net.c', 'src/runtime/', 'src/runtime', 'src/cache.rs']) {
        assert.deepEqual(ciLabelsForFiles([shared]), ['ci:full'], shared);
    }
    for (const vscPath of ['vsc/', 'vsc', 'vsc/src/extension.ts', '.github/workflows/vscode.yml']) {
        assert.deepEqual(ciLabelsForFiles([vscPath]), ['ci:vscode'], vscPath);
    }
    for (const targetPath of ['spec/', 'spec', 'scripts/conformance/', 'scripts/conformance', 'scripts/conformance.mjs', '.github/workflows/targets.yml']) {
        assert.deepEqual(ciLabelsForFiles([targetPath]), ['ci:targets'], targetPath);
    }
    for (const winPath of ['tests/windows.rs', 'tests/windows_launch.c', 'tests/windows-pe.mjs', 'tests/os_windows_reference.c', 'src/winres.rs', 'tests/bindgen_winmd.mjs']) {
        assert.deepEqual(ciLabelsForFiles([winPath]), ['ci:windows'], winPath);
    }
    assert.deepEqual(ciLabelsForFiles(['tests/tzroutine_runtime.c']), ['ci:targets']);
    const g68 = real().tickets.find(t => t.id === 'G68');
    if (g68) assert.ok(ciLabelsForTicket(g68, ['tests/tzroutine_runtime.c', 'tests/tzroutine_runtime.mjs']).includes('ci:targets'));
    const allPlatformPlan = planTrain(real(), { limit: 30, lanes: 3, noMacos: false });
    const plannedG68 = allPlatformPlan.selected.find(t => t.id === 'G68');
    if (plannedG68) assert.ok(plannedG68.ciLabels.includes('ci:targets'));
    assert.deepEqual(ciLabelsForFiles(['vsc/a.ts', 'spec/r.md', 'tests/windows.mjs']), ['ci:full']);

    // Glob vs directory and glob vs glob segment intersection.
    assert.equal(pathsOverlap('src/*/new.rs', 'src/ownership/'), true);
    assert.equal(pathsOverlap('src/*/new.rs', 'src/ownership'), true);
    assert.equal(pathsOverlap('src/*/new.rs', 'src/check.rs'), false);
    assert.equal(pathsOverlap('src/*.rs', 'src/ownership/new.rs'), false);
    assert.equal(pathsOverlap('src/*_check.rs', 'src/type_*.rs'), true);
    assert.equal(pathsOverlap('src/*_a.rs', 'src/*_b.rs'), false);

    // Glob that can hit src/runtime/new.rs conservatively gets ci:full, whereas src/check/*/new.rs gets [].
    assert.deepEqual(ciLabelsForFiles(['src/*/new.rs']), ['ci:full']);
    assert.deepEqual(ciLabelsForFiles(['src/check/*/new.rs']), []);

    const mk = (id, files) => ({
        id, title: `${id}: item`, path: `_features/${id}-item.md`, completed: false, state: 'todo',
        priority: 'P1', size: 'S', deps: [], files: files.map(path => ({ path, exists: true })), refs: { files: [] },
    });
    const kb = {
        tickets: [
            mk('A01', ['src/check/*/new.rs']),
            mk('A02', ['src/check/ownership/']),
            mk('V01', ['vsc/src/ext.ts']),
            mk('R01', ['src/runtime/os.c']),
            mk('P35', ['src/page_two_pr.rs']),
        ],
        tests: [],
    };
    // A01 and A02 overlap via src/check/ownership/new.rs -> grouped into one lane; V01 (1 gate) ranks before R01 (ci:full = 3 gates).
    const grouped = planTrain(kb, { limit: 4, lanes: 3 });
    assert.deepEqual(grouped.selected.map(t => t.id), ['A01', 'A02', 'P35', 'V01']);
    const aLane = grouped.lanes.find(l => l.ticketIds.includes('A01'));
    assert.deepEqual(aLane.ticketIds, ['A01', 'A02']);
    // Excluding glob or noncanonical dot-segment relative paths excludes matching tickets.
    const excludedDir = planTrain(kb, { limit: 5, lanes: 2, excludeFiles: ['src/check/*/new.rs'] });
    assert.ok(!excludedDir.selected.some(t => t.id === 'A01' || t.id === 'A02'));
    for (const noncanon of ['src/./page_two_pr.rs', 'src/check/../page_two_pr.rs']) {
        const excludedNoncanon = planTrain(kb, { limit: 5, lanes: 2, excludeFiles: [noncanon] });
        assert.ok(excludedNoncanon.excluded.skipped.some(s => s.id === 'P35' && s.reason === 'file_conflict_with_excluded'), noncanon);
    }

    // Paginated open PR retrieval (> 30 PRs, > 100 files, and renamed previous_filename).
    const calls = [];
    const prs = fetchOpenPrs('/repo', (args) => {
        calls.push(args.join(' '));
        if (args[2].includes('/pulls?state=open')) {
            return Array.from({ length: 35 }, (_, idx) => JSON.stringify({
                number: idx + 1, title: `PR ${idx + 1}`, headRefName: idx === 34 ? 'feat/p35-late-page' : `feat/other-${idx + 1}`,
            })).join('\n') + '\n';
        }
        if (args[2].endsWith('/pulls/35/files?per_page=100')) {
            return Array.from({ length: 105 }, (_, idx) => idx === 104 ? 'src/renamed_new.rs\nsrc/check/ownership/deep.rs' : `src/u_${idx}.rs`).join('\n') + '\n';
        }
        return '';
    });
    assert.equal(prs.length, 35);
    assert.equal(prs[34].files.length, 106);
    assert.ok(calls[0].includes('--paginate'));
    assert.ok(calls.some(c => c.includes('previous_filename')));
    const afterPrs = planTrain(kb, {
        limit: 5,
        lanes: 2,
        openPrs: [
            ...prs,
            { number: 36, title: 'rename', headRefName: 'feat/ren', files: [{ filename: 'vsc/src/renamed.ts', previous_filename: 'vsc/src/ext.ts' }] },
        ],
    });
    // PR #35 excluded P35 by branch ID and A02 by previous_filename; PR #36 excluded V01 by previous_filename.
    assert.ok(afterPrs.excluded.skipped.some(s => s.id === 'P35' && s.reason === 'open_pr'));
    assert.ok(afterPrs.excluded.skipped.some(s => s.id === 'A02' && s.reason === 'file_conflict_with_excluded'));
    assert.ok(afterPrs.excluded.skipped.some(s => s.id === 'V01' && s.reason === 'file_conflict_with_excluded'));
});

test('train_cli_options_and_determinism', () => scratch(async dir => {
    await build(mini, dir);
    for (const bad of [
        ['train', '--limit', '0'], ['train', '--lanes', '0'], ['train', 'extra'],
        ['ticket', 'A01', '--no-macos'], ['ticket', 'A01', '--no-windows'],
        ['train', '--exclude-file', '../outside.rs'], ['train', '--exclude-file', '.'],
    ]) {
        assert.equal(cli(...bad, '--root', mini, '--out', dir).status, 2, bad.join(' '));
    }
    const textRun = cli('train', '--limit', '5', '--lanes', '2', '--no-macos', '--no-windows', '--root', mini, '--out', dir, '--no-refresh');
    assert.equal(textRun.status, 0, textRun.stderr);
    assert.match(textRun.stdout, /=== TRAIN PLAN/);
    assert.ok(!textRun.stdout.includes(mini));
    const jsonRun = cli('train', '--limit', '5', '--lanes', '2', '--json', '--root', mini, '--out', dir, '--no-refresh');
    assert.equal(jsonRun.status, 0, jsonRun.stderr);
    const parsed = JSON.parse(jsonRun.stdout);
    assert.ok(Array.isArray(parsed.selected) && Array.isArray(parsed.lanes));
    assert.equal(jsonRun.stdout, cli('train', '--limit', '5', '--lanes', '2', '--json', '--root', mini, '--out', dir, '--no-refresh').stdout);
}));

let passed = 0;
for (const { name, run } of tests) {
    if (process.argv[2] && !name.includes(process.argv[2])) continue;
    await run();
    console.log(`ok ${name}`);
    passed++;
}
assert.ok(passed, 'no tests selected');
console.log(`${passed} tests passed`);
