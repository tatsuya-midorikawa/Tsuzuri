// Runs a command once one of N slots is free, so that sessions in several worktrees do not start heavy jobs
// (cargo nextest, release builds, node suites) at the same time: `node scripts/slot.mjs -- cargo nextest run --locked`.
// The slots and a FIFO arrival ticket queue are directories under the temporary directory, shared by every worktree.
// TSUZURI_SLOTS sets N (default: a third of the cores, at least 2). Dead slot owners and dead queue tickets are reaped.
import { spawn } from 'node:child_process';
import { mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { availableParallelism, constants, tmpdir } from 'node:os';
import { join } from 'node:path';

const command = process.argv.slice(2);
if (command[0] === '--') command.shift();
if (!command.length) {
    console.error('usage: node scripts/slot.mjs -- <command> [arguments]');
    process.exit(2);
}
const slots = Number(process.env.TSUZURI_SLOTS) || Math.max(2, Math.floor(availableParallelism() / 3));
const root = process.env.TSUZURI_SLOT_DIR ?? join(tmpdir(), 'tsuzuri-slots');
const queueDir = join(root, 'queue');
mkdirSync(queueDir, { recursive: true });

function alive(pid) {
    if (!Number.isInteger(pid) || pid <= 0) return false;
    try {
        process.kill(pid, 0);
        return true;
    } catch (error) {
        return error.code === 'EPERM';
    }
}

function stale(dir) {
    try {
        const pid = Number(readFileSync(join(dir, 'pid'), 'utf8').trim());
        if (Number.isInteger(pid) && pid > 0) return !alive(pid);
    } catch {}
    // Missing, empty or partially written pid: the owner is between mkdir and atomic pid publish.
    // Only an entry that stays uninitialized for a minute is a crash leftover.
    try {
        return Date.now() - statSync(dir).mtimeMs > 60_000;
    } catch {
        return false;
    }
}

function take(dir) {
    try {
        mkdirSync(dir);
        const tmp = join(dir, `pid.${process.pid}`);
        writeFileSync(tmp, String(process.pid));
        renameSync(tmp, join(dir, 'pid'));
        return true;
    } catch (error) {
        if (error.code === 'EEXIST') return false;
        throw error;
    }
}

// Removing a dead owner's slot and taking it over must not interleave with another process doing the same,
// or two of them end up owning one slot; `reap` is the guard directory that serializes the two.
function withGuard(name, fn) {
    const guard = join(root, name);
    try {
        mkdirSync(guard);
    } catch (error) {
        if (error.code !== 'EEXIST') throw error;
        try {
            if (Date.now() - statSync(guard).mtimeMs > 10_000) rmSync(guard, { recursive: true, force: true });
        } catch {}
        return undefined;
    }
    try {
        return fn();
    } finally {
        rmSync(guard, { recursive: true, force: true });
    }
}

function reap(slot) {
    return Boolean(withGuard('reap', () => {
        if (!stale(slot)) return false;
        rmSync(slot, { recursive: true, force: true });
        return take(slot);
    }));
}

function freeSlotCount() {
    let free = 0;
    for (let index = 0; index < slots; index++) {
        const slot = join(root, `slot-${index}`);
        try {
            statSync(slot);
            if (stale(slot)) free++;
        } catch {
            free++;
        }
    }
    return free;
}

function acquire() {
    for (let index = 0; index < slots; index++) {
        const slot = join(root, `slot-${index}`);
        if (take(slot) || reap(slot)) return slot;
    }
    return undefined;
}

// Register a FIFO arrival ticket so waiting worktrees acquire freed slots in arrival order without starvation.
let seq = 0;
let ticketName;
let ticketDir;
while (!ticketDir) {
    const candidate = `${String(Date.now()).padStart(15, '0')}-${String(process.pid).padStart(10, '0')}-${seq++}`;
    const dir = join(queueDir, candidate);
    if (take(dir)) {
        ticketName = candidate;
        ticketDir = dir;
    }
}
const releaseTicket = () => {
    if (ticketDir) {
        rmSync(ticketDir, { recursive: true, force: true });
        ticketDir = undefined;
    }
};

function canAttemptAcquire() {
    let entries;
    try {
        entries = readdirSync(queueDir).sort();
    } catch {
        return true;
    }
    let ahead = 0;
    for (const name of entries) {
        if (name === ticketName) break;
        const dir = join(queueDir, name);
        if (stale(dir)) {
            withGuard('reap-queue', () => {
                if (stale(dir)) rmSync(dir, { recursive: true, force: true });
            });
            continue;
        }
        ahead++;
    }
    return ahead < freeSlotCount();
}

let slot;
const releaseAll = () => {
    releaseTicket();
    if (slot) {
        rmSync(slot, { recursive: true, force: true });
        slot = undefined;
    }
};
for (const signal of ['SIGINT', 'SIGTERM']) {
    process.on(signal, () => {
        releaseAll();
        process.exit(128 + (constants.signals[signal] ?? 1));
    });
}

for (let waitedMs = 0; ; waitedMs += 200) {
    if (canAttemptAcquire() && (slot = acquire())) {
        releaseTicket();
        break;
    }
    if (waitedMs % 30_000 === 0) console.error(`slot: all ${slots} slots are busy, waiting in FIFO queue (TSUZURI_SLOTS=${slots})`);
    await new Promise(resolve => setTimeout(resolve, 200));
}

process.removeAllListeners('SIGINT');
process.removeAllListeners('SIGTERM');
const release = () => {
    if (slot) {
        rmSync(slot, { recursive: true, force: true });
        slot = undefined;
    }
};
const child = spawn(command[0], command.slice(1), { stdio: 'inherit' });
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => child.kill(signal));
child.on('error', error => {
    release();
    console.error(`slot: ${error.message}`);
    process.exit(127);
});
child.on('exit', (code, signal) => {
    release();
    process.exit(code ?? 128 + (constants.signals[signal] ?? 1));
});
