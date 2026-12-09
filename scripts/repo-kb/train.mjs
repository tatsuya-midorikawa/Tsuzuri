import { spawnSync } from 'node:child_process';
import { posix } from 'node:path';
import { cmp } from './text.mjs';

// Shared generated documents and ticket ledgers synthesized once on the parent train branch rather than per worker lane.
export const DEFERRED_HOTSPOTS = [
    '_features/GUIDE-LITE.md',
    '_features/GUIDE.md',
    '_features/README.md',
    '_perfs/README.md',
    'docs/architecture.md',
    'docs/benchmarks.md',
    'docs/language.md',
];
const HOTSPOT_SET = new Set(DEFERRED_HOTSPOTS);
const PRIORITY_RANK = { P0: 0, P1: 1, P2: 2, P3: 3 };
const SIZE_RANK = { S: 0, M: 1, L: 2, XL: 3 };
const SIZE_WEIGHT = { S: 1, M: 2, L: 4, XL: 6 };

export const normalizeSpec = value => {
    const raw = String(value ?? '').replaceAll('\\', '/').trim();
    if (!raw || /^(?:\/|[A-Za-z]:(?:\/|$))/.test(raw)) return '';
    const explicitDir = raw.endsWith('/');
    const norm = posix.normalize(raw).replace(/\/+$/, '');
    if (!norm || norm === '.' || norm === '..' || norm.startsWith('../')) return '';
    return explicitDir ? `${norm}/` : norm;
};
const stripTrailingSlash = value => normalizeSpec(value).replace(/\/$/, '');

function segmentsOverlap(p, q) {
    if (p === q || p === '*' || q === '*') return true;
    if (!p.includes('*') && !q.includes('*')) return false;
    const m = p.length, n = q.length;
    const dp = Array.from({ length: m + 1 }, () => new Uint8Array(n + 1));
    dp[0][0] = 1;
    for (let i = 1; i <= m && p[i - 1] === '*'; i++) dp[i][0] = 1;
    for (let j = 1; j <= n && q[j - 1] === '*'; j++) dp[0][j] = 1;
    for (let i = 1; i <= m; i++) {
        for (let j = 1; j <= n; j++) {
            if (p[i - 1] === '*') dp[i][j] = dp[i - 1][j] || dp[i][j - 1];
            else if (q[j - 1] === '*') dp[i][j] = dp[i][j - 1] || dp[i - 1][j];
            else if (p[i - 1] === q[j - 1]) dp[i][j] = dp[i - 1][j - 1];
        }
    }
    return dp[m][n] === 1;
}

function parseSpec(raw) {
    const spec = normalizeSpec(raw);
    if (!spec) return null;
    const explicitDir = spec.endsWith('/');
    const clean = explicitDir ? spec.slice(0, -1) : spec;
    const segments = clean.split('/');
    const last = segments.at(-1);
    const looksLikeFile = /^(?:\*|[^.]).*\.(?:[A-Za-z0-9]+|\*)$/.test(last) || ['LICENSE', 'Makefile', 'Dockerfile'].includes(last);
    return { segments, canBeDir: explicitDir || !looksLikeFile };
}

export function pathsOverlap(rawA, rawB) {
    const a = parseSpec(rawA), b = parseSpec(rawB);
    if (!a || !b) return false;
    const minLen = Math.min(a.segments.length, b.segments.length);
    for (let i = 0; i < minLen; i++) {
        if (!segmentsOverlap(a.segments[i], b.segments[i])) return false;
    }
    if (a.segments.length === b.segments.length) return true;
    return a.segments.length < b.segments.length ? a.canBeDir : b.canBeDir;
}

export function isMacosTicket(ticket) {
    if (ticket.id.startsWith('M')) return true;
    const text = `${ticket.path} ${ticket.title}`;
    return /\b(?:macos|darwin|appkit|cametallayer|corefoundation|notarytool|codesign)\b|macOS\s*(?:専用|のみ|だけ|環境|の\s*runner)/i.test(text);
}

export function isWindowsTicket(ticket) {
    if (/^W[0-9]/.test(ticket.id)) return true;
    const text = `${ticket.path} ${ticket.title}`;
    return /(?<![A-Za-z0-9])(?:windows|win32|win64|winmd|winres|msvc|pe32|coff|iocp|authenticode)(?![A-Za-z0-9])/i.test(text);
}

