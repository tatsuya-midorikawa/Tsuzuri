import { createHash } from 'node:crypto';
import { closeSync, constants as fsConstants, fstatSync, mkdtempSync, openSync, rmSync, statSync, unlinkSync, writeSync } from 'node:fs';
import { lstat, open as fsOpen, readdir, readFile, realpath, stat } from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { Action, affectsPackage, affectsRoot, commandArguments, defaultNamespace, directoryExists, exists, filePresent, inRoot, isMissingError, isNamespace, jsonLines, lldbLaunch, manifestPathDependencies, outputPath, plainPath, projectFile, ProjectRoot, ProjectRoots, reportedByServer, rootSpelling, sourceFiles, sourcePosition, stampedFileTime, supportsDebug } from './core';
import { runCompiler, toolchain } from './toolchain';

const clockProbeByte = Buffer.of(0);
const ignoredScanDirs = new Set(['.git', '.tsuzuri', '.vscode-test']);
const maxManifestBytes = 1024 * 1024;
const maxFingerprintBytes = 16 * 1024 * 1024;
const emptyMemberSet: ReadonlySet<string> = new Set<string>();

/** Overrides for unit tests of `registerWorkflow`. */
export interface WorkflowEnvironment {
	platform?: string;
	now?: () => number;
	statFile?: (file: string) => Promise<{ mtimeMs: number; ctimeMs: number; size?: number }>;
	fileVersion?: (file: string) => string | undefined | Promise<string | undefined>;
	readManifest?: (manifestFile: string) => string | undefined | Promise<string | undefined>;
	readDirectory?: (directory: string) => Promise<{ name: string; kind: 'file' | 'directory' | 'other' }[]>;
	listFiles?: (directory: string) => string[] | { files: string[]; complete?: boolean; scannedDirs?: string[]; childDirs?: Record<string, string[]>; skippedDirs?: string[] } | Promise<string[] | { files: string[]; complete?: boolean; scannedDirs?: string[]; childDirs?: Record<string, string[]>; skippedDirs?: string[] }>;
	trace?: boolean;
}

export interface RunSnapshot {
	files: Set<string>;
	rawFiles: Map<string, string>;
	scannedDirs: Set<string>;
	childDirs: Map<string, Set<string>>;
	skippedDirs: Set<string>;
	timesAtStart: Map<string, number>;
	sizesAtStart: Map<string, number>;
	versionsAtStart: Map<string, string>;
	capturedAtSeq: Map<string, number>;
}

export interface WriteEventRecord {
	file: string;
	time: number;
	rawMtimeMs?: number;
	rawCtimeMs?: number;
	size?: number;
	kind: 'create' | 'change';
	version?: string;
	completedSeq: number;
	detail: string;
}

/**
 * A run of the compiler in a project root (`begin`): the root's change numbers just before it started, which its result
 * must match, and the snapshot of files before compilation started.
 */
export interface RunStart {
	epoch: number;
	started: number;
	rootSnapshot?: RunSnapshot;
	fullSnapshot?: RunSnapshot;
	allowedByRoot?: Map<string, Set<string>>;
	writeEvents?: WriteEventRecord[];
}

/**
 * The result of the last test run, test debug, or Debug Project of a project root (G39 D2): its URIs, whether one is
 * outside the root (a path dependency), and the start of the run that produced it. The numbers of the root's last
 * change and of its last change outside the root count the changes that have no time (an edit in the editor, a
 * deletion); the newest times of a file that a watcher reported written under the root and outside it count the others.
 * Each run compares them with its own start, not with the root's latest run, which may stop before it has a result.
 */
interface RootResult {
	uris: vscode.Uri[];
	external: boolean;
	shown: number;
	shownSnapshot?: RunSnapshot;
	shownFreshSnapshot?: RunSnapshot;
	changed: number;
	changedBy?: string;
	outside: number;
	outsideBy?: string;
	written: number;
	writtenBy?: string;
	writtenOutside: number;
	writtenOutsideBy?: string;
	watcher: vscode.FileSystemWatcher;
}

/**
 * The project roots of the files (G40 D1). Each directory is read once, until a file or directory below a workspace
 * folder is created or deleted (`ProjectRoots.changed`) or the workspace folders change.
 */
export const projectRoots = new ProjectRoots();

/** The root of a resource, and whether it comes from `tsuzuri.projectPath`, which no change of the files moves. */
export interface ResourceRoot extends ProjectRoot {
	configured: boolean;
}

/** The root of `resource` (by default the active editor's file, or a workspace folder that the user picks). */
export async function projectRootFor(resource?: vscode.Uri, directory = false): Promise<ResourceRoot> {
	resource ??= vscode.window.activeTextEditor?.document.uri;
	let folder = resource ? vscode.workspace.getWorkspaceFolder(resource) : undefined;
	if (!resource || resource.scheme !== 'file') {
		folder = vscode.workspace.workspaceFolders?.length === 1 ? vscode.workspace.workspaceFolders[0]
			: await vscode.window.showWorkspaceFolderPick({ placeHolder: 'Select a Tsuzuri project' });
		resource = folder?.uri;
		directory = false;
	}
	if (!resource) { throw new Error('Open a Tsuzuri folder or source file first.'); }
	const configured = vscode.workspace.getConfiguration('tsuzuri', resource).get<string>('projectPath');
	if (configured) {
		return { root: path.resolve(folder?.uri.fsPath ?? (directory ? resource.fsPath : path.dirname(resource.fsPath)), configured), remaining: false, configured: true };
	}
	const found = directory ? await projectRoots.findForDirectory(resource.fsPath, folder?.uri.fsPath)
		: await projectRoots.find(resource.fsPath, folder?.uri.fsPath);
	return { ...found, configured: false };
}

/**
 * Returns the missing-project or missing-file error for the open document `uri` whose root is `found`, or `undefined`
 * when its project can be read (G40 D4).
 */
export async function documentProjectError(uri: vscode.Uri, found: ResourceRoot, document?: vscode.TextDocument): Promise<Error | undefined> {
	if (found.configured) {
		return (await directoryExists(found.root)) ? undefined
			: new Error(`The project folder of tsuzuri.projectPath does not exist: ${found.root}`);
	}
	if (!(await directoryExists(path.dirname(uri.fsPath)))) {
		return new Error(`The folder of ${path.basename(uri.fsPath)} does not exist: ${path.dirname(uri.fsPath)}`);
	}
	document ??= vscode.workspace.textDocuments.find(item => item.uri.scheme === 'file' && item.uri.fsPath === uri.fsPath);
	// A clean saved document whose file was already unlinked during recursive directory deletion has no project either.
	if (document && document.isDirty === false && !document.isUntitled && !(await filePresent(uri.fsPath))) {
		return new Error(`The file does not exist: ${uri.fsPath}`);
	}
	return undefined;
}

/**
 * Whether the open document `uri`, whose root is `found`, has a project that can be read. One left open in a folder that
 * was deleted or moved has none, also when the walk up from it ends at a folder above that remains; a root of
 * `tsuzuri.projectPath` must exist itself (G40 D4).
 */
export async function documentHasProject(uri: vscode.Uri, found: ResourceRoot, document?: vscode.TextDocument): Promise<boolean> {
	return (await documentProjectError(uri, found, document)) === undefined;
}

/** The error of a command for the open document `uri` that has no project (`documentHasProject`): it names the missing folder. */
export function missingProject(uri: vscode.Uri, found: ResourceRoot): Error {
	return new Error(found.configured ? `The project folder of tsuzuri.projectPath does not exist: ${found.root}`
		: `The folder of ${path.basename(uri.fsPath)} does not exist: ${path.dirname(uri.fsPath)}`);
}

export async function projectFor(resource?: vscode.Uri): Promise<string> {
	return (await projectRootFor(resource)).root;
}

/**
 * The root of a file directly in `directory`. A client or test root whose directory is no longer that root (or, for a
 * client, whose kind of root changed) is stopped or removed when the files change (G40 D4).
 */
export function directoryRoot(directory: string): Promise<ResourceRoot> {
	return projectRootFor(vscode.Uri.file(directory), true);
}

/** The Tsuzuri LLDB formatters that the extension ships. */
export function formatters(context: vscode.ExtensionContext): string {
	return context.asAbsolutePath(path.join('resources', 'lldb', 'tsuzuri_lldb.py'));
}

export function reportError(error: unknown, output: vscode.OutputChannel) {
	output.appendLine(String(error));
	void vscode.window.showErrorMessage(String(error));
}

