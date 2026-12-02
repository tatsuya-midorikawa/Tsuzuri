import { closeSync, constants as fsConstants, fstatSync, mkdtempSync, openSync, rmSync, statSync, unlinkSync, writeSync } from 'node:fs';
import { readdir, readFile, realpath, stat } from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { Action, affectsPackage, commandArguments, defaultNamespace, directoryExists, exists, filePresent, inRoot, isMissingError, isNamespace, jsonLines, lldbLaunch, manifestPathDependencies, outputPath, plainPath, projectFile, ProjectRoot, ProjectRoots, reportedByServer, rootSpelling, sourceFiles, sourcePosition, stampedFileTime, supportsDebug } from './core';
import { runCompiler, toolchain } from './toolchain';

const clockProbeByte = Buffer.of(0);
const ignoredScanDirs = new Set(['.git', '.tsuzuri', '.vscode-test']);

/** Overrides for unit tests of `registerWorkflow`. */
export interface WorkflowEnvironment {
	platform?: string;
	now?: () => number;
	statFile?: (file: string) => Promise<{ mtimeMs: number; ctimeMs: number }>;
	readManifest?: (manifestFile: string) => string | undefined | Promise<string | undefined>;
	readDirectory?: (directory: string) => Promise<{ name: string; kind: 'file' | 'directory' | 'other' }[]>;
	listFiles?: (directory: string) => string[] | { files: string[]; complete?: boolean; scannedDirs?: string[] } | Promise<string[] | { files: string[]; complete?: boolean; scannedDirs?: string[] }>;
	trace?: boolean;
}

export interface RunSnapshot {
	files: Set<string>;
	scannedDirs: Set<string>;
}

/**
 * A run of the compiler in a project root (`begin`): the root's change numbers just before it started, which its result
 * must match, and the time it started, which no file that a watcher reports written may follow.
 */