export function mergeCiLabels(labels) {
    const set = new Set(labels);
    if (set.has('ci:full') || (set.has('ci:targets') && set.has('ci:vscode') && set.has('ci:windows'))) {
        return ['ci:full'];
    }
    return [...set].sort(cmp);
}

export function ciScopeWeight(labels) {
    return labels.includes('ci:full') ? 3 : labels.length;
}

const WINDOWS_PATTERNS = [
    'tests/windows.*',
    'tests/windows_*.*',
    'tests/windows-*.*',
    'tests/*_windows_*.*',
    'tests/*winmd*.*',
    'tests/winres.*',
    'tests/fixtures/winmd/',
    'src/winres.rs',
    'src/winmd.rs',
    'src/bindgen_winmd.rs',
    '.github/workflows/windows.yml',
];

const MACOS_OR_TARGETS_PATTERNS = [
    'src/*objc*.rs',
    'src/check/*objc*.rs',
    'src/*macos*.rs',
    'tests/*objc*.*',
    'tests/macos_*.*',
    'tests/tzroutine_runtime.*',
];

export function ciLabelsForFiles(files) {
    const labels = new Set();
    for (const raw of files) {
        if (pathsOverlap(raw, 'src/runtime/') || pathsOverlap(raw, 'scripts/toolchain/') || pathsOverlap(raw, 'src/cache.rs')) {
            labels.add('ci:full');
            continue;
        }
        if (pathsOverlap(raw, 'vsc/') || pathsOverlap(raw, '.github/workflows/vscode.yml')) labels.add('ci:vscode');
        if (pathsOverlap(raw, 'spec/') || pathsOverlap(raw, 'scripts/conformance.mjs')
            || pathsOverlap(raw, 'scripts/conformance/') || pathsOverlap(raw, 'scripts/check-spec.mjs')
            || pathsOverlap(raw, '.github/workflows/targets.yml')
            || MACOS_OR_TARGETS_PATTERNS.some(pattern => pathsOverlap(raw, pattern))) {
            labels.add('ci:targets');
        }
        if (WINDOWS_PATTERNS.some(pattern => pathsOverlap(raw, pattern))) {
            labels.add('ci:windows');
        }
    }
    return mergeCiLabels(labels);
}

export function ciLabelsForTicket(ticket, codeFiles) {
    const labels = new Set(ciLabelsForFiles(codeFiles));
    const text = `${ticket.path} ${ticket.title}`;
    if (isMacosTicket(ticket) || /\b(?:linux-arm64|targets\.yml)\b/i.test(text)) labels.add('ci:targets');
    if (isWindowsTicket(ticket)) labels.add('ci:windows');
    if (/\bvscode\.yml\b|VS Code\s*拡張/i.test(text)) labels.add('ci:vscode');
    return mergeCiLabels(labels);
}

export function ticketCodeFiles(ticket) {
    const raw = (ticket.files.length ? ticket.files.map(f => f.path) : ticket.refs.files)
        .map(normalizeSpec)
        .filter(path => {
            const plain = stripTrailingSlash(path);
            return plain && !HOTSPOT_SET.has(plain) && !plain.startsWith('_features/') && !plain.startsWith('_perfs/');
        });
    return [...new Set(raw)].sort(cmp);
}

export function ticketHotspotFiles(ticket) {
    const raw = [...ticket.files.map(f => f.path), ...ticket.refs.files].map(stripTrailingSlash);
    const hotspots = new Set(raw.filter(path => HOTSPOT_SET.has(path)));
    if (ticket.path.startsWith('_features/')) hotspots.add('_features/README.md');
    if (ticket.path.startsWith('_perfs/')) hotspots.add('_perfs/README.md');
    if (raw.some(path => path.startsWith('docs/language/') || path === 'docs/language')) hotspots.add('docs/language.md');
    if (raw.some(path => path.startsWith('docs/architecture/') || path === 'docs/architecture')) hotspots.add('docs/architecture.md');
    return [...hotspots].sort(cmp);
}