export function registerWorkflow(context: vscode.ExtensionContext, output: vscode.OutputChannel, env: WorkflowEnvironment = {}) {
	const platform = env.platform ?? process.platform;
	const paths = platform === 'win32' ? path.win32 : path.posix;
	const statFile = env.statFile ?? stat;
	const memberKey = (file: string) => platform === 'win32' ? paths.normalize(file).toLowerCase() : paths.normalize(file);
	const allowedPackages = new Set<string>();
	const allowedByRoot = new Map<string, Set<string>>();
	const trackedSeedRoots = new Map<string, string>();
	const isAllowedPackage = (directory: string) => allowedPackages.has(memberKey(directory));
	const isAllowedForRoot = (root: string, customMap?: Map<string, Set<string>>) => {
		const rootKey = memberKey(root);
		const set = (customMap ?? allowedByRoot).get(rootKey);
		return (directory: string) => {
			const dirKey = memberKey(directory);
			return dirKey === rootKey || (set?.has(dirKey) ?? false);
		};
	};
	type FileVersionOutcome = { kind: 'ok'; version: string } | { kind: 'missing' } | { kind: 'skip' };
	const readFileVersionResult = async (file: string): Promise<FileVersionOutcome> => {
		if (env.fileVersion) {
			try {
				const v = await env.fileVersion(file);
				return v !== undefined ? { kind: 'ok', version: v } : { kind: 'skip' };
			} catch (err) {
				return isMissingError(err) ? { kind: 'missing' } : { kind: 'skip' };
			}
		}
		let handle;
		try {
			const meta = await lstat(file);
			if (!meta.isFile() || meta.size > maxFingerprintBytes) { return { kind: 'skip' }; }
			handle = await fsOpen(file, 'r');
			const openedMeta = await handle.stat();
			if (!openedMeta.isFile() || openedMeta.size > maxFingerprintBytes) { return { kind: 'skip' }; }
			const hash = createHash('sha256');
			const buf = Buffer.allocUnsafe(65536);
			let total = 0;
			for (;;) {
				const { bytesRead } = await handle.read(buf, 0, buf.length, null);
				if (bytesRead <= 0) { break; }
				total += bytesRead;
				if (total > maxFingerprintBytes) { return { kind: 'skip' }; }
				hash.update(buf.subarray(0, bytesRead));
			}
			return { kind: 'ok', version: `${total}:${hash.digest('hex')}` };
		} catch (err) {
			return isMissingError(err) ? { kind: 'missing' } : { kind: 'skip' };
		} finally {
			await handle?.close().catch(() => undefined);
		}
	};
	const readFileVersion = async (file: string): Promise<string | undefined> => {
		const res = await readFileVersionResult(file);
		return res.kind === 'ok' ? res.version : undefined;
	};
	const readManifestText = async (manifestPath: string): Promise<string | undefined> => {
		if (env.readManifest) { return env.readManifest(manifestPath); }
		let handle;
		try {
			const meta = await lstat(manifestPath);
			if (!meta.isFile() || meta.isSymbolicLink() || meta.size > maxManifestBytes) { return undefined; }
			handle = await fsOpen(manifestPath, 'r');
			const openedMeta = await handle.stat();
			if (!openedMeta.isFile() || openedMeta.size > maxManifestBytes) { return undefined; }
			const chunks: Buffer[] = [];
			const buf = Buffer.allocUnsafe(Math.min(65536, Math.max(1, openedMeta.size + 1)));
			let total = 0;
			for (;;) {
				const { bytesRead } = await handle.read(buf, 0, buf.length, null);
				if (bytesRead <= 0) { break; }
				total += bytesRead;
				if (total > maxManifestBytes) { return undefined; }
				chunks.push(Buffer.from(buf.subarray(0, bytesRead)));
			}
			return Buffer.concat(chunks, total).toString('utf8');
		} catch {
			return undefined;
		} finally {
			await handle?.close().catch(() => undefined);
		}
	};
	let refreshQueue: Promise<void> = Promise.resolve();
	let coalescedBackgroundRefresh: Promise<void> | undefined;
	/**
	 * Resolves `seedRoots` and their transitive validated `[dependencies]` `path = "..."` targets (`Tsuzuri.toml`),
	 * including declared dependency directories whose marker does not exist yet (`E1032`), serializing updates to
	 * `allowedPackages` and `allowedByRoot` independently of traversal order.
	 */
	const refreshAllowedPackages = (seedRoots: readonly string[] = []): Promise<{ allForSeeds: string[]; depsByRoot: Map<string, string[]>; perRootAllowed: Map<string, Set<string>> }> => {
		for (const root of seedRoots) {
			const normalized = paths.normalize(root);
			trackedSeedRoots.set(memberKey(normalized), normalized);
		}
		const runRefresh = async () => {
			const nextAllowed = new Set<string>();
			const rawByKey = new Map<string, string>();
			const edges = new Map<string, string[]>();
			const queue: string[] = [];
			const enqueue = (candidate: string) => {
				const normalized = paths.normalize(candidate);
				const key = memberKey(normalized);
				rawByKey.set(key, normalized);
				if (!nextAllowed.has(key)) {
					nextAllowed.add(key);
					queue.push(normalized);
				}
			};
			for (const root of roots.keys()) { enqueue(root); }
			for (const root of trackedSeedRoots.values()) { enqueue(root); }
			for (const root of seedRoots) { enqueue(root); }
			for (let i = 0; i < queue.length && i < 1024; i++) {
				const pkg = queue[i];
				const pkgKey = memberKey(pkg);
				const manifestText = await readManifestText(paths.join(pkg, 'Tsuzuri.toml'));
				if (!manifestText) { continue; }
				const directDeps: string[] = [];
				for (const rel of manifestPathDependencies(manifestText)) {
					const depDir = paths.resolve(pkg, rel);
					enqueue(depDir);
					directDeps.push(memberKey(depDir));
				}
				edges.set(pkgKey, directDeps);
			}
			const computeClosure = (startRaw: string): { keys: Set<string>; raws: string[] } => {
				const startKey = memberKey(startRaw);
				const seen = new Set<string>([startKey]);
				const raws: string[] = [];
				const bfs = [startKey];
				for (let j = 0; j < bfs.length; j++) {
					const cur = bfs[j];
					raws.push(rawByKey.get(cur) ?? paths.normalize(startRaw));
					for (const nextKey of edges.get(cur) ?? []) {
						if (!seen.has(nextKey)) { seen.add(nextKey); bfs.push(nextKey); }
					}
				}
				return { keys: seen, raws };
			};
			const nextByRoot = new Map<string, Set<string>>();
			for (const root of new Set([...roots.keys(), ...trackedSeedRoots.values(), ...seedRoots])) {
				nextByRoot.set(memberKey(root), computeClosure(root).keys);
			}
			allowedPackages.clear();
			for (const key of nextAllowed) { allowedPackages.add(key); }
			allowedByRoot.clear();
			for (const [k, set] of nextByRoot) { allowedByRoot.set(k, set); }
			pruneDisallowedKnownMembers();
			const allSeedKeys = new Set<string>();
			const depsByRoot = new Map<string, string[]>();
			for (const seed of seedRoots) {
				const { keys, raws } = computeClosure(seed);
				for (const k of keys) { allSeedKeys.add(k); }
				depsByRoot.set(memberKey(seed), raws);
			}
			return {
				allForSeeds: [...allSeedKeys].map(k => rawByKey.get(k)!),
				depsByRoot,
				perRootAllowed: new Map([...nextByRoot].map(([k, set]) => [k, new Set(set)])),
			};
		};
		const task = refreshQueue.then(runRefresh, runRefresh);
		refreshQueue = task.then(() => undefined, () => undefined);
		return task;
	};
	const scheduleBackgroundRefresh = (): Promise<void> => {
		if (!coalescedBackgroundRefresh) {
			const scheduled = refreshQueue.then(async () => {
				coalescedBackgroundRefresh = undefined;
				await refreshAllowedPackages([]);
			});
			coalescedBackgroundRefresh = scheduled.catch(() => undefined);
		}
		return coalescedBackgroundRefresh;
	};
	const listDirEntries = async (directory: string): Promise<{ name: string; kind: 'file' | 'directory' | 'other' }[]> => {
		if (env.readDirectory) { return env.readDirectory(directory); }
		const entries = await readdir(directory, { withFileTypes: true });
		return entries.map(entry => ({
			name: entry.name,
			kind: entry.isDirectory() ? 'directory' : entry.isFile() ? 'file' : 'other',
		}));
	};
	const addChildDir = (childDirs: Map<string, Set<string>>, parentKey: string, childKey: string) => {
		let set = childDirs.get(parentKey);
		if (!set) { childDirs.set(parentKey, set = new Set<string>()); }
		set.add(childKey);
	};
	const scanBaseInto = async (base: string, snap: RunSnapshot, deletions?: ReadonlySet<string>) => {
		if (env.listFiles) {
			const raw = await env.listFiles(base);
			const normalized = Array.isArray(raw) ? { files: raw, complete: true, scannedDirs: undefined, childDirs: undefined, skippedDirs: undefined } : raw;
			const complete = normalized.complete ?? true;
			if (normalized.skippedDirs) {
				for (const d of normalized.skippedDirs) { snap.skippedDirs.add(memberKey(d)); }
			}
			if (normalized.childDirs) {
				for (const [parent, children] of Object.entries(normalized.childDirs)) {
					for (const child of children) { addChildDir(snap.childDirs, memberKey(parent), memberKey(child)); }
				}
			}
			if (normalized.scannedDirs) {
				for (const dir of normalized.scannedDirs) {
					const k = memberKey(dir);
					snap.scannedDirs.add(k);
					if (!snap.childDirs.has(k)) { snap.childDirs.set(k, new Set<string>()); }
				}
			} else if (complete) {
				const baseKey = memberKey(base);
				snap.scannedDirs.add(baseKey);
				if (!snap.childDirs.has(baseKey)) { snap.childDirs.set(baseKey, new Set<string>()); }
				for (const file of normalized.files) {
					let dir = paths.dirname(file);
					while (inRoot(base, dir, platform)) {
						const dk = memberKey(dir);
						snap.scannedDirs.add(dk);
						if (!snap.childDirs.has(dk)) { snap.childDirs.set(dk, new Set<string>()); }
						if (dk === baseKey || paths.dirname(dir) === dir) { break; }
						const parentDir = paths.dirname(dir);
						addChildDir(snap.childDirs, memberKey(parentDir), dk);
						dir = parentDir;
					}
				}
			}
			for (const d of ignoredScanDirs) { snap.skippedDirs.add(memberKey(paths.join(base, d))); }
			snap.skippedDirs.add(memberKey(paths.join(base, 'target', 'tz', 'kg')));
			for (const file of normalized.files) {
				if (!projectFile(file)) { continue; }
				const key = memberKey(file);
				snap.files.add(key);
				snap.rawFiles.set(key, file);
				if (!deletions || !isDeletedInSet(deletions, key)) { addKnownMember(key, file, false); }
			}
			return;
		}
		// If `base` itself is a declared dependency directory that does not exist yet (`E1032`), record its nearest
		// existing ancestor's listing so a directory/manifest moved into `base` later is recognized as newly created.
		let startBase = base;
		if (!await listDirEntries(base).then(() => true, err => !isMissingError(err))) {
			let anc = paths.dirname(base);
			while (anc !== startBase) {
				let entries;
				try { entries = await listDirEntries(anc); } catch (err) {
					if (isMissingError(err)) { startBase = anc; anc = paths.dirname(anc); continue; }
					return;
				}
				const ancKey = memberKey(anc);
				snap.scannedDirs.add(ancKey);
				if (!snap.childDirs.has(ancKey)) { snap.childDirs.set(ancKey, new Set<string>()); }
				for (const entry of entries) {
					if (entry.kind === 'directory') { addChildDir(snap.childDirs, ancKey, memberKey(paths.join(anc, entry.name))); }
				}
				return;
			}
			return;
		}
		let frontier: [string, number][] = [[base, 0]];
		let visited = 0;
		while (frontier.length && visited < 8192) {
			const batch = frontier.slice(0, Math.min(frontier.length, 64, 8192 - visited));
			frontier = frontier.slice(batch.length);
			visited += batch.length;
			const nextLevel = await Promise.all(batch.map(async ([directory, depth]) => {
				const dirKey = memberKey(directory);
				if (depth >= 32) {
					snap.skippedDirs.add(dirKey);
					return [] as [string, number][];
				}
				let entries;
				try { entries = await listDirEntries(directory); } catch { return [] as [string, number][]; }
				if (depth > 0 && entries.some(entry => entry.name.toLowerCase() === '.tsuzuri-kg')) {
					snap.skippedDirs.add(dirKey);
					return [] as [string, number][];
				}
				snap.scannedDirs.add(dirKey);
				if (!snap.childDirs.has(dirKey)) { snap.childDirs.set(dirKey, new Set<string>()); }
				const children: [string, number][] = [];
				for (const entry of entries) {
					const child = paths.join(directory, entry.name);
					const childKey = memberKey(child);
					if (entry.kind === 'directory') {
						addChildDir(snap.childDirs, dirKey, childKey);
						if (ignoredScanDirs.has(entry.name)) {
							snap.skippedDirs.add(childKey);
							continue;
						}
						if (entry.name.startsWith('.') && !([...allowedPackages].some(pkg => inRoot(child, pkg, platform)))) {
							snap.skippedDirs.add(childKey);
							continue;
						}
						children.push([child, depth + 1]);
					} else if (entry.kind === 'file' && projectFile(child) && affectsPackage(base, child, isAllowedPackage, platform)) {
						snap.files.add(childKey);
						snap.rawFiles.set(childKey, child);
						if (!deletions || !isDeletedInSet(deletions, childKey)) { addKnownMember(childKey, child, false); }
					}
				}
				return children;
			}));
			for (const children of nextLevel) { frontier.push(...children); }
		}
		for (const [unvisited] of frontier) { snap.skippedDirs.add(memberKey(unvisited)); }
	};
	const trace: string[] = [];
	const tracing = () => env.trace ?? (process.env.TSUZURI_TRACE_WORKFLOW === '1'
		|| vscode.workspace.getConfiguration('tsuzuri').get<boolean>('traceWorkflow', false));
	const recordTrace = (message: string) => {
		if (!tracing()) { return; }
		const line = `[workflow ${new Date().toISOString()}] ${message}`;
		if (trace.length >= 500) { trace.shift(); }
		trace.push(line);
		output.appendLine(line);
	};
	let clockFd: number | undefined;
	let clockDir: string | undefined;
	let clockPath: string | undefined;
	let clockSampleSeq = 0;
	/**
	 * Reads the file system's own modification-time clock so `begin` compares on the same clock as `stamped`: on Windows
	 * Server VMs, NTFS `LastWriteTime` can differ from V8's `Date.now()` by up to one 15.6 ms system-timer tick (G42).
	 * On Windows, NTFS is only guaranteed to commit `LastWriteTime` when the writing handle closes, so each Windows sample
	 * writes and closes an exclusively-created file inside a private `mkdtempSync` directory before reading `statSync`.
	 */
	const clockNow = (): number => {
		if (env.now) { return env.now(); }
		try {
			if (clockDir === undefined) {
				clockDir = mkdtempSync(path.join(os.tmpdir(), '.tsuzuri-clock-'));
			}
			if (platform === 'win32') {
				const samplePath = path.join(clockDir, `probe-${++clockSampleSeq}`);
				const fd = openSync(samplePath, fsConstants.O_CREAT | fsConstants.O_EXCL | fsConstants.O_WRONLY, 0o600);
				try {
					writeSync(fd, clockProbeByte, 0, 1);
				} finally {
					closeSync(fd);
				}
				try {
					return stampedFileTime(statSync(samplePath), platform);
				} finally {
					try { unlinkSync(samplePath); } catch { /* ignore */ }
				}
			}
			if (clockFd === undefined) {
				const target = path.join(clockDir, 'probe');
				clockFd = openSync(target, fsConstants.O_CREAT | fsConstants.O_EXCL | fsConstants.O_RDWR, 0o600);
				clockPath = target;
			}
			writeSync(clockFd, clockProbeByte, 0, 1, 0);
			return stampedFileTime(fstatSync(clockFd), platform);
		} catch {
			return Date.now();
		}
	};
	const diagnostics = vscode.languages.createDiagnosticCollection('tsuzuri-build');
	// A workspace folder bounds the roots of its files (G40 D1). This listener comes before those of testing and of the
	// language servers, which read the roots again.
	context.subscriptions.push(diagnostics, vscode.workspace.onDidChangeWorkspaceFolders(() => projectRoots.clear()));
	/** The result of each project root, until the project changes. */
	const roots = new Map<string, RootResult>();
	/**
	 * Currently existing project files known across workspace folders and tracked roots, used only to recognize deletions
	 * of explicit dependency directories (such as `.deps/lib`) after their marker file has already been unlinked. Deletion
	 * tombstones are retained only while an asynchronous scan is actively running and discarded immediately when it ends.
	 */
	const knownMembers = new Set<string>();
	const knownMembersByRoot = new Map<string, Set<string>>();
	const knownRawPaths = new Map<string, string>();
	const activeDeletedPaths = new Set<string>();
	const deletedAtSeq = new Map<string, number>();
	const activeScanDeletions = new Set<Set<string>>();
	const pendingScans = new Set<Promise<unknown>>();
	const inFlightRuns = new Set<WeakRef<RunStart>>();
	let observationSeq = 0;
	let deletionSeq = 0;
	const latestDeleteSeqFor = (targetPath: string): number => {
		let cur = paths.normalize(targetPath);
		let best = 0;
		for (;;) {
			const s = deletedAtSeq.get(memberKey(cur));
			if (s !== undefined && s > best) { best = s; }
			const parent = paths.dirname(cur);
			if (parent === cur) { return best; }
			cur = parent;
		}
	};
	const clearActiveDeletedForExisting = (key: string) => {
		activeDeletedPaths.delete(key);
		for (const deletedPath of [...activeDeletedPaths]) {
			if (inRoot(deletedPath, key, platform) || inRoot(key, deletedPath, platform)) {
				activeDeletedPaths.delete(deletedPath);
			}
		}
	};
	const addKnownMember = (key: string, rawPath: string, confirmAlive = true) => {
		knownMembers.add(key);
		knownRawPaths.set(key, rawPath);
		if (confirmAlive) { clearActiveDeletedForExisting(key); }
		for (const root of roots.keys()) {
			if (inRoot(root, rawPath, platform) && affectsPackage(root, rawPath, isAllowedForRoot(root), platform)) {
				let set = knownMembersByRoot.get(memberKey(root));
				if (!set) { knownMembersByRoot.set(memberKey(root), set = new Set<string>()); }
				set.add(key);
			}
		}
	};
	const trackScan = <T>(task: Promise<T>): Promise<T> => {
		pendingScans.add(task);
		void task.finally(() => pendingScans.delete(task));
		return task;
	};
	const hasMembersUnder = (members: ReadonlySet<string>, target: string): boolean => {
		const normalizedTarget = memberKey(target);
		if (members.has(normalizedTarget)) { return true; }
		for (const member of members) {
			if (inRoot(normalizedTarget, member, platform)) { return true; }
		}
		return false;
	};
	const removeMembersUnder = (members: Set<string>, target: string): void => {
		const normalizedTarget = memberKey(target);
		if (members.delete(normalizedTarget)) { knownRawPaths.delete(normalizedTarget); }
		for (const member of [...members]) {
			if (inRoot(normalizedTarget, member, platform)) {
				members.delete(member);
				knownRawPaths.delete(member);
			}
		}
	};
	const isDeletedInSet = (deletions: ReadonlySet<string>, key: string): boolean => {
		if (deletions.has(key)) { return true; }
		for (const deletedTarget of deletions) {
			if (inRoot(deletedTarget, key, platform)) { return true; }
		}
		return false;
	};
	const createEmptySnapshot = (seed?: RunSnapshot): RunSnapshot => ({
		files: new Set<string>(seed?.files),
		rawFiles: new Map<string, string>(seed?.rawFiles),
		scannedDirs: new Set<string>(seed?.scannedDirs),
		childDirs: new Map<string, Set<string>>([...(seed?.childDirs ?? [])].map(([k, v]) => [k, new Set<string>(v)])),
		skippedDirs: new Set<string>(seed?.skippedDirs),
		timesAtStart: new Map<string, number>(seed?.timesAtStart),
		sizesAtStart: new Map<string, number>(seed?.sizesAtStart),
		versionsAtStart: new Map<string, string>(seed?.versionsAtStart),
		capturedAtSeq: new Map<string, number>(seed?.capturedAtSeq),
	});
	const recordSnapshotStamps = async (snap: RunSnapshot) => {
		const entries = [...snap.rawFiles.entries()];
		// Bound concurrency to 8 so fingerprinting never holds 64 buffers in memory at once, while capturing a content
		// baseline for every file in `snap` (even files > 5s older than the clock probe) to catch restored-mtime rewrites.
		for (let i = 0; i < entries.length; i += 8) {
			const slice = entries.slice(i, i + 8);
			await Promise.all(slice.map(async ([key, rawPath]) => {
				if (snap.timesAtStart.has(key)) { return; }
				snap.capturedAtSeq.set(key, ++observationSeq);
				const delAt = deletionSeq;
				const info = await statFile(rawPath).catch(() => undefined);
				if (!info) { return; }
				if (deletionSeq === delAt) { clearActiveDeletedForExisting(key); }
				snap.timesAtStart.set(key, stampedFileTime(info, platform));
				if (typeof info.size === 'number') { snap.sizesAtStart.set(key, info.size); }
				const ver = await readFileVersion(rawPath);
				if (ver !== undefined) { snap.versionsAtStart.set(key, ver); }
			}));
		}
	};
	const removeSnapshotSubtree = (snap: RunSnapshot, target: string) => {
		const normalized = paths.normalize(target);
		const targetKey = memberKey(normalized);
		const parentKey = memberKey(paths.dirname(normalized));
		snap.childDirs.get(parentKey)?.delete(targetKey);
		for (const k of [...snap.files]) {
			if (k === targetKey || inRoot(targetKey, k, platform)) {
				snap.files.delete(k);
				snap.rawFiles.delete(k);
				snap.timesAtStart.delete(k);
				snap.sizesAtStart.delete(k);
				snap.versionsAtStart.delete(k);
				snap.capturedAtSeq.delete(k);
			}
		}
		for (const d of [...snap.scannedDirs]) {
			if (d === targetKey || inRoot(targetKey, d, platform)) {
				snap.scannedDirs.delete(d);
				snap.childDirs.delete(d);
			}
		}
		for (const d of [...snap.skippedDirs]) {
			if (d === targetKey || inRoot(targetKey, d, platform)) { snap.skippedDirs.delete(d); }
		}
	};
	const upsertSnapshotEntry = (snap: RunSnapshot, folder: string, file: string, time: number, size: number | undefined, version: string | undefined, seq: number) => {
		const normalizedFile = paths.normalize(file);
		const key = memberKey(normalizedFile);
		if ((snap.capturedAtSeq.get(key) ?? 0) > seq || latestDeleteSeqFor(normalizedFile) > seq) { return; }
		snap.files.add(key);
		snap.rawFiles.set(key, normalizedFile);
		snap.timesAtStart.set(key, time);
		if (typeof size === 'number') { snap.sizesAtStart.set(key, size); } else { snap.sizesAtStart.delete(key); }
		if (version !== undefined) { snap.versionsAtStart.set(key, version); } else { snap.versionsAtStart.delete(key); }
		snap.capturedAtSeq.set(key, seq);
		const folderKey = memberKey(folder);
		let dir = paths.dirname(normalizedFile);
		while (inRoot(folder, dir, platform)) {
			const dk = memberKey(dir);
			snap.scannedDirs.add(dk);
			if (!snap.childDirs.has(dk)) { snap.childDirs.set(dk, new Set<string>()); }
			if (dk === folderKey || paths.dirname(dir) === dir) { break; }
			const parentDir = paths.dirname(dir);
			addChildDir(snap.childDirs, memberKey(parentDir), dk);
			dir = parentDir;
		}
	};
	const mergeSnapshotSubtrees = (target: RunSnapshot, source: RunSnapshot, bases: readonly string[], scanStartSeq: number) => {
		for (const base of bases) {
			const normalizedBase = paths.normalize(base);
			const baseKey = memberKey(normalizedBase);
			for (const k of [...target.files]) {
				if ((k === baseKey || inRoot(baseKey, k, platform)) && !source.files.has(k) && (target.capturedAtSeq.get(k) ?? 0) < scanStartSeq) {
					target.files.delete(k);
					target.rawFiles.delete(k);
					target.timesAtStart.delete(k);
					target.sizesAtStart.delete(k);
					target.versionsAtStart.delete(k);
					target.capturedAtSeq.delete(k);
				}
			}
			for (const d of [...target.scannedDirs]) {
				if ((d === baseKey || inRoot(baseKey, d, platform)) && !source.scannedDirs.has(d)) {
					target.scannedDirs.delete(d);
					target.childDirs.delete(d);
				}
			}
			for (const d of [...target.skippedDirs]) {
				if ((d === baseKey || inRoot(baseKey, d, platform)) && !source.skippedDirs.has(d)) {
					target.skippedDirs.delete(d);
				}
			}
		}
		for (const d of source.scannedDirs) {
			if ((deletedAtSeq.get(d) ?? 0) > scanStartSeq) { continue; }
			target.scannedDirs.add(d);
			if (!target.childDirs.has(d)) { target.childDirs.set(d, new Set<string>()); }
		}
		for (const [d, children] of source.childDirs) {
			if ((deletedAtSeq.get(d) ?? 0) > scanStartSeq) { continue; }
			let set = target.childDirs.get(d);
			if (!set) { target.childDirs.set(d, set = new Set<string>()); }
			for (const c of children) {
				if ((deletedAtSeq.get(c) ?? 0) <= scanStartSeq) { set.add(c); }
			}
		}
		for (const base of bases) {
			const normalizedBase = paths.normalize(base);
			const baseKey = memberKey(normalizedBase);
			const parentKey = memberKey(paths.dirname(normalizedBase));
			if (parentKey !== baseKey && target.scannedDirs.has(parentKey) && source.scannedDirs.has(baseKey)) {
				addChildDir(target.childDirs, parentKey, baseKey);
			}
		}
		for (const d of source.skippedDirs) { target.skippedDirs.add(d); }
		for (const k of source.files) {
			const raw = source.rawFiles.get(k) ?? k;
			const sq = source.capturedAtSeq.get(k) ?? scanStartSeq;
			if ((target.capturedAtSeq.get(k) ?? 0) > sq || latestDeleteSeqFor(raw) > sq) { continue; }
			target.files.add(k);
			target.rawFiles.set(k, raw);
			const t = source.timesAtStart.get(k);
			if (t !== undefined) { target.timesAtStart.set(k, t); }
			const sz = source.sizesAtStart.get(k);
			if (sz !== undefined) { target.sizesAtStart.set(k, sz); }
			const v = source.versionsAtStart.get(k);
			if (v !== undefined) { target.versionsAtStart.set(k, v); }
			target.capturedAtSeq.set(k, sq);
		}
	};
	const scanTrees = (bases: readonly string[], seed?: RunSnapshot): Promise<RunSnapshot> => {
		const uniqueBases: string[] = [];
		const seen = new Set<string>();
		for (const base of bases) {
			const key = memberKey(base);
			if (!seen.has(key)) { seen.add(key); uniqueBases.push(base); }
		}
		const deletionsDuringScan = new Set<string>();
		activeScanDeletions.add(deletionsDuringScan);
		return trackScan((async () => {
			try {
				const snap = createEmptySnapshot(seed);
				await Promise.all(uniqueBases.map(base => scanBaseInto(base, snap, deletionsDuringScan)));
				return snap;
			} finally {
				activeScanDeletions.delete(deletionsDuringScan);
			}
		})());
	};
	const isCoveredBySnapshot = (snapshot: RunSnapshot | undefined, file: string): boolean => {
		if (!snapshot) { return false; }
		const normalizedFile = paths.normalize(file);
		const key = memberKey(normalizedFile);
		// A listed file whose baseline `stat` failed (`!timesAtStart.has(key)`) is treated as uncovered so timestamp fallback applies.
		if (snapshot.files.has(key)) { return snapshot.timesAtStart.has(key); }
		let current = paths.dirname(normalizedFile);
		let prevChildKey: string | undefined;
		for (;;) {
			const curKey = memberKey(current);
			if (snapshot.skippedDirs.has(curKey)) { return false; }
			if (snapshot.scannedDirs.has(curKey)) {
				if (prevChildKey === undefined) { return true; }
				const children = snapshot.childDirs.get(curKey);
				return children !== undefined && !children.has(prevChildKey);
			}
			const parent = paths.dirname(current);
			if (parent === current) { return false; }
			prevChildKey = curKey;
			current = parent;
		}
	};
	const isNewlyCreatedAfterSnapshot = (snapshot: RunSnapshot | undefined, file: string): boolean => {
		if (!snapshot) { return false; }
		const normalizedFile = paths.normalize(file);
		let current = paths.dirname(normalizedFile);
		let prevChildKey: string | undefined;
		for (;;) {
			const curKey = memberKey(current);
			if (snapshot.skippedDirs.has(curKey)) { return false; }
			if (snapshot.scannedDirs.has(curKey)) {
				if (prevChildKey === undefined) {
					return !snapshot.files.has(memberKey(normalizedFile));
				}
				const children = snapshot.childDirs.get(curKey);
				// If `prevChildKey` did not exist when `current` was listed, the parent folder itself was newly created/moved in.
				// If `prevChildKey` did exist in `children` (yet was not in `scannedDirs`), that folder was unreadable/unscanned.
				return children !== undefined && !children.has(prevChildKey);
			}
			const parent = paths.dirname(current);
			if (parent === current) { return false; }
			prevChildKey = curKey;
			current = parent;
		}
	};
	/**
	 * Evaluates whether `event` represents a change relative to `snap` on the file's own volume:
	 * - file known to be absent from `snap` (whether reported as `create` or `change`) -> changed;
	 * - timestamp or byte size differs from `snap` (newer write OR older in-place restore!) -> changed;
	 * - timestamp matches `snap.timesAtStart` -> changed iff content `version` differs from `snap.versionsAtStart`.
	 */
	const changedAgainstSnapshot = (snap: RunSnapshot, event: WriteEventRecord): boolean => {
		const key = memberKey(event.file);
		if (isNewlyCreatedAfterSnapshot(snap, event.file)) { return true; }
		const prevTime = snap.timesAtStart.get(key);
		if (prevTime === undefined) { return false; }
		if (event.time !== prevTime) { return true; }
		const prevSize = snap.sizesAtStart.get(key);
		if (prevSize !== undefined && event.size !== undefined && event.size !== prevSize) { return true; }
		if (event.version !== undefined) {
			const baseVer = snap.versionsAtStart.get(key);
			if (baseVer !== undefined && baseVer !== event.version) { return true; }
		}
		return false;
	};
	/**
	 * Evaluates an outside-root write against the freshly-scanned `freshSnap` (`allForSeeds`) when covered there, or else
	 * against the incrementally maintained `workspaceSnapshot` (`fullSnap`) without putting a workspace-wide scan on every
	 * run's startup path.
	 */
	const outsideChangedAgainstSnapshot = (fullSnap: RunSnapshot, freshSnap: RunSnapshot | undefined, boundaryTime: number, event: WriteEventRecord): boolean => {
		if (freshSnap && isCoveredBySnapshot(freshSnap, event.file)) {
			return changedAgainstSnapshot(freshSnap, event);
		}
		const key = memberKey(event.file);
		const prevTime = fullSnap.timesAtStart.get(key);
		if (prevTime !== undefined) {
			const prevSize = fullSnap.sizesAtStart.get(key);
			const prevVer = fullSnap.versionsAtStart.get(key);
			const sizeSame = prevSize === undefined || event.size === undefined || prevSize === event.size;
			const verSame = prevVer === undefined || event.version === undefined || prevVer === event.version;
			if (event.time === prevTime) { return !sizeSame || !verSame; }
			if (event.time < prevTime) { return true; }
			return event.time > boundaryTime;
		}
		const latestMeta = Math.trunc(
			platform === 'win32' && event.kind !== 'create'
				? (event.rawMtimeMs ?? event.time)
				: Math.max(event.rawMtimeMs ?? event.time, event.rawCtimeMs ?? event.time),
		);
		return latestMeta > boundaryTime;
	};
	const containingScope = (file: string): string | undefined => {
		const folder = vscode.workspace.getWorkspaceFolder(vscode.Uri.file(file))?.uri.fsPath;
		if (folder) { return folder; }
		let best: string | undefined;
		for (const root of roots.keys()) {
			if (inRoot(root, file, platform) && (!best || root.length > best.length)) { best = root; }
		}
		return best;
	};
	function pruneDisallowedKnownMembers() {
		for (const key of [...knownMembers]) {
			const raw = knownRawPaths.get(key) ?? key;
			const scope = containingScope(raw);
			if (scope && !affectsPackage(scope, raw, isAllowedPackage, platform)) {
				knownMembers.delete(key);
				knownRawPaths.delete(key);
			}
		}
		for (const [rootKey, rootSet] of knownMembersByRoot) {
			const rootRaw = [...roots.keys()].find(r => memberKey(r) === rootKey);
			if (!rootRaw) {
				knownMembersByRoot.delete(rootKey);
				continue;
			}
			for (const key of [...rootSet]) {
				const raw = knownRawPaths.get(key) ?? key;
				if (!affectsPackage(rootRaw, raw, isAllowedForRoot(rootRaw), platform)) {
					rootSet.delete(key);
				}
			}
		}
	}
	const workspaceSnapshot = createEmptySnapshot();
	const dirtyWorkspaceFiles = new Map<string, number>();
	let dirtyFlushChain: Promise<void> = Promise.resolve();
	const initFolders = (vscode.workspace.workspaceFolders ?? []).map(folder => folder.uri.fsPath);
	const initStartSeq = ++observationSeq;
	const workspaceInitPromise = trackScan(refreshAllowedPackages([])
		.then(() => scanTrees(initFolders))
		.then(async snap => {
			await recordSnapshotStamps(snap);
			mergeSnapshotSubtrees(workspaceSnapshot, snap, initFolders, initStartSeq);
		}));
	/**
	 * Numbers every change. A run keeps the number reached at its saveAll (`epoch`), and a change numbered after it in
	 * its root (or outside it, for a result there) makes its result stale.
	 */
	let changes = 0;
	/** The number of the last removal of each root's workspace folder, so a run that started before it shows nothing. */
	const removed = new Map<string, number>();
	/**
	 * Classifies and invalidates every root affected by deleting `file` BEFORE mutating `knownMembers`, deduplicating
	 * duplicate notifications across per-root and workspace watchers until the path is recreated.
	 */
	function deleted(uri: vscode.Uri) {
		const file = uri.fsPath;
		const deletedKey = memberKey(file);
		if (activeDeletedPaths.has(deletedKey)) { return; }
		if (activeDeletedPaths.size >= 1024) {
			const oldest = activeDeletedPaths.values().next().value;
			if (oldest) { activeDeletedPaths.delete(oldest); }
		}
		deletionSeq++;
		activeDeletedPaths.add(deletedKey);
		if (deletedAtSeq.size >= 2048) {
			const oldest = deletedAtSeq.keys().next().value;
			if (oldest) { deletedAtSeq.delete(oldest); }
		}
		deletedAtSeq.set(deletedKey, ++observationSeq);
		const scope = containingScope(file);
		const hadKnownAny = hasMembersUnder(knownMembers, file);
		const relevantOutside = hadKnownAny || (scope
			? affectsPackage(scope, file, isAllowedPackage, platform)
			: affectsRoot(paths.dirname(file), file, platform));
		for (const [root, state] of roots) {
			if (inRoot(root, file, platform)) {
				const hadKnownForRoot = hasMembersUnder(knownMembersByRoot.get(memberKey(root)) ?? emptyMemberSet, file);
				if (hadKnownForRoot || affectsPackage(root, file, isAllowedForRoot(root), platform)) {
					state.changed = ++changes;
					state.changedBy = `delete:${file}`;
					clear(root, state, `delete-in-root file=${file} epoch=${state.changed}`);
				}
			} else if (relevantOutside) {
				changedOutside(root, state, `delete:${file}`);
			}
		}
		for (const activeDeletions of activeScanDeletions) { activeDeletions.add(deletedKey); }
		removeSnapshotSubtree(workspaceSnapshot, file);
		dirtyWorkspaceFiles.delete(paths.normalize(file));
		removeMembersUnder(knownMembers, file);
		for (const rootSet of knownMembersByRoot.values()) { removeMembersUnder(rootSet, file); }
		if (paths.basename(file).toLowerCase() === 'tsuzuri.toml') {
			void trackScan(scheduleBackgroundRefresh());
		}
	}
	function rootState(root: string, refresh = true): RootResult {
		let state = roots.get(root);
		if (!state) {
			allowedPackages.add(memberKey(root));
			if (!allowedByRoot.has(memberKey(root))) { allowedByRoot.set(memberKey(root), new Set([memberKey(root)])); }
			const created: RootResult = {
				uris: [], external: false, shown: -Infinity, changed: changes, outside: changes, written: -Infinity, writtenOutside: -Infinity,
				// Every deletion under the root (a folder that is deleted or moved arrives as one event of the folder), and the
				// sources created or written under it, which the workspace's watcher misses for a root outside the workspace
				// folders (`tsuzuri.projectPath`, an absolute `project` of a debug configuration).
				watcher: vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(root, '**')),
			};
			if (refresh) {
				void trackScan(refreshAllowedPackages([root]).then(async res => {
					const scanSeq = ++observationSeq;
					const snap = await scanTrees(res.allForSeeds);
					await recordSnapshotStamps(snap);
					mergeSnapshotSubtrees(workspaceSnapshot, snap, res.allForSeeds, scanSeq);
				}));
			}
			created.watcher.onDidDelete(deleted);
			const onWrite = (kind: 'create' | 'change') => (uri: vscode.Uri) => {
				clearActiveDeletedForExisting(memberKey(uri.fsPath));
				if (!projectFile(uri.fsPath)) { return; }
				const check = async () => {
					if (paths.basename(uri.fsPath).toLowerCase() === 'tsuzuri.toml') { await scheduleBackgroundRefresh(); }
					if (affectsPackage(root, uri.fsPath, isAllowedPackage, platform)) { stamped(uri, kind); }
				};
				void check();
			};
			created.watcher.onDidCreate(onWrite('create'));
			created.watcher.onDidChange(onWrite('change'));
			roots.set(root, state = created);
		}
		return state;
	}
	function clear(root: string, state: RootResult, reason?: string) {
		if (reason && state.uris.length) {
			recordTrace(`clear root=${root} uris=${state.uris.length} external=${state.external} shown=${state.shown} reason=${reason}`);
		}
		for (const uri of state.uris) { diagnostics.delete(uri); }
		state.uris = [];
		state.external = false;
		state.shownSnapshot = undefined;
		state.shownFreshSnapshot = undefined;
	}
	/** A change outside the root, which every source outside the root can cause in a result there (G39 spec 3). */
	function changedOutside(root: string, state: RootResult, by: string) {
		state.outside = ++changes;
		state.outsideBy = by;
		if (state.external) { clear(root, state, `outside ${by} epoch=${state.outside}`); }
	}
	/**
	 * An edit of `file` in the editor (G39 spec 3) changes the roots that contain it, and when it is a Tsuzuri source, also
	 * the results of the other roots that point outside their root.
	 */
	function edited(file: string, source: boolean) {
		clearActiveDeletedForExisting(memberKey(file));
		if (projectFile(file) && vscode.workspace.getWorkspaceFolder(vscode.Uri.file(file))) {
			dirtyWorkspaceFiles.set(paths.normalize(file), ++observationSeq);
		}
		for (const [root, state] of roots) {
			if (inRoot(root, file, platform)) {
				state.changed = ++changes;
				state.changedBy = `edit:${file}`;
				clear(root, state, `edit-in-root file=${file} epoch=${state.changed}`);
			} else if (source) { changedOutside(root, state, `edit:${file}`); }
		}
	}
	/**
	 * Invalidates in-flight and shown results by advancing change epochs (rather than fabricating a future write time) when
	 * `stat` fails with a non-missing error (`EACCES`), applying root-specific exclusions before advancing `state.changed`.
	 */
	function unclassifiedWrite(file: string, detail: string) {
		const scope = containingScope(file);
		const relevantOutside = scope
			? affectsPackage(scope, file, isAllowedPackage, platform)
			: affectsRoot(paths.dirname(file), file, platform);
		for (const [root, state] of roots) {
			if (inRoot(root, file, platform)) {
				if (!affectsPackage(root, file, isAllowedForRoot(root), platform)) { continue; }
				state.changed = ++changes;
				state.changedBy = `${file} (${detail})`;
				clear(root, state, `stat-error-in-root file=${file} (${detail}) epoch=${state.changed}`);
			} else if (relevantOutside) {
				changedOutside(root, state, `${file} (${detail})`);
			}
		}
	}
	function written(file: string, time: number, detail: string, kind: 'create' | 'change' = 'change', version?: string, size?: number, rawMtimeMs?: number, rawCtimeMs?: number) {
		const key = memberKey(file);
		addKnownMember(key, file);
		const event: WriteEventRecord = { file, time, rawMtimeMs, rawCtimeMs, size, kind, version, completedSeq: ++observationSeq, detail };
		const wsFolder = vscode.workspace.getWorkspaceFolder(vscode.Uri.file(file))?.uri.fsPath;
		if (wsFolder && projectFile(file) && affectsPackage(wsFolder, file, isAllowedPackage, platform)) {
			upsertSnapshotEntry(workspaceSnapshot, wsFolder, file, time, size, version, event.completedSeq);
			const norm = paths.normalize(file);
			const dirtySeq = dirtyWorkspaceFiles.get(norm);
			if (dirtySeq !== undefined && dirtySeq <= event.completedSeq) { dirtyWorkspaceFiles.delete(norm); }
		}
		for (const ref of [...inFlightRuns]) {
			const run = ref.deref();
			if (!run) {
				inFlightRuns.delete(ref);
				continue;
			}
			run.writeEvents?.push(event);
		}
		for (const [root, state] of roots) {
			if (inRoot(root, file, platform)) {
				if (!affectsPackage(root, file, isAllowedForRoot(root), platform)) { continue; }
				if (state.shownSnapshot && isCoveredBySnapshot(state.shownSnapshot, file)) {
					if (changedAgainstSnapshot(state.shownSnapshot, event)) {
						clear(root, state, `snapshot-write-in-root file=${file} time=${time} (${detail})`);
					}
					continue;
				}
				if (time >= state.written) { state.written = time; state.writtenBy = `${file} (${detail})`; }
				if (time > state.shown) { clear(root, state, `write-in-root file=${file} time=${time} (${detail}) shown=${state.shown}`); }
			} else {
				if (state.external && state.shownSnapshot) {
					if (outsideChangedAgainstSnapshot(state.shownSnapshot, state.shownFreshSnapshot, state.shown, event)) {
						clear(root, state, `snapshot-write-outside file=${file} time=${time} (${detail})`);
					}
					continue;
				}
				if (time >= state.writtenOutside) { state.writtenOutside = time; state.writtenOutsideBy = `${file} (${detail})`; }
				if (state.external && time > state.shown) {
					clear(root, state, `write-outside file=${file} time=${time} (${detail}) shown=${state.shown}`);
				}
			}
		}
	}
	/**
	 * Synchronously registers `initialRoots` and records the save-time change counter (`epoch`) right after `saveAll(false)`
	 * before any asynchronous root discovery (`refreshRoots`), then `prepare` snapshots the selected roots before compilation.
	 */
	function markStart(initialRoots: readonly string[] = []): RunStart {
		for (const root of initialRoots) { rootState(root, false); }
		const run: RunStart = { epoch: changes, started: clockNow(), writeEvents: [] };
		for (const ref of [...inFlightRuns]) {
			if (!ref.deref()) { inFlightRuns.delete(ref); }
		}
		if (inFlightRuns.size >= 64) {
			const oldest = inFlightRuns.values().next().value;
			if (oldest) { inFlightRuns.delete(oldest); }
		}
		inFlightRuns.add(new WeakRef(run));
		return run;
	}
	const flushDirtyWorkspaceFiles = (skipBases: readonly string[]): Promise<void> => {
		const run = async () => {
			if (!dirtyWorkspaceFiles.size) { return; }
			const pending = [...dirtyWorkspaceFiles.entries()];
			await Promise.all(pending.map(async ([dirtyFile, markSeq]) => {
				if (skipBases.some(base => inRoot(base, dirtyFile, platform))) {
					if (dirtyWorkspaceFiles.get(dirtyFile) === markSeq) { dirtyWorkspaceFiles.delete(dirtyFile); }
					return;
				}
				const wsFolder = vscode.workspace.getWorkspaceFolder(vscode.Uri.file(dirtyFile))?.uri.fsPath;
				if (!wsFolder || !projectFile(dirtyFile) || !affectsPackage(wsFolder, dirtyFile, isAllowedPackage, platform)) {
					if (dirtyWorkspaceFiles.get(dirtyFile) === markSeq) { dirtyWorkspaceFiles.delete(dirtyFile); }
					return;
				}
				const seq = ++observationSeq;
				const info = await statFile(dirtyFile).catch(() => undefined);
				if (!info) {
					removeSnapshotSubtree(workspaceSnapshot, dirtyFile);
					if (dirtyWorkspaceFiles.get(dirtyFile) === markSeq) { dirtyWorkspaceFiles.delete(dirtyFile); }
					return;
				}
				const verRes = await readFileVersionResult(dirtyFile);
				if (verRes.kind === 'missing' || latestDeleteSeqFor(dirtyFile) > seq) { return; }
				upsertSnapshotEntry(workspaceSnapshot, wsFolder, dirtyFile, stampedFileTime(info, platform), info.size, verRes.kind === 'ok' ? verRes.version : undefined, seq);
				if (dirtyWorkspaceFiles.get(dirtyFile) === markSeq) { dirtyWorkspaceFiles.delete(dirtyFile); }
			}));
		};
		const task = dirtyFlushChain.then(run, run);
		dirtyFlushChain = task.then(() => undefined, () => undefined);
		return task;
	};
	/**
	 * Establishes per-file timestamps and content versions for `selectedRoots` and their transitive path dependencies
	 * (`allForSeeds`) BEFORE compiler discovery/compilation starts, reusing the incrementally maintained `workspaceSnapshot`
	 * for sibling workspace folders instead of putting a workspace-wide scan on every run's startup path.
	 */
	async function prepare(selectedRoots: readonly string[], mark: RunStart = markStart(selectedRoots)): Promise<RunStart> {
		for (const root of selectedRoots) { rootState(root, false); }
		const { allForSeeds, depsByRoot, perRootAllowed } = await refreshAllowedPackages(selectedRoots);
		const scanStartSeq = ++observationSeq;
		const rootSnapshot = await scanTrees(allForSeeds);
		await recordSnapshotStamps(rootSnapshot);
		const hasExternalDeps = selectedRoots.some(root =>
			(depsByRoot.get(memberKey(root)) ?? []).some(dep => !inRoot(root, dep, platform)));
		const wsFolders = (vscode.workspace.workspaceFolders ?? []).map(folder => folder.uri.fsPath);
		if (hasExternalDeps && wsFolders.length) {
			await workspaceInitPromise;
			await flushDirtyWorkspaceFiles(allForSeeds);
		}
		mergeSnapshotSubtrees(workspaceSnapshot, rootSnapshot, allForSeeds, scanStartSeq);
		const fullSnapshot = hasExternalDeps && wsFolders.length
			? createEmptySnapshot(workspaceSnapshot)
			: rootSnapshot;
		const boundary = Math.max(mark.started, clockNow());
		mark.started = boundary;
		mark.rootSnapshot = rootSnapshot;
		mark.fullSnapshot = fullSnapshot;
		mark.allowedByRoot = perRootAllowed;
		if (mark.writeEvents?.length) {
			// Reconcile watcher observations that arrived during `prepare` in capture order per file: observations completed
			// strictly before `recordSnapshotStamps` began reading that file were superseded by the snapshot; among later
			// observations for the same file, keep the latest observation in capture order if it differs from the snapshot.
			const latestByFile = new Map<string, WriteEventRecord>();
			for (const ev of mark.writeEvents) {
				const k = memberKey(ev.file);
				const capturedSeq = fullSnapshot.capturedAtSeq.get(k);
				if (capturedSeq !== undefined && ev.completedSeq < capturedSeq) { continue; }
				latestByFile.set(k, ev);
			}
			mark.writeEvents = [...latestByFile.values()].filter(ev =>
				isCoveredBySnapshot(rootSnapshot, ev.file)
					? changedAgainstSnapshot(rootSnapshot, ev)
					: outsideChangedAgainstSnapshot(fullSnapshot, rootSnapshot, boundary, ev));
		}
		recordTrace(`begin roots=[${selectedRoots.join(', ')}] epoch=${mark.epoch} started=${mark.started} wall=${Date.now()}`);
		return mark;
	}
	function begin(startedRoots: readonly string[]): Promise<RunStart> {
		return prepare(startedRoots, markStart(startedRoots));
	}
	/**
	 * Starts following the changes of `root`, a root of a run that found it after its start. The edits and deletions
	 * before a root is followed are not recorded for it, so a new root starts at the number of the last change anywhere:
	 * a run that started before that change shows no result in it (an unrelated change only hides a result early).
	 */
	function track(root: string) { rootState(root); }
	// VS Code 1.103 on macOS can report the saveAll before a run as a creation, so an existing file's creation counts by
	// the file's snapshot like a change, while a path newly added after `begin` counts immediately via its run snapshot.
	// On POSIX, the status change time is new after a move, which keeps the modification time; on Windows, NTFS ChangeTime
	// advances on metadata updates without content changes (G42), so `stampedFileTime` uses `mtimeMs`.
	// A delayed event for a file that was already deleted (`ENOENT`/`ENOTDIR`) is ignored: `onDidDelete` already counted
	// the deletion when it happened, and fabricating `now` here would invalidate a later run (G42).
	const stamped = (uri: vscode.Uri, kind: 'create' | 'change') => {
		const startSeq = ++observationSeq;
		void statFile(uri.fsPath).then(
			async info => {
				const time = stampedFileTime(info, platform);
				const verRes = await readFileVersionResult(uri.fsPath);
				if (verRes.kind === 'missing' || latestDeleteSeqFor(uri.fsPath) > startSeq) {
					recordTrace(`stat-missing file=${uri.fsPath} code=deleted-during-read`);
					return;
				}
				written(uri.fsPath, time, `mtimeMs=${info.mtimeMs} ctimeMs=${info.ctimeMs}`, kind, verRes.kind === 'ok' ? verRes.version : undefined, info.size, info.mtimeMs, info.ctimeMs);
			},
			error => {
				const code = (error as NodeJS.ErrnoException)?.code ?? String(error);
				if (isMissingError(error)) {
					recordTrace(`stat-missing file=${uri.fsPath} code=${code}`);
					return;
				}
				recordTrace(`stat-error file=${uri.fsPath} code=${code}`);
				unclassifiedWrite(uri.fsPath, `stat-error=${code}`);
			},
		);
	};
	const watchSource = (kind: 'create' | 'change') => (uri: vscode.Uri) => {
		clearActiveDeletedForExisting(memberKey(uri.fsPath));
		const check = async () => {
			if (paths.basename(uri.fsPath).toLowerCase() === 'tsuzuri.toml') { await scheduleBackgroundRefresh(); }
			const folder = vscode.workspace.getWorkspaceFolder(uri)?.uri.fsPath;
			if (folder && !affectsPackage(folder, uri.fsPath, isAllowedPackage, platform)) { return; }
			stamped(uri, kind);
		};
		void check();
	};
	const sources = vscode.workspace.createFileSystemWatcher(`**/${sourceFiles}`);
	// Each root's own watcher sees the deletions under it; this one sees those outside it, where a path dependency's
	// deleted folder also arrives as one event, and clears deletion tombstones when non-source folders are recreated.
	const removals = vscode.workspace.createFileSystemWatcher('**', false, true, false);
	context.subscriptions.push(sources, sources.onDidCreate(watchSource('create')), sources.onDidChange(watchSource('change')), removals,
		removals.onDidCreate(uri => clearActiveDeletedForExisting(memberKey(uri.fsPath))),
		removals.onDidDelete(deleted),
		vscode.workspace.onDidChangeTextDocument(event => {
			const document = event.document.uri;
			if (event.contentChanges.length && document.scheme === 'file') { edited(document.fsPath, projectFile(document.fsPath)); }
		}),
		...(typeof vscode.workspace.onDidSaveTextDocument === 'function'
			? [vscode.workspace.onDidSaveTextDocument(document => {
				if (document.uri.scheme === 'file' && projectFile(document.uri.fsPath) && vscode.workspace.getWorkspaceFolder(document.uri)) {
					dirtyWorkspaceFiles.set(paths.normalize(document.uri.fsPath), ++observationSeq);
				}
			})]
			: []),
		vscode.workspace.onDidChangeWorkspaceFolders(event => {
			for (const [root, state] of roots) {
				if (event.removed.some(folder => inRoot(folder.uri.fsPath, root, platform))) {
					removed.set(root, ++changes);
					clear(root, state, `workspace-folder-removed epoch=${changes}`);
					state.watcher.dispose();
					roots.delete(root);
					trackedSeedRoots.delete(memberKey(root));
				}
			}
			for (const folder of event.removed) {
				removeSnapshotSubtree(workspaceSnapshot, folder.uri.fsPath);
				removeMembersUnder(knownMembers, folder.uri.fsPath);
				for (const rootSet of knownMembersByRoot.values()) { removeMembersUnder(rootSet, folder.uri.fsPath); }
				for (const [key, raw] of [...trackedSeedRoots]) {
					if (inRoot(folder.uri.fsPath, raw, platform)) { trackedSeedRoots.delete(key); }
				}
			}
			if (event.added.length || event.removed.length) {
				const addedFolders = event.added.map(folder => folder.uri.fsPath);
				void trackScan(refreshAllowedPackages([]).then(async () => {
					if (!addedFolders.length) { return; }
					const addedSeq = ++observationSeq;
					const addedSnap = await scanTrees(addedFolders);
					await recordSnapshotStamps(addedSnap);
					mergeSnapshotSubtrees(workspaceSnapshot, addedSnap, addedFolders, addedSeq);
				}));
			}
		}),
		new vscode.Disposable(() => {
			for (const state of roots.values()) { state.watcher.dispose(); }
			if (clockFd !== undefined) {
				try { closeSync(clockFd); } catch { /* ignore */ }
				clockFd = undefined;
			}
			if (clockPath !== undefined) {
				try { unlinkSync(clockPath); } catch { /* ignore */ }
				clockPath = undefined;
			}
			if (clockDir !== undefined) {
				try { rmSync(clockDir, { recursive: true, force: true }); } catch { /* ignore */ }
				clockDir = undefined;
			}
		}),
	);
	let debuggerInstallation: PromiseLike<void> | undefined;
	async function ensureDebugger() {
		if (!supportsDebug()) {
			throw new Error('Source debugging is not yet available on Windows ARM64. Editing, checking, building, running, and testing are supported.');
		}
		if (!vscode.extensions.getExtension('vadimcn.vscode-lldb')) {
			const archive = vscode.Uri.joinPath(context.extensionUri, 'resources', 'codelldb.vsix').fsPath;
			const source = await exists(archive) ? vscode.Uri.file(archive) : 'vadimcn.vscode-lldb';
			debuggerInstallation ??= vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: 'Tsuzuri: Installing CodeLLDB' },
				async () => { await vscode.commands.executeCommand('workbench.extensions.installExtension', source); }).then(() => undefined);
			try { await debuggerInstallation; } finally { debuggerInstallation = undefined; }
		}
		let debuggerExtension = vscode.extensions.getExtension('vadimcn.vscode-lldb');
		if (!debuggerExtension) {
			await new Promise<void>(resolve => {
				let subscription: vscode.Disposable | undefined;
				let timeout: ReturnType<typeof setTimeout> | undefined;
				let settled = false;
				const finish = () => {
					if (settled) { return; }
					settled = true;
					if (timeout) { clearTimeout(timeout); }
					subscription?.dispose();
					resolve();
				};
				subscription = vscode.extensions.onDidChange(() => {
					if (vscode.extensions.getExtension('vadimcn.vscode-lldb')) { finish(); }
				});
				timeout = setTimeout(finish, 10000);
				debuggerExtension = vscode.extensions.getExtension('vadimcn.vscode-lldb');
				if (debuggerExtension) { finish(); }
			});
			debuggerExtension = vscode.extensions.getExtension('vadimcn.vscode-lldb');
		}
		if (!debuggerExtension) { throw new Error('CodeLLDB could not be installed. See Tsuzuri Output and retry Debug.'); }
		await debuggerExtension.activate();
	}

	/** Shows the diagnostics of the run of `root` that started at `start` in place of its previous result. */
	async function publishDiagnostics(root: string, text: string, start: RunStart) {
		const grouped = new Map<string, vscode.Diagnostic[]>();
		// The compiler names files by their canonical paths: verbatim on Windows, and with symbolic links resolved.
		const real = await realpath(root).catch(() => root);
		for (const record of jsonLines(text)) {
			if (typeof record.path !== 'string' || typeof record.message !== 'string') { continue; }
			const file = rootSpelling(root, real, paths.resolve(root, plainPath(record.path)), platform);
			let range = new vscode.Range(0, 0, 0, 0);
			try {
				const source = await readFile(file);
				const span = record.span as { start?: number; end?: number } | undefined;
				const from = sourcePosition(source, span?.start ?? 0);
				const to = sourcePosition(source, span?.end ?? span?.start ?? 0);
				range = new vscode.Range(from.line, from.character, to.line, to.character);
			} catch { /* A file that cannot be read keeps its diagnostic at the start. */ }
			const diagnostic = new vscode.Diagnostic(range, record.message,
				record.severity === 'warning' ? vscode.DiagnosticSeverity.Warning : vscode.DiagnosticSeverity.Error);
			diagnostic.source = 'Tsuzuri';
			diagnostic.code = typeof record.code === 'string' ? record.code : undefined;
			const entries = grouped.get(file) ?? [];
			entries.push(diagnostic);
			grouped.set(file, entries);
		}
		// A change since the run started makes its result stale (G39 spec 3). A result in a file outside the root depends
		// on every source outside the root, since any of them can cause it.
		const state = roots.get(root);
		const rootSnapshot = start.rootSnapshot;
		const fullSnapshot = start.fullSnapshot ?? rootSnapshot;
		const position = (item: vscode.Diagnostic) => ({
			code: typeof item.code === 'object' ? String(item.code.value) : item.code === undefined ? undefined : String(item.code),
			line: item.range.start.line, character: item.range.start.character,
		});
		const filtered: [vscode.Uri, vscode.Diagnostic[], boolean][] = [];
		for (const [file, entries] of grouped) {
			const uri = vscode.Uri.file(file);
			// The language server reports the front-end diagnostics as the user types, so the run adds only the others.
			const server = vscode.languages.getDiagnostics(uri).filter(item => item.source === 'tsuzuri').map(position);
			const added = entries.filter(entry => !reportedByServer(position(entry), server));
			if (added.length) { filtered.push([uri, added, !inRoot(root, file, platform)]); }
		}
		const external = filtered.some(([, , isOutside]) => isOutside) || [...grouped.keys()].some(file => !inRoot(root, file, platform));
		const rootAllowed = isAllowedForRoot(root, start.allowedByRoot);
		const inRootWriteChange = (start.writeEvents ?? []).find(ev => {
			if (!inRoot(root, ev.file, platform) || !affectsPackage(root, ev.file, rootAllowed, platform)) { return false; }
			if (rootSnapshot && isCoveredBySnapshot(rootSnapshot, ev.file)) { return changedAgainstSnapshot(rootSnapshot, ev); }
			return ev.time > start.started;
		});
		const outsideWriteChange = external ? (start.writeEvents ?? []).find(ev => {
			if (inRoot(root, ev.file, platform)) { return false; }
			if (fullSnapshot) { return outsideChangedAgainstSnapshot(fullSnapshot, rootSnapshot, start.started, ev); }
			return ev.time > start.started;
		}) : undefined;
		const fallbackUncoveredRoot = !rootSnapshot || !rootSnapshot.scannedDirs.has(memberKey(root));
		const fallbackUncoveredOutside = external && (!fullSnapshot || (vscode.workspace.workspaceFolders ?? []).some(f => !fullSnapshot.scannedDirs.has(memberKey(f.uri.fsPath))));
		const removedAt = removed.get(root) ?? 0;
		const dropReason = !state ? 'missing-root'
			: state.changed > start.epoch ? `changed(${state.changed}>${start.epoch} by ${state.changedBy ?? '?'})`
				: removedAt > start.epoch ? `removed(${removedAt}>${start.epoch})`
					: inRootWriteChange ? `write-in-root(${inRootWriteChange.file} ${inRootWriteChange.detail})`
						: fallbackUncoveredRoot && state.written > start.started ? `written(${state.written}>${start.started} by ${state.writtenBy ?? '?'})`
							: external && state.outside > start.epoch ? `outside(${state.outside}>${start.epoch} by ${state.outsideBy ?? '?'})`
								: outsideWriteChange ? `write-outside(${outsideWriteChange.file} ${outsideWriteChange.detail})`
									: fallbackUncoveredOutside && state.writtenOutside > start.started ? `writtenOutside(${state.writtenOutside}>${start.started} by ${state.writtenOutsideBy ?? '?'})`
										: undefined;
		if (!state || dropReason) {
			recordTrace(`drop root=${root} files=${grouped.size} external=${external} epoch=${start.epoch} started=${start.started} reason=${dropReason}`);
			return;
		}
		clear(root, state);
		state.shown = start.started;
		for (const [uri, candidate] of filtered) {
			const server = vscode.languages.getDiagnostics(uri).filter(item => item.source === 'tsuzuri').map(position);
			const added = candidate.filter(entry => !reportedByServer(position(entry), server));
			if (!added.length) { continue; }
			diagnostics.set(uri, added);
			state.uris.push(uri);
		}
		state.external = state.uris.length > 0 && external;
		state.shownSnapshot = state.uris.length ? (state.external ? fullSnapshot : rootSnapshot) : undefined;
		state.shownFreshSnapshot = state.uris.length ? rootSnapshot : undefined;
		recordTrace(`publish root=${root} uris=${state.uris.length} external=${state.external} epoch=${start.epoch} shown=${state.shown}`);
		// Ensure the file-system clock has advanced past `shown` before returning so any file written after this run
		// completes receives a timestamp strictly greater than `shown`, even when a fast failure took less than one OS tick.
		if (!env.now && state.uris.length) {
			const deadline = Date.now() + 30;
			while (clockNow() <= state.shown && Date.now() < deadline) {
				await new Promise(resolve => setTimeout(resolve, 2));
			}
		}
	}

	async function task(action: Action, root: string, definition?: vscode.TaskDefinition): Promise<vscode.Task> {
		const uri = vscode.Uri.file(root);
		const folder = vscode.workspace.getWorkspaceFolder(uri);
		const tools = await toolchain(context, uri);
		const settings = vscode.workspace.getConfiguration('tsuzuri', uri);
		const args = commandArguments(action, root, settings.get<number>('optimization', 3), settings.get<boolean>('denyWarnings', false));
		const env = Object.fromEntries(Object.entries(tools.env).filter((entry): entry is [string, string] => entry[1] !== undefined));
		// No problem matcher (G39 D3): VS Code keeps a matcher's markers until the next task, and the extension cannot clear
		// them. The terminal links the `path:line:column` of each diagnostic; `$tsuzuri` stays for users' tasks.json.
		const item = new vscode.Task(definition ?? { type: 'tsuzuri', action, project: root },
			folder ?? vscode.TaskScope.Workspace, `${action}: ${path.basename(root)}`, 'Tsuzuri',
			new vscode.ProcessExecution(tools.compiler, args, { cwd: root, env }), []);
		item.group = action === 'test' ? vscode.TaskGroup.Test : action === 'build' ? vscode.TaskGroup.Build : undefined;
		item.presentationOptions = { reveal: vscode.TaskRevealKind.Always, panel: vscode.TaskPanelKind.Dedicated, clear: true };
		return item;
	}

	context.subscriptions.push(vscode.tasks.registerTaskProvider('tsuzuri', {
		async provideTasks() {
			const tasks: vscode.Task[] = [];
			for (const folder of vscode.workspace.workspaceFolders ?? []) {
				const root = await projectFor(folder.uri);
				for (const action of ['build', 'check', 'run', 'test', 'debug', 'wasm'] as const) {
					tasks.push(await task(action, root));
				}
			}
			return tasks;
		},
		async resolveTask(unresolved) {
			const action = unresolved.definition.action;
			if (!['build', 'check', 'run', 'test', 'debug', 'wasm'].includes(action)) { return undefined; }
			const folder = typeof unresolved.scope === 'object' ? unresolved.scope : undefined;
			const root = unresolved.definition.project
				? path.resolve(folder?.uri.fsPath ?? '', unresolved.definition.project)
				: await projectFor(folder?.uri);
			return task(action, root, unresolved.definition);
		},
	}));

	for (const action of ['build', 'check', 'run', 'wasm'] as const) {
		context.subscriptions.push(vscode.commands.registerCommand(`tsuzuri.${action}`, async (resource?: vscode.Uri) => {
			try {
				if (!await vscode.workspace.saveAll(false)) { return; }
				return await vscode.tasks.executeTask(await task(action, await projectFor(resource)));
			} catch (error) { reportError(error, output); }
		}));
	}

	async function debugConfiguration(folder: vscode.WorkspaceFolder | undefined, configuration: vscode.DebugConfiguration,
		token: vscode.CancellationToken): Promise<vscode.DebugConfiguration | undefined> {
		try {
			await ensureDebugger();
			// The root is found before the saveAll, so that nothing waits between the saveAll and the start of the build.
			const root = configuration.project ? path.resolve(folder?.uri.fsPath ?? '', configuration.project)
				: await projectFor(folder?.uri);
			if (!await vscode.workspace.saveAll(false)) { return undefined; }
			const start = await begin([root]);
			const controller = new AbortController();
			const cancellation = token.onCancellationRequested(() => controller.abort());
			try {
				if (token.isCancellationRequested) { return undefined; }
				output.show(true);
				const result = await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: 'Tsuzuri: Building for Debug', cancellable: true },
					async (_progress, progressToken) => {
						const cancel = progressToken.onCancellationRequested(() => controller.abort());
						try {
							return await runCompiler(context, root, [...commandArguments('debug', root), '--json'], {
								signal: controller.signal, onOutput: text => output.append(text),
							});
						} finally { cancel.dispose(); }
					});
				await publishDiagnostics(root, result.stderr, start);
				if (result.code !== 0) { throw new Error('Tsuzuri debug build failed. See Problems and Tsuzuri Output.'); }
				if (controller.signal.aborted) { return undefined; }
			} finally { cancellation.dispose(); }
			const resolved: vscode.DebugConfiguration = {
				...configuration, ...lldbLaunch(outputPath(root, 'debug'), formatters(context), configuration), cwd: root,
				name: configuration.name || 'Debug Tsuzuri',
			};
			delete resolved.project;
			return resolved;
		} catch (error) { reportError(error, output); return undefined; }
	}
	const provider: vscode.DebugConfigurationProvider = {
		provideDebugConfigurations: () => supportsDebug() ? [{ type: 'tsuzuri', request: 'launch', name: 'Debug Tsuzuri' }] : [],
		resolveDebugConfiguration: debugConfiguration,
	};
	context.subscriptions.push(
		vscode.debug.registerDebugConfigurationProvider('tsuzuri', provider),
		vscode.debug.registerDebugConfigurationProvider('tsuzuri', provider, vscode.DebugConfigurationProviderTriggerKind.Dynamic),
		vscode.commands.registerCommand('tsuzuri.debug', async (resource?: vscode.Uri) => {
			try {
				const root = await projectFor(resource);
				return await vscode.debug.startDebugging(vscode.workspace.getWorkspaceFolder(vscode.Uri.file(root)),
					{ type: 'tsuzuri', request: 'launch', name: 'Debug Tsuzuri', project: root });
			} catch (error) { reportError(error, output); return false; }
		}),
		vscode.commands.registerCommand('tsuzuri.showToolchain', async () => {
			try {
				const tools = await toolchain(context, vscode.window.activeTextEditor?.document.uri);
				output.show();
				output.appendLine(`Host: ${process.platform}-${process.arch}\nCompiler: ${tools.compiler}\nToolchain: ${tools.root}`);
				const result = await runCompiler(context, path.dirname(tools.compiler), ['--version']);
				output.append(result.stdout + result.stderr);
			} catch (error) { reportError(error, output); }
		}),
		vscode.commands.registerCommand('tsuzuri.openDocumentation', () =>
			vscode.commands.executeCommand('markdown.showPreview', vscode.Uri.joinPath(context.extensionUri, 'resources', 'handbook', 'docs', 'language.md'))),
		vscode.commands.registerCommand('tsuzuri.newProject', async () => {
			const selected = await vscode.window.showOpenDialog({ canSelectFiles: false, canSelectFolders: true, canSelectMany: false, openLabel: 'Create Tsuzuri Project in Empty Folder' });
			if (!selected?.[0]) { return; }
			try {
				const directory = selected[0].fsPath;
				if ((await readdir(directory)).length) { throw new Error('Choose an empty folder. Existing files will not be overwritten.'); }
				const namespace = await vscode.window.showInputBox({
					title: 'Tsuzuri Project Namespace',
					prompt: 'The default namespace that Tsuzuri.toml and Main.tz declare, such as Acme::Tools',
					value: defaultNamespace(path.basename(directory)),
					validateInput: text => isNamespace(text) ? undefined
						: 'Use identifiers joined by :: such as Acme::Tools, without reserved words or _, that do not start with std or a standard library module name.',
				});
				if (namespace === undefined) { return; }
				const result = await runCompiler(context, directory, ['new', directory, '--namespace', namespace]);
				if (result.code !== 0) { throw new Error((result.stderr || result.stdout).trim() || 'tsuzuri new failed.'); }
				await vscode.commands.executeCommand('vscode.openFolder', selected[0], true);
			} catch (error) { reportError(error, output); }
		}),
	);
	const ready = () => Promise.all([...pendingScans]).then(() => undefined);
	return { markStart, prepare, begin, track, publishDiagnostics, ensureDebugger, trace, ready };
}