export interface RunStart {
	epoch: number;
	started: number;
	rootSnapshot?: RunSnapshot;
	workspaceSnapshot?: () => Promise<RunSnapshot>;
	createdEvents?: string[];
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
	const isAllowedPackage = (directory: string) => allowedPackages.has(memberKey(directory));
	const readManifestText = async (manifestPath: string): Promise<string | undefined> => {
		if (env.readManifest) { return env.readManifest(manifestPath); }
		try { return await readFile(manifestPath, 'utf8'); } catch { return undefined; }
	};
	/**
	 * Resolves `seedRoots` and their transitive `[dependencies]` `path = "..."` targets (`Tsuzuri.toml`), updating
	 * `allowedPackages` so only tracked project roots and explicit path dependencies bypass dot-directory exclusions.
	 */
	const refreshAllowedPackages = async (seedRoots: readonly string[] = []): Promise<string[]> => {
		const nextAllowed = new Set<string>();
		const queue: string[] = [];
		const enqueue = (candidate: string) => {
			const normalized = paths.normalize(candidate);
			const key = memberKey(normalized);
			if (!nextAllowed.has(key)) {
				nextAllowed.add(key);
				queue.push(normalized);
			}
		};
		for (const root of roots.keys()) { enqueue(root); }
		for (const root of seedRoots) { enqueue(root); }
		const resolvedForSeed = new Set<string>(seedRoots.map(r => paths.normalize(r)));
		for (let i = 0; i < queue.length && i < 1024; i++) {
			const pkg = queue[i];
			const manifestText = await readManifestText(paths.join(pkg, 'Tsuzuri.toml'));
			if (!manifestText) { continue; }
			const fromSeed = [...resolvedForSeed].some(r => memberKey(r) === memberKey(pkg));
			for (const rel of manifestPathDependencies(manifestText)) {
				const depDir = paths.resolve(pkg, rel);
				const hasToml = await statFile(paths.join(depDir, 'Tsuzuri.toml')).then(() => true, () => false);
				const hasMain = hasToml || await statFile(paths.join(depDir, 'Main.tz')).then(() => true, () => false);
				if (!hasMain) { continue; }
				enqueue(depDir);
				if (fromSeed) { resolvedForSeed.add(depDir); }
			}
		}
		allowedPackages.clear();
		for (const key of nextAllowed) { allowedPackages.add(key); }
		return [...resolvedForSeed];
	};
	const listDirEntries = async (directory: string): Promise<{ name: string; kind: 'file' | 'directory' | 'other' }[]> => {
		if (env.readDirectory) { return env.readDirectory(directory); }
		const entries = await readdir(directory, { withFileTypes: true });
		return entries.map(entry => ({
			name: entry.name,
			kind: entry.isDirectory() ? 'directory' : entry.isFile() ? 'file' : 'other',
		}));
	};
	const scanBaseInto = async (base: string, files: Set<string>, scannedDirs: Set<string>, deletions?: ReadonlySet<string>) => {
		if (env.listFiles) {
			const raw = await env.listFiles(base);
			const normalized = Array.isArray(raw) ? { files: raw, complete: true, scannedDirs: undefined } : raw;
			const complete = normalized.complete ?? true;
			if (normalized.scannedDirs) {
				for (const dir of normalized.scannedDirs) { scannedDirs.add(memberKey(dir)); }
			} else if (complete) {
				scannedDirs.add(memberKey(base));
				for (const file of normalized.files) {
					let dir = paths.dirname(file);
					while (inRoot(base, dir, platform)) {
						scannedDirs.add(memberKey(dir));
						if (memberKey(dir) === memberKey(base) || paths.dirname(dir) === dir) { break; }
						dir = paths.dirname(dir);
					}
				}
			}
			for (const file of normalized.files) {
				const key = memberKey(file);
				files.add(key);
				if (!deletions || !isDeletedInSet(deletions, key)) { knownMembers.add(key); }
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
				if (depth >= 32) { return [] as [string, number][]; }
				let entries;
				try { entries = await listDirEntries(directory); } catch { return [] as [string, number][]; }
				if (depth > 0 && entries.some(entry => entry.name.toLowerCase() === '.tsuzuri-kg')) { return [] as [string, number][]; }
				scannedDirs.add(memberKey(directory));
				const children: [string, number][] = [];
				for (const entry of entries) {
					const child = paths.join(directory, entry.name);
					if (entry.kind === 'directory') {
						if (ignoredScanDirs.has(entry.name)) { continue; }
						if (entry.name.startsWith('.') && !([...allowedPackages].some(pkg => inRoot(child, pkg, platform) || inRoot(pkg, child, platform)))) {
							continue;
						}
						children.push([child, depth + 1]);
					} else if (entry.kind === 'file' && projectFile(child) && affectsPackage(base, child, isAllowedPackage, platform)) {
						const key = memberKey(child);
						files.add(key);
						if (!deletions || !isDeletedInSet(deletions, key)) { knownMembers.add(key); }
					}
				}
				return children;
			}));
			for (const children of nextLevel) { frontier.push(...children); }
		}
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
				clockDir = mkdtempSync(path.join(os.tmpdir(), 'tsuzuri-clock-'));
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
	const activeScanDeletions = new Set<Set<string>>();
	const pendingScans = new Set<Promise<unknown>>();
	const inFlightRuns = new Set<WeakRef<RunStart>>();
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
		members.delete(normalizedTarget);
		for (const member of [...members]) {
			if (inRoot(normalizedTarget, member, platform)) { members.delete(member); }
		}
	};
	const isDeletedInSet = (deletions: ReadonlySet<string>, key: string): boolean => {
		if (deletions.has(key)) { return true; }
		for (const deletedTarget of deletions) {
			if (inRoot(deletedTarget, key, platform)) { return true; }
		}
		return false;
	};
	const collectOpenDocKeys = (): string[] => {
		const openDocKeys: string[] = [];
		for (const doc of vscode.workspace.textDocuments ?? []) {
			if (doc.uri.scheme === 'file' && projectFile(doc.uri.fsPath)) {
				openDocKeys.push(memberKey(doc.uri.fsPath));
			}
		}
		return openDocKeys;
	};
	const scanTrees = (bases: readonly string[], seedFiles?: Iterable<string>, seedDirs?: Iterable<string>): Promise<RunSnapshot> => {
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
				const files = new Set<string>(seedFiles);
				const scannedDirs = new Set<string>(seedDirs);
				for (const key of collectOpenDocKeys()) { files.add(key); }
				await Promise.all(uniqueBases.map(base => scanBaseInto(base, files, scannedDirs, deletionsDuringScan)));
				return { files, scannedDirs };
			} finally {
				activeScanDeletions.delete(deletionsDuringScan);
			}
		})());
	};
	const isNewlyCreatedAfterSnapshot = (snapshot: RunSnapshot | undefined, file: string): boolean => {
		if (!snapshot) { return false; }
		const parentKey = memberKey(paths.dirname(file));
		if (env.listFiles && !env.readDirectory) {
			// When a unit test stubs `listFiles` at base granularity, any scanned ancestor directory covers non-pruned subpaths.
			let covered = snapshot.scannedDirs.has(parentKey);
			if (!covered) {
				for (const dir of snapshot.scannedDirs) {
					if (inRoot(dir, parentKey, platform)) { covered = true; break; }
				}
			}
			if (!covered) { return false; }
			const parts = paths.normalize(file).split(/[\\/]/).slice(0, -1);
			if (parts.some((part, idx) => ignoredScanDirs.has(part) || (part === 'target' && parts[idx + 1] === 'tz' && parts[idx + 2] === 'kg'))) {
				return false;
			}
			return !snapshot.files.has(memberKey(file));
		}
		return snapshot.scannedDirs.has(parentKey) && !snapshot.files.has(memberKey(file));
	};
	void trackScan(refreshAllowedPackages([]).then(() =>
		scanTrees((vscode.workspace.workspaceFolders ?? []).map(folder => folder.uri.fsPath))));
	/**
	 * Numbers every change. A run keeps the number reached at its saveAll (`epoch`), and a change numbered after it in
	 * its root (or outside it, for a result there) makes its result stale.
	 */
	let changes = 0;
	/** The number of the last removal of each root's workspace folder, so a run that started before it shows nothing. */
	const removed = new Map<string, number>();
	/**
	 * Classifies and invalidates every root affected by deleting `file` BEFORE mutating `knownMembers`, so callback
	 * ordering between per-root watchers and the workspace `removals` watcher never hides a deleted explicit dependency.
	 */
	function deleted(uri: vscode.Uri) {
		const file = uri.fsPath;
		const folder = vscode.workspace.getWorkspaceFolder(uri)?.uri.fsPath;
		const hadKnown = hasMembersUnder(knownMembers, file);
		for (const [root, state] of roots) {
			if (inRoot(root, file, platform)) {
				if (hadKnown || affectsPackage(root, file, isAllowedPackage, platform)) {
					state.changed = ++changes;
					state.changedBy = `delete:${file}`;
					clear(root, state, `delete-in-root file=${file} epoch=${state.changed}`);
				}
			} else if (hadKnown || (!folder || affectsPackage(folder, file, isAllowedPackage, platform))) {
				changedOutside(root, state, `delete:${file}`);
			}
		}
		const deletedKey = memberKey(file);
		for (const activeDeletions of activeScanDeletions) { activeDeletions.add(deletedKey); }
		removeMembersUnder(knownMembers, file);
		if (paths.basename(file).toLowerCase() === 'tsuzuri.toml') {
			void trackScan(refreshAllowedPackages([]));
		}
	}
	function rootState(root: string): RootResult {
		let state = roots.get(root);
		if (!state) {
			allowedPackages.add(memberKey(root));
			const created: RootResult = {
				uris: [], external: false, shown: -Infinity, changed: changes, outside: changes, written: -Infinity, writtenOutside: -Infinity,
				// Every deletion under the root (a folder that is deleted or moved arrives as one event of the folder), and the
				// sources created or written under it, which the workspace's watcher misses for a root outside the workspace
				// folders (`tsuzuri.projectPath`, an absolute `project` of a debug configuration).
				watcher: vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(root, '**')),
			};
			void trackScan(refreshAllowedPackages([root]).then(pkgs => scanTrees(pkgs)));
			created.watcher.onDidDelete(deleted);
			const onWrite = (kind: 'create' | 'change') => (uri: vscode.Uri) => {
				if (!projectFile(uri.fsPath)) { return; }
				const check = async () => {
					if (paths.basename(uri.fsPath).toLowerCase() === 'tsuzuri.toml') { await refreshAllowedPackages([]); }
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
		for (const [root, state] of roots) {
			if (inRoot(root, file, platform)) {
				state.changed = ++changes;
				state.changedBy = `edit:${file}`;
				clear(root, state, `edit-in-root file=${file} epoch=${state.changed}`);
			} else if (source) { changedOutside(root, state, `edit:${file}`); }
		}
	}
	/**
	 * A source that a watcher reports created or written at `time` makes stale the results of the runs that started
	 * before it, whether shown or still running; it is not a change for a run that started after it, which read it. The
	 * saveAll before a run can reach the watcher after the run has started, or after its result is shown. A `create`
	 * event for a path that was not present at `begin` (such as a file moved in with an older `mtimeMs` on Windows)
	 * counts as a structural membership change regardless of its preserved `mtimeMs`.
	 */
	/**
	 * Invalidates in-flight and shown results by advancing change epochs (rather than fabricating a future write time) when
	 * `stat` fails with a non-missing error (`EACCES`), so a subsequent run started in the same clock tick can publish.
	 */
	function unclassifiedWrite(file: string, detail: string) {
		for (const [root, state] of roots) {
			if (inRoot(root, file, platform)) {
				state.changed = ++changes;
				state.changedBy = `${file} (${detail})`;
				clear(root, state, `stat-error-in-root file=${file} (${detail}) epoch=${state.changed}`);
			} else {
				changedOutside(root, state, `${file} (${detail})`);
			}
		}
	}
	/**
	 * A source that a watcher reports created or written at `time` makes stale the results of the runs that started
	 * before it, whether shown or still running; it is not a change for a run that started after it, which read it. The
	 * saveAll before a run can reach the watcher after the run has started, or after its result is shown. A `create`
	 * event for a path that was not present at `begin` (such as a file moved in with an older `mtimeMs` on Windows)
	 * counts as a structural membership change regardless of its preserved `mtimeMs`.
	 */
	function written(file: string, time: number, detail: string, kind: 'create' | 'change' = 'change') {
		const key = memberKey(file);
		knownMembers.add(key);
		if (kind === 'create') {
			for (const ref of [...inFlightRuns]) {
				const run = ref.deref();
				if (run) { run.createdEvents?.push(file); } else { inFlightRuns.delete(ref); }
			}
		}
		for (const [root, state] of roots) {
			if (inRoot(root, file, platform)) {
				if (kind === 'create' && isNewlyCreatedAfterSnapshot(state.shownSnapshot, file)) {
					state.changed = ++changes;
					state.changedBy = `create:${file}`;
					clear(root, state, `create-in-root file=${file} (${detail}) epoch=${state.changed}`);
					continue;
				}
				if (time >= state.written) { state.written = time; state.writtenBy = `${file} (${detail})`; }
				if (time > state.shown) { clear(root, state, `write-in-root file=${file} time=${time} (${detail}) shown=${state.shown}`); }
			} else {
				if (kind === 'create' && state.external && isNewlyCreatedAfterSnapshot(state.shownSnapshot, file)) {
					changedOutside(root, state, `create:${file}`);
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
	 * Records the start of runs of the compiler in `startedRoots`, right after the saveAll that precedes them (G39 spec 3):
	 * `epoch` and `createdEvents` are captured immediately before scanning `startedRoots` and their path dependencies, and
	 * `RunStart` resolves before the compiler starts so no post-`begin` file move overlaps compilation undetected.
	 * Unrelated workspace folders are scanned lazily only if a run actually publishes external diagnostics.
	 */
	async function begin(startedRoots: readonly string[]): Promise<RunStart> {
		for (const root of startedRoots) { rootState(root); }
		const epoch = changes;
		const createdEvents: string[] = [];
		const run: RunStart = { epoch, started: -Infinity, createdEvents };
		for (const ref of [...inFlightRuns]) {
			if (!ref.deref()) { inFlightRuns.delete(ref); }
		}
		if (inFlightRuns.size >= 64) {
			const oldest = inFlightRuns.values().next().value;
			if (oldest) { inFlightRuns.delete(oldest); }
		}
		inFlightRuns.add(new WeakRef(run));
		const rootAndDeps = await refreshAllowedPackages(startedRoots);
		const rootSnapshot = await scanTrees(rootAndDeps);
		let wsSnapshotPromise: Promise<RunSnapshot> | undefined;
		const wsFolders = (vscode.workspace.workspaceFolders ?? []).map(folder => folder.uri.fsPath);
		// Start the workspace supplement non-blockingly at the run boundary only when workspace folders exist outside the
		// started root's own scanned tree; clean and root-local runs never await it.
		const unvisitedWs = wsFolders.filter(folder => !rootSnapshot.scannedDirs.has(memberKey(folder)));
		if (unvisitedWs.length) {
			wsSnapshotPromise = scanTrees(wsFolders, rootSnapshot.files, rootSnapshot.scannedDirs);
		}
		run.rootSnapshot = rootSnapshot;
		run.workspaceSnapshot = () => wsSnapshotPromise ?? Promise.resolve(rootSnapshot);
		run.started = clockNow();
		recordTrace(`begin roots=[${startedRoots.join(', ')}] epoch=${run.epoch} started=${run.started} wall=${Date.now()}`);
		return run;
	}
	/**
	 * Starts following the changes of `root`, a root of a run that found it after its start. The edits and deletions
	 * before a root is followed are not recorded for it, so a new root starts at the number of the last change anywhere:
	 * a run that started before that change shows no result in it (an unrelated change only hides a result early).
	 */
	function track(root: string) { rootState(root); }
	// VS Code 1.103 on macOS can report the saveAll before a run as a creation, so an existing file's creation counts by
	// the file's times like a change, while a path newly added after `begin` counts immediately via its run snapshot.
	// On POSIX, the status change time is new after a move, which keeps the modification time; on Windows, NTFS ChangeTime
	// advances on metadata updates without content changes (G42), so `stampedFileTime` uses `mtimeMs`.
	// A delayed event for a file that was already deleted (`ENOENT`/`ENOTDIR`) is ignored: `onDidDelete` already counted
	// the deletion when it happened, and fabricating `now` here would invalidate a later run (G42).
	const stamped = (uri: vscode.Uri, kind: 'create' | 'change') => {
		void statFile(uri.fsPath).then(
			info => {
				const time = stampedFileTime(info, platform);
				written(uri.fsPath, time, `mtimeMs=${info.mtimeMs} ctimeMs=${info.ctimeMs}`, kind);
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
		const check = async () => {
			if (paths.basename(uri.fsPath).toLowerCase() === 'tsuzuri.toml') { await refreshAllowedPackages([]); }
			const folder = vscode.workspace.getWorkspaceFolder(uri)?.uri.fsPath;
			if (folder && !affectsPackage(folder, uri.fsPath, isAllowedPackage, platform)) { return; }
			stamped(uri, kind);
		};
		void check();
	};
	const sources = vscode.workspace.createFileSystemWatcher(`**/${sourceFiles}`);
	// Each root's own watcher sees the deletions under it; this one sees those outside it, where a path dependency's
	// deleted folder also arrives as one event. Names that module discovery does not read are left out, as under a root,
	// with exclusions evaluated relative to explicitly tracked roots and resolved `[dependencies]` path packages.
	const removals = vscode.workspace.createFileSystemWatcher('**', true, true, false);
	context.subscriptions.push(sources, sources.onDidCreate(watchSource('create')), sources.onDidChange(watchSource('change')), removals,
		removals.onDidDelete(deleted),
		vscode.workspace.onDidChangeTextDocument(event => {
			const document = event.document.uri;
			if (event.contentChanges.length && document.scheme === 'file') { edited(document.fsPath, projectFile(document.fsPath)); }
		}),
		vscode.workspace.onDidChangeWorkspaceFolders(event => {
			if (event.added.length) {
				void trackScan(refreshAllowedPackages([]).then(() => scanTrees(event.added.map(folder => folder.uri.fsPath))));
			}
			for (const [root, state] of roots) {
				if (event.removed.some(folder => inRoot(folder.uri.fsPath, root, platform))) {
					removed.set(root, ++changes);
					clear(root, state, `workspace-folder-removed epoch=${changes}`);
					state.watcher.dispose();
					roots.delete(root);
				}
			}
			for (const folder of event.removed) { removeMembersUnder(knownMembers, folder.uri.fsPath); }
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
		const rootSnapshot = start.rootSnapshot;
		const fullSnapshot = external && filtered.length && start.workspaceSnapshot
			? await start.workspaceSnapshot()
			: rootSnapshot;
		const createdInRoot = (start.createdEvents ?? []).find(file =>
			inRoot(root, file, platform) && isNewlyCreatedAfterSnapshot(rootSnapshot, file));
		const createdOutside = external && filtered.length ? (start.createdEvents ?? []).find(file =>
			!inRoot(root, file, platform) && isNewlyCreatedAfterSnapshot(fullSnapshot, file)) : undefined;
		const removedAt = removed.get(root) ?? 0;
		const dropReason = !state ? 'missing-root'
			: state.changed > start.epoch ? `changed(${state.changed}>${start.epoch} by ${state.changedBy ?? '?'})`
				: removedAt > start.epoch ? `removed(${removedAt}>${start.epoch})`
					: createdInRoot ? `created-in-root(${createdInRoot})`
						: state.written > start.started ? `written(${state.written}>${start.started} by ${state.writtenBy ?? '?'})`
							: external && state.outside > start.epoch ? `outside(${state.outside}>${start.epoch} by ${state.outsideBy ?? '?'})`
								: createdOutside ? `created-outside(${createdOutside})`
									: external && state.writtenOutside > start.started ? `writtenOutside(${state.writtenOutside}>${start.started} by ${state.writtenOutsideBy ?? '?'})`
										: undefined;
		if (!state || dropReason) {
			recordTrace(`drop root=${root} files=${grouped.size} external=${external} epoch=${start.epoch} started=${start.started} reason=${dropReason}`);
			return;
		}
		clear(root, state);
		state.shown = start.started;
		for (const [uri, added] of filtered) {
			diagnostics.set(uri, added);
			state.uris.push(uri);
		}
		state.external = state.uris.length > 0 && filtered.some(([, , isOutside]) => isOutside);
		state.shownSnapshot = state.uris.length ? (state.external ? fullSnapshot : rootSnapshot) : undefined;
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
	return { begin, track, publishDiagnostics, ensureDebugger, trace, ready };
}