export function targetedTests(kb, files) {
    const suites = new Set();
    const mjs = new Set();
    for (const raw of files) {
        const file = stripTrailingSlash(raw);
        for (const test of kb.tests) {
            if (!test.command) continue;
            if (test.kind === 'rust_test' && pathsOverlap(raw, test.path)) {
                const match = /--test\s+([A-Za-z0-9_]+)/.exec(test.command);
                if (match) suites.add(match[1]);
            } else if (test.kind === 'mjs_test' && pathsOverlap(raw, test.path)) {
                mjs.add(test.command);
            } else if (test.kind === 'suite' && (pathsOverlap(raw, `${test.fixture}/`) || file === test.fixture)) {
                mjs.add(test.command);
            }
        }
    }
    return { suites: [...suites].sort(cmp), mjs: [...mjs].sort(cmp) };
}

function defaultGhExec(args, cwd) {
    const result = spawnSync('gh', args, {
        cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, stdio: ['ignore', 'pipe', 'pipe'],
    });
    if (result.error || result.status !== 0) {
        const detail = (result.stderr || result.error?.message || `exit ${result.status}`).trim();
        const error = new Error(`cannot query open pull requests via gh (${detail})`);
        error.status = 3;
        throw error;
    }
    return result.stdout;
}

export function fetchOpenPrs(cwd, exec = defaultGhExec) {
    const prsOut = exec([
        'api', '--paginate', 'repos/{owner}/{repo}/pulls?state=open&per_page=100',
        '--jq', '.[] | {number, title, headRefName: .head.ref} | @json',
    ], cwd);
    const prs = prsOut.split(/\r?\n/).filter(Boolean).map(line => JSON.parse(line));
    for (const pr of prs) {
        if (!Number.isInteger(pr.number) || pr.number <= 0) {
            const error = new Error(`invalid pull request number from gh api: ${pr.number}`);
            error.status = 3;
            throw error;
        }
        const filesOut = exec([
            'api', '--paginate', `repos/{owner}/{repo}/pulls/${pr.number}/files?per_page=100`,
            '--jq', '.[] | .filename, (.previous_filename // empty)',
        ], cwd);
        pr.files = [...new Set(filesOut.split(/\r?\n/).filter(Boolean))].map(path => ({ path }));
    }
    return prs;
}

const PRIMITIVE_TOKENS = new Set(['F16', 'F32', 'F64', 'D32', 'D64', 'R64', 'I8', 'I16', 'I32', 'I64', 'U8', 'U16', 'U32', 'U64']);

function extractPrExclusions(kb, openPrs) {
    const knownIds = new Set(kb.tickets.map(t => t.id));
    const ids = new Set();
    const files = new Set();
    for (const pr of openPrs) {
        for (const match of (pr.title ?? '').matchAll(/(?<![A-Za-z0-9])([A-Z]{1,2}[0-9]{2})(?![A-Za-z0-9])/g)) {
            if (knownIds.has(match[1])) ids.add(match[1]);
        }
        for (const match of (pr.headRefName ?? '').matchAll(/(?:^|[\/_-])([A-Za-z]{1,2}[0-9]{2})(?=$|[\/_-])/g)) {
            const candidate = match[1].toUpperCase();
            if (!PRIMITIVE_TOKENS.has(candidate) && knownIds.has(candidate)) ids.add(candidate);
        }
        for (const file of pr.files ?? []) {
            const rawList = typeof file === 'string'
                ? [file]
                : [file.path, file.filename, file.previous_filename, file.previousPath].filter(Boolean);
            for (const raw of rawList) {
                const spec = normalizeSpec(raw);
                const plain = stripTrailingSlash(spec);
                if (plain && !HOTSPOT_SET.has(plain) && !plain.startsWith('_features/') && !plain.startsWith('_perfs/')) {
                    files.add(spec);
                }
            }
        }
    }
    return { ids, files };
}

function filesOverlap(left, right) {
    for (const a of left) {
        for (const b of right) {
            if (pathsOverlap(a, b)) return true;
        }
    }
    return false;
}

