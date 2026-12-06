import { spawnSync } from 'node:child_process';
import { globToRegExp } from './repo.mjs';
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

const normalizePath = value => value.replaceAll('\\', '/').replace(/^\.\//, '').replace(/\/+$/, '');

export function isMacosTicket(ticket) {
    if (ticket.id.startsWith('M')) return true;
    const text = `${ticket.path} ${ticket.title}`;
    return /\b(?:macos|darwin|appkit|cametallayer|corefoundation|notarytool|codesign)\b|macOS\s*(?:専用|のみ|だけ|環境|の\s*runner)/i.test(text);
}

export function ciLabelsForFiles(files) {
    const labels = new Set();
    for (const raw of files) {
        const file = normalizePath(raw);
        if (/^vsc\/|^\.github\/workflows\/vscode\.yml$/.test(file)) labels.add('ci:vscode');
        if (/^scripts\/toolchain\/|^\.github\/workflows\/targets\.yml$|^spec\/|^scripts\/conformance(?:\.mjs$|\/)/.test(file)) labels.add('ci:targets');
        if (/^tests\/windows\.|^\.github\/workflows\/windows\.yml$/.test(file)) labels.add('ci:windows');
        if (/^src\/runtime\/|^src\/cache\.rs$/.test(file)) {
            labels.add('ci:targets');
            labels.add('ci:windows');
        }
    }
    return [...labels].sort(cmp);
}

export function ticketCodeFiles(ticket) {
    const raw = (ticket.files.length ? ticket.files.map(f => f.path) : ticket.refs.files)
        .map(normalizePath)
        .filter(path => path && !HOTSPOT_SET.has(path) && !path.startsWith('_features/') && !path.startsWith('_perfs/'));
    return [...new Set(raw)].sort(cmp);
}

export function ticketHotspotFiles(ticket) {
    const raw = [...ticket.files.map(f => f.path), ...ticket.refs.files].map(normalizePath);
    const hotspots = new Set(raw.filter(path => HOTSPOT_SET.has(path)));
    if (ticket.path.startsWith('_features/')) hotspots.add('_features/README.md');
    if (ticket.path.startsWith('_perfs/')) hotspots.add('_perfs/README.md');
    if (raw.some(path => path.startsWith('docs/language/'))) hotspots.add('docs/language.md');
    if (raw.some(path => path.startsWith('docs/architecture/'))) hotspots.add('docs/architecture.md');
    return [...hotspots].sort(cmp);
}

export function targetedTests(kb, files) {
    const suites = new Set();
    const mjs = new Set();
    for (const file of files) {
        for (const test of kb.tests) {
            if (!test.command) continue;
            if (test.kind === 'rust_test' && test.path === file) {
                const match = /--test\s+([A-Za-z0-9_]+)/.exec(test.command);
                if (match) suites.add(match[1]);
            } else if (test.kind === 'mjs_test' && test.path === file) {
                mjs.add(test.command);
            } else if (test.kind === 'suite' && (test.fixture === file || file.startsWith(`${test.fixture}/`))) {
                mjs.add(test.command);
            }
        }
    }
    return { suites: [...suites].sort(cmp), mjs: [...mjs].sort(cmp) };
}

export function fetchOpenPrs(cwd) {
    const result = spawnSync('gh', ['pr', 'list', '--state', 'open', '--json', 'number,title,headRefName,files'], {
        cwd, encoding: 'utf8', maxBuffer: 16 * 1024 * 1024, stdio: ['ignore', 'pipe', 'pipe'],
    });
    if (result.error || result.status !== 0) {
        const detail = (result.stderr || result.error?.message || `exit ${result.status}`).trim();
        const error = new Error(`cannot query open pull requests via gh (${detail})`);
        error.status = 3;
        throw error;
    }
    return JSON.parse(result.stdout);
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
            const path = normalizePath(typeof file === 'string' ? file : file.path ?? '');
            if (path && !HOTSPOT_SET.has(path) && !path.startsWith('_features/') && !path.startsWith('_perfs/')) {
                files.add(path);
            }
        }
    }
    return { ids, files };
}

const globStem = pattern => normalizePath(pattern.slice(0, pattern.indexOf('*')).replace(/\/[^/]*$/, ''));

function pathsOverlap(a, b) {
    if (a === b || a.startsWith(`${b}/`) || b.startsWith(`${a}/`)) return true;
    const aGlob = a.includes('*'), bGlob = b.includes('*');
    if (aGlob && !bGlob) return globToRegExp(a).test(b);
    if (bGlob && !aGlob) return globToRegExp(b).test(a);
    if (aGlob && bGlob) {
        const sa = globStem(a), sb = globStem(b);
        return !sa || !sb || sa === sb || sa.startsWith(`${sb}/`) || sb.startsWith(`${sa}/`);
    }
    return false;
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
    openPrs = [],
} = {}) {
    const byId = new Map(kb.tickets.map(t => [t.id, t]));
    const prExcl = extractPrExclusions(kb, openPrs);
    const blockedIds = new Set([...excludeIds.map(id => id.toUpperCase()), ...prExcl.ids]);
    const blockedFiles = new Set([
        ...excludeFiles.map(normalizePath).filter(path => path && !HOTSPOT_SET.has(path)),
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
        const unmetDeps = ticket.deps.filter(d => !d.weak && !byId.get(d.id)?.completed).map(d => d.id);
        if (unmetDeps.length) {
            skipped.push({ id: ticket.id, reason: `unmet_deps:${unmetDeps.join(',')}` });
            continue;
        }
        const codeFiles = ticketCodeFiles(ticket);
        if (filesOverlap(codeFiles, blockedFileList)) {
            skipped.push({ id: ticket.id, reason: 'file_conflict_with_excluded' });
            continue;
        }
        const ciLabels = ciLabelsForFiles(codeFiles);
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
        || a.ciLabels.length - b.ciLabels.length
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
            const ciLabels = [...new Set(b.tickets.flatMap(t => t.ciLabels))].sort(cmp);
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

    const allCiLabels = [...new Set(selected.flatMap(t => t.ciLabels))].sort(cmp);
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