function topoOrderComponent(items) {
    const byId = new Map(items.map((item, rank) => [item.id, { item, rank }]));
    const inDegree = new Map(items.map(item => [item.id, 0]));
    const edges = new Map(items.map(item => [item.id, new Set()]));
    for (const item of items) {
        for (const dep of item.deps) {
            if (dep.id !== item.id && byId.has(dep.id) && !edges.get(dep.id).has(item.id)) {
                edges.get(dep.id).add(item.id);
                inDegree.set(item.id, inDegree.get(item.id) + 1);
            }
        }
    }
    const visited = new Set();
    const ordered = [];
    while (ordered.length < items.length) {
        const ready = items
            .filter(item => !visited.has(item.id) && inDegree.get(item.id) === 0)
            .sort((a, b) => byId.get(a.id).rank - byId.get(b.id).rank);
        const next = ready[0] ?? items
            .filter(item => !visited.has(item.id))
            .sort((a, b) => byId.get(a.id).rank - byId.get(b.id).rank)[0];
        visited.add(next.id);
        ordered.push(next);
        for (const follower of edges.get(next.id)) {
            inDegree.set(follower, Math.max(0, inDegree.get(follower) - 1));
        }
    }
    return ordered;
}

export function planTrain(kb, {
    limit = 10,
    lanes = 3,
    excludeIds = [],
    excludeFiles = [],
    noMacos = false,
    noWindows = false,
    openPrs = [],
} = {}) {
    const byId = new Map(kb.tickets.map(t => [t.id, t]));
    const prExcl = extractPrExclusions(kb, openPrs);
    const blockedIds = new Set([...excludeIds.map(id => id.toUpperCase()), ...prExcl.ids]);
    const blockedFiles = new Set([
        ...excludeFiles.map(normalizeSpec).filter(path => {
            const plain = stripTrailingSlash(path);
            return plain && !HOTSPOT_SET.has(plain);
        }),
        ...prExcl.files,
    ]);
    // Only still-open excluded tickets lock their affected code files; already-completed tickets are in main.
    for (const id of blockedIds) {
        const ticket = byId.get(id);
        if (ticket && !ticket.completed) {
            for (const file of ticketCodeFiles(ticket)) blockedFiles.add(file);
        }
    }

    const blockedFileList = [...blockedFiles].sort(cmp);
    const skipped = [];
    const candidates = [];
    for (const ticket of kb.tickets) {
        if (ticket.completed || ticket.state !== 'todo') continue;
        if (blockedIds.has(ticket.id)) {
            skipped.push({ id: ticket.id, reason: prExcl.ids.has(ticket.id) ? 'open_pr' : 'excluded_id' });
            continue;
        }
        if (noMacos && isMacosTicket(ticket)) {
            skipped.push({ id: ticket.id, reason: 'macos' });
            continue;
        }
        if (noWindows && isWindowsTicket(ticket)) {
            skipped.push({ id: ticket.id, reason: 'windows' });
            continue;
        }
        const met = dep => dep?.completed && dep.state !== 'rejected';
        const unmetDeps = ticket.deps.filter(d => !d.weak && !met(byId.get(d.id))).map(d => d.id);
        if (unmetDeps.length) {
            skipped.push({ id: ticket.id, reason: `unmet_deps:${unmetDeps.join(',')}` });
            continue;
        }
        const codeFiles = ticketCodeFiles(ticket);
        if (filesOverlap(codeFiles, blockedFileList)) {
            skipped.push({ id: ticket.id, reason: 'file_conflict_with_excluded' });
            continue;
        }
        const ciLabels = ciLabelsForTicket(ticket, codeFiles);
        const tests = targetedTests(kb, codeFiles);
        candidates.push({
            id: ticket.id,
            title: ticket.title,
            path: ticket.path,
            priority: ticket.priority,
            size: ticket.size,
            weight: SIZE_WEIGHT[ticket.size] ?? 2,
            deps: ticket.deps,
            codeFiles,
            hotspotFiles: ticketHotspotFiles(ticket),
            ciLabels,
            suites: tests.suites,
            mjsTests: tests.mjs,
        });
    }

    candidates.sort((a, b) =>
        (PRIORITY_RANK[a.priority] ?? 9) - (PRIORITY_RANK[b.priority] ?? 9)
        || ciScopeWeight(a.ciLabels) - ciScopeWeight(b.ciLabels)
        || (SIZE_RANK[a.size] ?? 9) - (SIZE_RANK[b.size] ?? 9)
        || cmp(a.id, b.id));

    const selected = candidates.slice(0, limit);
    const n = selected.length;
    const parent = Array.from({ length: n }, (_, i) => i);
    const find = x => (parent[x] === x ? x : (parent[x] = find(parent[x])));
    const unite = (a, b) => {
        const ra = find(a), rb = find(b);
        if (ra !== rb) parent[Math.max(ra, rb)] = Math.min(ra, rb);
    };

    const selectedIds = new Map(selected.map((item, index) => [item.id, index]));
    for (let i = 0; i < n; i++) {
        for (let j = i + 1; j < n; j++) {
            if (filesOverlap(selected[i].codeFiles, selected[j].codeFiles)) unite(i, j);
        }
        for (const dep of selected[i].deps) {
            if (selectedIds.has(dep.id)) unite(i, selectedIds.get(dep.id));
        }
    }

    const groups = new Map();
    for (let i = 0; i < n; i++) {
        const root = find(i);
        if (!groups.has(root)) groups.set(root, []);
        groups.get(root).push(selected[i]);
    }

    const components = [...groups.values()].map(items => {
        const ordered = topoOrderComponent(items);
        const weight = ordered.reduce((sum, item) => sum + item.weight, 0);
        return { ordered, weight, firstId: ordered[0].id };
    }).sort((a, b) => b.weight - a.weight || cmp(a.firstId, b.firstId));

    const laneCount = Math.min(lanes, Math.max(1, components.length));
    const buckets = Array.from({ length: laneCount }, (_, idx) => ({ lane: idx + 1, weight: 0, tickets: [] }));
    for (const comp of components) {
        buckets.sort((a, b) => a.weight - b.weight || a.lane - b.lane);
        buckets[0].tickets.push(...comp.ordered);
        buckets[0].weight += comp.weight;
    }
    const assignedLanes = buckets
        .filter(b => b.tickets.length > 0)
        .sort((a, b) => a.lane - b.lane)
        .map((b, index) => {
            const codeFiles = [...new Set(b.tickets.flatMap(t => t.codeFiles))].sort(cmp);
            const suites = [...new Set(b.tickets.flatMap(t => t.suites))].sort(cmp);
            const mjsTests = [...new Set(b.tickets.flatMap(t => t.mjsTests))].sort(cmp);
            const ciLabels = mergeCiLabels(b.tickets.flatMap(t => t.ciLabels));
            return {
                lane: index + 1,
                weight: b.weight,
                ticketIds: b.tickets.map(t => t.id),
                codeFiles,
                suites,
                mjsTests,
                ciLabels,
            };
        });

    const allCiLabels = mergeCiLabels(selected.flatMap(t => t.ciLabels));
    const allSuites = [...new Set(selected.flatMap(t => t.suites))].sort(cmp);
    const allMjsTests = [...new Set(selected.flatMap(t => t.mjsTests))].sort(cmp);
    const deferredHotspots = [...new Set(selected.flatMap(t => t.hotspotFiles))].sort(cmp);

    return {
        selected: selected.map(({ deps, ...rest }) => rest),
        lanes: assignedLanes,
        ciLabels: allCiLabels,
        suites: allSuites,
        mjsTests: allMjsTests,
        deferredHotspots,
        excluded: {
            ids: [...blockedIds].sort(cmp),
            files: blockedFileList,
            skipped: skipped.sort((a, b) => cmp(a.id, b.id)),
        },
    };
}

export function trainText(plan) {
    const list = values => (values.length ? values.join(', ') : '(none)');
    const lines = [
        `=== TRAIN PLAN (${plan.selected.length} tickets, ${plan.lanes.length} disjoint lane(s)) ===`,
        `selected: ${list(plan.selected.map(t => `${t.id}(${t.priority}/${t.size})`))}`,
        `ci_labels: ${list(plan.ciLabels)}`,
        `rust_suites: ${list(plan.suites)}`,
        `mjs_tests: ${list(plan.mjsTests)}`,
        `deferred_hotspots: ${list(plan.deferredHotspots)}`,
    ];
    for (const lane of plan.lanes) {
        lines.push(
            `--- lane ${lane.lane} (weight ${lane.weight}): ${lane.ticketIds.join(' -> ')} ---`,
            `  ci_labels: ${list(lane.ciLabels)}`,
            `  rust_suites: ${list(lane.suites)}`,
            `  code_files (${lane.codeFiles.length}): ${list(lane.codeFiles)}`,
        );
    }
    return lines.join('\n');
}
