import { createHash } from 'node:crypto';
import { closeSync, constants as fsConstants, fstatSync, lstatSync, mkdirSync, mkdtempSync, openSync, rmdirSync, rmSync, statSync, unlinkSync, writeSync } from 'node:fs';
import { lstat, open as fsOpen, opendir, readdir, readFile, realpath, stat } from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { Action, affectsPackage, affectsRoot, commandArguments, defaultNamespace, directoryExists, exists, filePresent, inRoot, isMissingError, isNamespace, jsonLines, lldbLaunch, outputPath, parseManifestDependencies, plainPath, projectFile, ProjectRoot, ProjectRoots, reportedByServer, rootSpelling, sourceFiles, sourcePosition, stampedFileTime, supportsDebug } from './core';
import { compilerDebugMap, runCompiler, toolchain } from './toolchain';

const clockProbeByte = Buffer.of(0);
const emptySha256Version = `0:${createHash('sha256').digest('hex')}`;
const ignoredScanDirs = new Set(['.git', '.tsuzuri', '.vscode-test']);
const maxManifestBytes = 1024 * 1024;
const maxFingerprintBytes = 16 * 1024 * 1024;
const maxPrepareFingerprintBytes = 64 * 1024 * 1024;

export interface RawFileMeta {
	mtimeMs: number;
	ctimeMs: number;
	birthtimeMs?: number;
	dev?: number;
	ino?: number;
}

export interface LiveVersionEntry {
	time: number;
	rawMeta?: RawFileMeta;
	size?: number;
	entryKind: 'regular' | 'nonRegular';
	version?: string;
	unhashed?: boolean;
	dev?: number;
}

export interface DirScanStamp {
	time: number;
	mtimeMs?: number;
	ctimeMs?: number;
	birthtimeMs?: number;
	dev?: number;
	ino?: number;
}

export interface SaveBoundary {
	seq: number;
	verifiedSeq?: number;
	scannedDirs: Set<string>;
	scannedDirRaws: Map<string, string>;
	partiallyIndexedDirs: Set<string>;
	childDirs: Map<string, Set<string>>;
	probedChildDirs: Map<string, Set<string>>;
	skippedDirs: Set<string>;
	entries: {
		entries: Set<string>;
		rawByKey: Map<string, string>;
		hasUnder(rawPath: string): boolean;
		hasExact(key: string): boolean;
		removeExact(rawPath: string): void;
		removeUnder(rawPath: string): void;
	};
	versions: Map<string, LiveVersionEntry>;
	editedKeys: Set<string>;
	confirmedAbsentAtStart: Set<string>;
	confirmedPresentAtStart: Set<string>;
	confirmedStartVersions: Map<string, string>;
}

/** Overrides for unit tests of `registerWorkflow`. */
export interface WorkflowEnvironment {
	platform?: string;
	now?: () => number;
	clocksByDev?: () => ReadonlyMap<number, number>;
	statFile?: (file: string) => Promise<{ mtimeMs: number; ctimeMs: number; birthtimeMs?: number; size?: number; dev?: number; ino?: number; isSymbolicLink?: () => boolean; isFile?: () => boolean; isDirectory?: () => boolean }>;
	lstatFile?: (file: string) => Promise<{ mtimeMs: number; ctimeMs: number; birthtimeMs?: number; size?: number; dev?: number; ino?: number; isSymbolicLink: () => boolean; isFile: () => boolean; isDirectory: () => boolean }>;
	fileVersion?: (file: string) => string | undefined | Promise<string | undefined>;
	readManifest?: (manifestFile: string) => string | undefined | Promise<string | undefined>;
	readDirectory?: (directory: string, maxEntries?: number) => Promise<{ name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }[]> | AsyncIterable<{ name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }>;
	listFiles?: (directory: string) => string[] | { files: string[]; nonRegularFiles?: string[]; complete?: boolean; scannedDirs?: string[]; childDirs?: Record<string, string[]>; skippedDirs?: string[] } | Promise<string[] | { files: string[]; nonRegularFiles?: string[]; complete?: boolean; scannedDirs?: string[]; childDirs?: Record<string, string[]>; skippedDirs?: string[] }>;
	trace?: boolean;
}

export interface RunSnapshot {
	files: Set<string>;
	unhashedFiles: Set<string>;
	presentOtherEntries: Map<string, string>;
	rawFiles: Map<string, string>;
	nonRegularFiles: Map<string, string>;
	scannedDirs: Set<string>;
	partiallyIndexedDirs: Set<string>;
	scannedDirRaws: Map<string, string>;
	dirScannedAtSeq: Map<string, number>;
	dirTimesAtScan: Map<string, DirScanStamp>;
	childDirs: Map<string, Set<string>>;
	probedChildDirs: Map<string, Set<string>>;
	probedDirRaws: Map<string, string>;
	skippedDirs: Set<string>;
	skippedDirRaws: Map<string, string>;
	timesAtStart: Map<string, number>;
	rawMetaAtStart: Map<string, RawFileMeta>;
	sizesAtStart: Map<string, number>;
	entryKindsAtStart: Map<string, 'regular' | 'nonRegular'>;
	versionsAtStart: Map<string, string>;
	capturedAtSeq: Map<string, number>;
	capturedEndSeq: Map<string, number>;
	started?: number;
	clockDev?: number;
	clocksByDev?: Map<number, number>;
	saveBoundary?: SaveBoundary;
}

export interface WriteEventRecord {
	file: string;
	time: number;
	rawMeta?: RawFileMeta;
	size?: number;
	entryKind?: 'regular' | 'nonRegular';
	kind: 'create' | 'change';
	version?: string;
	unhashed?: boolean;
	tombstoneDeleteSeq?: number;
	confirmedPostStart?: boolean;
	completedSeq: number;
	endSeq: number;
	detail: string;
}

export interface DeleteEventRecord {
	file: string;
	seq: number;
	affectedRoots: ReadonlySet<string>;
	relevantOutside: boolean;
}

/**
 * A run of the compiler in a project root (`begin`): the root's change numbers just before it started, which its result
 * must match, and the snapshot of files before compilation started.
 */
export interface RunStart {
	epoch: number;
	started: number;
	startedSeq?: number;
	clockDev?: number;
	clocksByDev?: Map<number, number>;
	saveBoundary?: SaveBoundary;
	boundaryVerifyPromise?: Promise<void>;
	candidateRoots?: string[];
	hasExternalDeps?: boolean;
	watcherBytesUsed?: number;
	evicted?: boolean;
	snapshotReadySeq?: number;
	rootSnapshot?: RunSnapshot;
	fullSnapshot?: RunSnapshot;
	allowedByRoot?: Map<string, Set<string>>;
	writeEvents?: WriteEventRecord[];
	inRootWriteCount?: number;
	outsideWriteCount?: number;
	overflowedRoots?: Set<string>;
	outsideWriteOverflow?: boolean;
	deleteEvents?: DeleteEventRecord[];
	inRootDeleteCount?: number;
	outsideDeleteCount?: number;
	overflowedDeleteRoots?: Set<string>;
	outsideDeleteOverflow?: boolean;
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
	shownClockDev?: number;
	shownClocksByDev?: Map<number, number>;
	shownSnapshot?: RunSnapshot;
	changed: number;
	changedBy?: string;
	nonDeleteChanged: number;
	nonDeleteChangedBy?: string;
	outside: number;
	outsideBy?: string;
	nonDeleteOutside: number;
	nonDeleteOutsideBy?: string;
	written: number;
	writtenBy?: string;
	writtenCrossDev: boolean;
	writtenOutside: number;
	writtenOutsideBy?: string;
	writtenOutsideCrossDev: boolean;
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
	const lstatFile = env.lstatFile ?? (env.statFile ? undefined : lstat);
	const memberKey = (file: string) => platform === 'win32' ? paths.normalize(file).toLowerCase() : paths.normalize(file);
	const allowedPackages = new Set<string>();
	const declaredManifestDirs = new Set<string>();
	const allowedByRoot = new Map<string, Set<string>>();
	const trackedSeedRoots = new Map<string, string>();
	const isAllowedPackage = (directory: string) => allowedPackages.has(memberKey(directory));
	const shouldRefreshForManifest = (manifestPath: string): boolean => {
		const norm = paths.normalize(manifestPath);
		if (paths.basename(norm).toLowerCase() !== 'tsuzuri.toml') { return false; }
		const dirKey = memberKey(paths.dirname(norm));
		return allowedPackages.has(dirKey) || declaredManifestDirs.has(dirKey) || trackedSeedRoots.has(dirKey);
	};
	const isAllowedForRoot = (root: string, customMap?: Map<string, Set<string>>) => {
		const rootKey = memberKey(root);
		const set = (customMap ?? allowedByRoot).get(rootKey);
		return (directory: string) => {
			const dirKey = memberKey(directory);
			return dirKey === rootKey || (set?.has(dirKey) ?? false);
		};
	};
	interface DigestCacheEntry {
		dev: number;
		ino: number;
		mtimeMs: number;
		ctimeMs: number;
		birthtimeMs?: number;
		size: number;
		version?: string;
	}
	interface DirCacheEntry {
		dev: number;
		ino: number;
		mtimeMs: number;
		ctimeMs: number;
		entries: { name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }[];
	}
	interface HashBudget {
		bytesUsed: number;
		maxBytes: number;
	}
	const maxDirCacheSingleEntries = 4096;
	const maxDirCacheTotalEntries = 32768;
	class BoundedDirListingCache extends Map<string, DirCacheEntry> {
		totalEntries = 0;

		override delete(key: string): boolean {
			const prev = super.get(key);
			if (!prev) { return false; }
			this.totalEntries = Math.max(0, this.totalEntries - prev.entries.length);
			return super.delete(key);
		}

		override clear(): void {
			this.totalEntries = 0;
			super.clear();
		}

		override set(key: string, value: DirCacheEntry): this {
			if (value.entries.length > maxDirCacheSingleEntries || value.entries.length > maxDirCacheTotalEntries) {
				this.delete(key);
				return this;
			}
			this.delete(key);
			while (this.size >= 4096 || (this.size > 0 && this.totalEntries + value.entries.length > maxDirCacheTotalEntries)) {
				const oldest = this.keys().next().value;
				if (oldest === undefined) { break; }
				this.delete(oldest);
			}
			this.totalEntries += value.entries.length;
			return super.set(key, value);
		}
	}
	const fileDigestCache = new Map<string, DigestCacheEntry>();
	const dirListingCache = new BoundedDirListingCache();
	const extractRawMeta = (info: { mtimeMs: number; ctimeMs: number; birthtimeMs?: number; dev?: number; ino?: number }): RawFileMeta => ({
		mtimeMs: info.mtimeMs,
		ctimeMs: info.ctimeMs,
		birthtimeMs: info.birthtimeMs,
		dev: info.dev,
		ino: info.ino,
	});
	const putFileDigestCache = (key: string, entry: DigestCacheEntry) => {
		fileDigestCache.delete(key);
		if (fileDigestCache.size >= 8192) {
			const oldest = fileDigestCache.keys().next().value;
			if (oldest !== undefined) { fileDigestCache.delete(oldest); }
		}
		fileDigestCache.set(key, entry);
	};
	type ObservedFileOutcome =
		| { kind: 'ok'; info: { mtimeMs: number; ctimeMs: number; birthtimeMs?: number; size?: number; dev?: number; ino?: number }; rawMeta: RawFileMeta; version?: string; unhashedByBudget?: boolean; bytesHashed: number; seq: number; endSeq: number }
		| { kind: 'nonRegular'; info: { mtimeMs: number; ctimeMs: number; birthtimeMs?: number; dev?: number; ino?: number }; rawMeta: RawFileMeta; seq: number; endSeq: number }
		| { kind: 'missing' }
		| { kind: 'unstable' }
		| { kind: 'error'; error: unknown };
	/**
	 * Captures `(mtimeMs, ctimeMs, size)` and (when `shouldHash` allows) full SHA-256 content version from the SAME file
	 * version on disk, revalidating against the path afterwards so concurrent saves never pair an older timestamp with
	 * newer bytes, and synchronously reserving/charging `hashBudget` upfront so concurrent reads never exceed budget.
	 */
	const floorForDevice = (dev: number | undefined, primaryFloor?: number, floorsByDev?: ReadonlyMap<number, number>): number | undefined => {
		if (dev !== undefined && floorsByDev?.has(dev)) { return floorsByDev.get(dev); }
		if (primaryFloor === undefined) { return undefined; }
		if (clockDev === undefined || dev === undefined || dev === clockDev) { return primaryFloor; }
		return undefined;
	};
	const observeFileAtomically = async (
		file: string,
		safeClockFloor?: number,
		shouldHash?: (info: { mtimeMs: number; ctimeMs: number; size?: number; dev?: number }, seq: number) => boolean,
		hashBudget?: HashBudget,
		safeFloorsByDev?: ReadonlyMap<number, number>,
	): Promise<ObservedFileOutcome> => {
		const key = memberKey(file);
		if (env.statFile || env.fileVersion) {
			for (let attempt = 0; attempt < 2; attempt++) {
				const attemptSeq = ++observationSeq;
				let info;
				try {
					info = await (lstatFile ? lstatFile(file) : statFile(file));
				} catch (err) {
					return isMissingError(err) ? { kind: 'missing' } : { kind: 'error', error: err };
				}
				if (info.isSymbolicLink?.() === true || info.isFile?.() === false) {
					return { kind: 'nonRegular', info, rawMeta: extractRawMeta(info), seq: attemptSeq, endSeq: ++observationSeq };
				}
				const rawStat = info as { mtimeMs: number; ctimeMs: number; birthtimeMs?: number; size?: number; dev?: number; ino?: number };
				if (shouldHash && !shouldHash(rawStat, attemptSeq)) {
					fileDigestCache.delete(key);
					return { kind: 'ok', info: rawStat, rawMeta: extractRawMeta(rawStat), version: undefined, bytesHashed: 0, seq: attemptSeq, endSeq: ++observationSeq };
				}
				const stampedTime = stampedFileTime(rawStat, platform);
				const devFloor = floorForDevice(rawStat.dev, safeClockFloor, safeFloorsByDev);
				const cacheEligible = devFloor !== undefined && stampedTime < devFloor;
				if (cacheEligible && rawStat.dev !== undefined && rawStat.ino !== undefined && rawStat.ino > 0 && typeof rawStat.size === 'number') {
					const cached = fileDigestCache.get(key);
					if (cached && cached.dev === rawStat.dev && cached.ino === rawStat.ino && cached.mtimeMs === rawStat.mtimeMs && cached.ctimeMs === rawStat.ctimeMs && cached.size === rawStat.size && cached.version !== undefined) {
						return { kind: 'ok', info: rawStat, rawMeta: extractRawMeta(rawStat), version: cached.version, bytesHashed: 0, seq: attemptSeq, endSeq: ++observationSeq };
					}
				}
				const estBytes = typeof rawStat.size === 'number' && rawStat.size > 0 ? rawStat.size : 0;
				const skipByCapOrBudget = estBytes > maxFingerprintBytes || Boolean(hashBudget && hashBudget.bytesUsed + estBytes > hashBudget.maxBytes);
				let version: string | undefined;
				let bytesReadTotal = 0;
				let skippedByBudget = skipByCapOrBudget;
				if (!skipByCapOrBudget) {
					if (env.fileVersion) {
						if (hashBudget && estBytes > 0) { hashBudget.bytesUsed += estBytes; }
						try {
							version = await env.fileVersion(file);
							bytesReadTotal = estBytes;
						} catch (err) {
							return isMissingError(err) ? { kind: 'missing' } : { kind: 'error', error: err };
						}
					} else if (estBytes === 0 && rawStat.size === 0) {
						version = emptySha256Version;
					} else {
						let handle;
						let replacedWithNonFile = false;
						let reserved = estBytes;
						if (hashBudget && reserved > 0) { hashBudget.bytesUsed += reserved; }
						let actualRead = 0;
						try {
							handle = await fsOpen(file, 'r');
							const openedMeta = await handle.stat();
							if (!openedMeta.isFile()) {
								replacedWithNonFile = true;
							} else if (openedMeta.size > maxFingerprintBytes || (hashBudget && hashBudget.bytesUsed - reserved + openedMeta.size > hashBudget.maxBytes)) {
								skippedByBudget = true;
							} else {
								if (hashBudget && openedMeta.size !== reserved) {
									hashBudget.bytesUsed += openedMeta.size - reserved;
									reserved = openedMeta.size;
								}
								const hash = createHash('sha256');
								const buf = Buffer.allocUnsafe(65536);
								for (;;) {
									const { bytesRead } = await handle.read(buf, 0, buf.length, null);
									if (bytesRead <= 0) { break; }
									actualRead += bytesRead;
									if (actualRead > reserved) {
										const extra = actualRead - reserved;
										reserved = actualRead;
										if (hashBudget) { hashBudget.bytesUsed += extra; }
									}
									if (actualRead > maxFingerprintBytes || (hashBudget && hashBudget.bytesUsed > hashBudget.maxBytes)) {
										skippedByBudget = true;
										break;
									}
									hash.update(buf.subarray(0, bytesRead));
								}
								if (!skippedByBudget) {
									bytesReadTotal = actualRead;
									version = `${actualRead}:${hash.digest('hex')}`;
								}
							}
						} catch {
							version = undefined;
							bytesReadTotal = actualRead;
						} finally {
							if (hashBudget && reserved > actualRead) {
								hashBudget.bytesUsed -= (reserved - actualRead);
							}
							await handle?.close().catch(() => undefined);
						}
						if (replacedWithNonFile) { continue; }
					}
				}
				let afterInfo;
				try {
					afterInfo = await (lstatFile ? lstatFile(file) : statFile(file));
				} catch (err) {
					return isMissingError(err) ? { kind: 'missing' } : { kind: 'error', error: err };
				}
				if (afterInfo.isSymbolicLink?.() === true || afterInfo.isFile?.() === false) { continue; }
				if (afterInfo.mtimeMs === rawStat.mtimeMs && afterInfo.ctimeMs === rawStat.ctimeMs && afterInfo.size === rawStat.size) {
					if (!skippedByBudget && cacheEligible && rawStat.dev !== undefined && rawStat.ino !== undefined && rawStat.ino > 0 && typeof rawStat.size === 'number') {
						putFileDigestCache(key, { dev: rawStat.dev, ino: rawStat.ino, mtimeMs: rawStat.mtimeMs, ctimeMs: rawStat.ctimeMs, birthtimeMs: rawStat.birthtimeMs, size: rawStat.size, version });
					} else {
						fileDigestCache.delete(key);
					}
					return { kind: 'ok', info: rawStat, rawMeta: extractRawMeta(rawStat), version, unhashedByBudget: skippedByBudget, bytesHashed: bytesReadTotal, seq: attemptSeq, endSeq: ++observationSeq };
				}
			}
			return { kind: 'unstable' };
		}
		for (let attempt = 0; attempt < 2; attempt++) {
			const attemptSeq = ++observationSeq;
			let pathMeta;
			try {
				pathMeta = await lstat(file);
			} catch (err) {
				return isMissingError(err) ? { kind: 'missing' } : { kind: 'error', error: err };
			}
			if (pathMeta.isSymbolicLink() || !pathMeta.isFile()) {
				return { kind: 'nonRegular', info: pathMeta, rawMeta: extractRawMeta(pathMeta), seq: attemptSeq, endSeq: ++observationSeq };
			}
			if (shouldHash && !shouldHash(pathMeta, attemptSeq)) {
				fileDigestCache.delete(key);
				return { kind: 'ok', info: pathMeta, rawMeta: extractRawMeta(pathMeta), version: undefined, bytesHashed: 0, seq: attemptSeq, endSeq: ++observationSeq };
			}
			const pathTime = stampedFileTime(pathMeta, platform);
			const pathDevFloor = floorForDevice(pathMeta.dev, safeClockFloor, safeFloorsByDev);
			if (pathDevFloor !== undefined && pathTime < pathDevFloor && pathMeta.ino > 0) {
				const cached = fileDigestCache.get(key);
				if (cached && cached.dev === pathMeta.dev && cached.ino === pathMeta.ino && cached.mtimeMs === pathMeta.mtimeMs && cached.ctimeMs === pathMeta.ctimeMs && cached.size === pathMeta.size && cached.version !== undefined) {
					return { kind: 'ok', info: pathMeta, rawMeta: extractRawMeta(pathMeta), version: cached.version, bytesHashed: 0, seq: attemptSeq, endSeq: ++observationSeq };
				}
			}
			if (pathMeta.size === 0) {
				let afterZero;
				try { afterZero = await lstat(file); } catch (err) {
					return isMissingError(err) ? { kind: 'missing' } : { kind: 'error', error: err };
				}
				if (!afterZero.isSymbolicLink() && afterZero.isFile() && afterZero.dev === pathMeta.dev && afterZero.ino === pathMeta.ino && afterZero.mtimeMs === pathMeta.mtimeMs && afterZero.ctimeMs === pathMeta.ctimeMs && afterZero.size === 0) {
					if (pathDevFloor !== undefined && pathTime < pathDevFloor && pathMeta.ino > 0) {
						putFileDigestCache(key, { dev: pathMeta.dev, ino: pathMeta.ino, mtimeMs: pathMeta.mtimeMs, ctimeMs: pathMeta.ctimeMs, birthtimeMs: pathMeta.birthtimeMs, size: 0, version: emptySha256Version });
					}
					return { kind: 'ok', info: pathMeta, rawMeta: extractRawMeta(pathMeta), version: emptySha256Version, unhashedByBudget: false, bytesHashed: 0, seq: attemptSeq, endSeq: ++observationSeq };
				}
				continue;
			}
			if (pathMeta.size > maxFingerprintBytes || (hashBudget && hashBudget.bytesUsed + pathMeta.size > hashBudget.maxBytes)) {
				let afterMeta;
				try { afterMeta = await lstat(file); } catch (err) {
					return isMissingError(err) ? { kind: 'missing' } : { kind: 'error', error: err };
				}
				if (!afterMeta.isSymbolicLink() && afterMeta.isFile() && afterMeta.dev === pathMeta.dev && afterMeta.ino === pathMeta.ino && afterMeta.mtimeMs === pathMeta.mtimeMs && afterMeta.ctimeMs === pathMeta.ctimeMs && afterMeta.size === pathMeta.size) {
					fileDigestCache.delete(key);
					return { kind: 'ok', info: pathMeta, rawMeta: extractRawMeta(pathMeta), version: undefined, unhashedByBudget: true, bytesHashed: 0, seq: attemptSeq, endSeq: ++observationSeq };
				}
				continue;
			}
			let reserved = pathMeta.size;
			if (hashBudget && reserved > 0) { hashBudget.bytesUsed += reserved; }
			let actualRead = 0;
			let handle;
			try {
				handle = await fsOpen(file, 'r');
				const openedMeta = await handle.stat();
				if (!openedMeta.isFile() || openedMeta.dev !== pathMeta.dev || openedMeta.ino !== pathMeta.ino) {
					continue;
				}
				let version: string | undefined;
				let skippedByBudget = openedMeta.size > maxFingerprintBytes || Boolean(hashBudget && hashBudget.bytesUsed - reserved + openedMeta.size > hashBudget.maxBytes);
				if (!skippedByBudget) {
					if (hashBudget && openedMeta.size !== reserved) {
						hashBudget.bytesUsed += openedMeta.size - reserved;
						reserved = openedMeta.size;
					}
					const hash = createHash('sha256');
					const buf = Buffer.allocUnsafe(65536);
					for (;;) {
						const { bytesRead } = await handle.read(buf, 0, buf.length, null);
						if (bytesRead <= 0) { break; }
						actualRead += bytesRead;
						if (actualRead > reserved) {
							const extra = actualRead - reserved;
							reserved = actualRead;
							if (hashBudget) { hashBudget.bytesUsed += extra; }
						}
						if (actualRead > maxFingerprintBytes || (hashBudget && hashBudget.bytesUsed > hashBudget.maxBytes)) {
							skippedByBudget = true;
							break;
						}
						hash.update(buf.subarray(0, bytesRead));
					}
					if (!skippedByBudget) {
						version = `${actualRead}:${hash.digest('hex')}`;
					}
				}
				const afterHandle = await handle.stat();
				const afterPath = await lstat(file);
				if (
					!afterPath.isSymbolicLink()
					&& afterPath.isFile()
					&& afterPath.dev === openedMeta.dev
					&& afterPath.ino === openedMeta.ino
					&& afterHandle.mtimeMs === openedMeta.mtimeMs
					&& afterHandle.ctimeMs === openedMeta.ctimeMs
					&& afterHandle.size === openedMeta.size
					&& afterPath.mtimeMs === openedMeta.mtimeMs
					&& afterPath.ctimeMs === openedMeta.ctimeMs
					&& afterPath.size === openedMeta.size
					&& (skippedByBudget || actualRead >= openedMeta.size)
				) {
					const openedTime = stampedFileTime(openedMeta, platform);
					const openDevFloor = floorForDevice(openedMeta.dev, safeClockFloor, safeFloorsByDev);
					if (!skippedByBudget && openDevFloor !== undefined && openedTime < openDevFloor && openedMeta.ino > 0) {
						putFileDigestCache(key, {
							dev: openedMeta.dev,
							ino: openedMeta.ino,
							mtimeMs: openedMeta.mtimeMs,
							ctimeMs: openedMeta.ctimeMs,
							birthtimeMs: openedMeta.birthtimeMs,
							size: openedMeta.size,
							version,
						});
					} else {
						fileDigestCache.delete(key);
					}
					return { kind: 'ok', info: openedMeta, rawMeta: extractRawMeta(openedMeta), version, unhashedByBudget: skippedByBudget, bytesHashed: skippedByBudget ? 0 : actualRead, seq: attemptSeq, endSeq: ++observationSeq };
				}
			} catch (err) {
				if (isMissingError(err)) { return { kind: 'missing' }; }
				return { kind: 'error', error: err };
			} finally {
				if (hashBudget && reserved > actualRead) {
					hashBudget.bytesUsed -= (reserved - actualRead);
				}
				await handle?.close().catch(() => undefined);
			}
		}
		return { kind: 'unstable' };
	};
	/**
	 * Resolves a relative `[dependencies]` `path` component-by-component like `src/driver/project.rs` (`load_packages` +
	 * `dependency_directory`), stopping at the first missing path component (kept as a creation-tracking candidate without
	 * activating packages reached through `missing/..`) and returning the validated canonical directory (preserving the
	 * workspace alias only when it points to the same real directory).
	 */
	const resolveDependencyDir = async (pkgDir: string, relDep: string): Promise<{ dir: string; exists: boolean } | undefined> => {
		const normalizedPkg = paths.normalize(pkgDir);
		if (!lstatFile) { return { dir: paths.resolve(normalizedPkg, relDep), exists: true }; }
		const canCanonicalize = !env.lstatFile && !env.statFile;
		const realPkg = canCanonicalize
			? await realpath(normalizedPkg).then(r => plainPath(r), () => normalizedPkg)
			: normalizedPkg;
		const sameRootSpelling = memberKey(realPkg) === memberKey(normalizedPkg);
		try {
			const rootMeta = await (canCanonicalize ? stat(realPkg) : lstatFile(realPkg));
			if (!rootMeta.isDirectory()) { return undefined; }
		} catch (err) {
			if (isMissingError(err)) { return undefined; }
			return undefined;
		}
		const parts = platform === 'win32' ? relDep.split(/[\\/]+/) : relDep.split(/\/+/);
		let cur = realPkg;
		let spelledCur = normalizedPkg;
		for (let idx = 0; idx < parts.length; idx++) {
			const part = parts[idx];
			if (!part || part === '.') { continue; }
			const prevCur = cur;
			const prevSpelledCur = spelledCur;
			if (part === '..') {
				const parent = paths.dirname(cur);
				cur = parent;
				spelledCur = paths.dirname(spelledCur);
				if (parent === prevCur) { continue; }
			} else {
				cur = paths.join(cur, part);
				spelledCur = paths.join(spelledCur, part);
			}
			try {
				const meta = await lstatFile(cur);
				if (meta.isSymbolicLink() || !meta.isDirectory()) { return undefined; }
			} catch (err) {
				if (isMissingError(err)) {
					const parentAliasMatches = sameRootSpelling
						|| (canCanonicalize && await realpath(prevSpelledCur).then(r => memberKey(plainPath(r)) === memberKey(prevCur), () => false));
					let missingCur = cur;
					let missingSpelled = spelledCur;
					let depthBelow = 1;
					let escapedMissing = false;
					for (let remIdx = idx + 1; remIdx < parts.length; remIdx++) {
						const rem = parts[remIdx];
						if (!rem || rem === '.') { continue; }
						if (rem === '..') {
							depthBelow--;
							if (depthBelow <= 0) {
								escapedMissing = true;
								break;
							}
							missingCur = paths.dirname(missingCur);
							missingSpelled = paths.dirname(missingSpelled);
						} else {
							depthBelow++;
							missingCur = paths.join(missingCur, rem);
							missingSpelled = paths.join(missingSpelled, rem);
						}
					}
					if (escapedMissing) {
						return { dir: parentAliasMatches ? spelledCur : cur, exists: false };
					}
					return { dir: parentAliasMatches ? missingSpelled : missingCur, exists: false };
				}
				return undefined;
			}
		}
		if (sameRootSpelling) { return { dir: spelledCur, exists: true }; }
		if (canCanonicalize) {
			const spelledTarget = paths.resolve(normalizedPkg, relDep);
			const aliasMatches = await realpath(spelledTarget).then(r => memberKey(plainPath(r)) === memberKey(cur), () => false);
			if (aliasMatches) { return { dir: spelledTarget, exists: true }; }
		}
		return { dir: cur, exists: true };
	};
	const utf8FatalDecoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
	interface CachedManifestParsed {
		dev: number;
		ino: number;
		mtimeMs: number;
		ctimeMs: number;
		size: number;
		parsed: { paths: string[]; hasGitOrRegistry: boolean } | undefined;
	}
	const manifestParsedCache = new Map<string, CachedManifestParsed>();
	const globalPkgLoaded = new Set<string>();
	const globalPkgRawByKey = new Map<string, string>();
	const globalPkgEdges = new Map<string, string[]>();
	const globalPkgRemoteDeps = new Set<string>();
	const globalDeclaredByPkg = new Map<string, Set<string>>();
	const invalidateManifestForFile = (manifestPath: string) => {
		const norm = paths.normalize(manifestPath);
		manifestParsedCache.delete(memberKey(norm));
		globalPkgLoaded.delete(memberKey(paths.dirname(norm)));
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
			return utf8FatalDecoder.decode(Buffer.concat(chunks, total));
		} catch {
			return undefined;
		} finally {
			await handle?.close().catch(() => undefined);
		}
	};
	const loadManifestDepsCached = async (pkg: string, safeFloor?: number, safeFloorsByDev?: ReadonlyMap<number, number>): Promise<{ paths: string[]; hasGitOrRegistry: boolean } | undefined> => {
		const manifestPath = paths.join(pkg, 'Tsuzuri.toml');
		const mKey = memberKey(manifestPath);
		if (!env.readManifest) {
			const meta = await lstat(manifestPath).catch(() => undefined);
			if (!meta || !meta.isFile() || meta.isSymbolicLink() || meta.size > maxManifestBytes) {
				manifestParsedCache.delete(mKey);
				return undefined;
			}
			const devFloor = floorForDevice(meta.dev, safeFloor, safeFloorsByDev);
			if (devFloor !== undefined && stampedFileTime(meta, platform) < devFloor && meta.ino > 0) {
				const hit = manifestParsedCache.get(mKey);
				if (hit && hit.dev === meta.dev && hit.ino === meta.ino && hit.mtimeMs === meta.mtimeMs && hit.ctimeMs === meta.ctimeMs && hit.size === meta.size) {
					return hit.parsed;
				}
			}
			const text = await readManifestText(manifestPath);
			const parsed = text !== undefined ? parseManifestDependencies(text, platform) : undefined;
			const after = await lstat(manifestPath).catch(() => undefined);
			const afterFloor = after ? floorForDevice(after.dev, safeFloor, safeFloorsByDev) : undefined;
			if (after && after.isFile() && !after.isSymbolicLink() && afterFloor !== undefined && stampedFileTime(after, platform) < afterFloor && after.ino > 0
				&& after.dev === meta.dev && after.ino === meta.ino && after.mtimeMs === meta.mtimeMs && after.ctimeMs === meta.ctimeMs && after.size === meta.size) {
				if (manifestParsedCache.size >= 1024) {
					const oldest = manifestParsedCache.keys().next().value;
					if (oldest !== undefined) { manifestParsedCache.delete(oldest); }
				}
				manifestParsedCache.set(mKey, { dev: meta.dev, ino: meta.ino, mtimeMs: meta.mtimeMs, ctimeMs: meta.ctimeMs, size: meta.size, parsed });
			} else {
				manifestParsedCache.delete(mKey);
			}
			return parsed;
		}
		const text = await readManifestText(manifestPath);
		return text !== undefined ? parseManifestDependencies(text, platform) : undefined;
	};
	let refreshQueue: Promise<void> = Promise.resolve();
	let coalescedBackgroundRefresh: Promise<void> | undefined;
	/**
	 * Resolves `seedRoots` and their transitive validated `[dependencies]` `path = "..."` targets (`Tsuzuri.toml`),
	 * including declared dependency directories whose marker does not exist yet (`E1032`). When `onlySeedClosure` is true
	 * (`prepare`), only `seedRoots` and their transitive dependencies are traversed while reusing cachedmanifest data.
	 */
	const waitForValueWithSignal = async <T>(promise: Promise<T>, signal?: AbortSignal): Promise<T | undefined> => {
		if (!signal) { return promise; }
		if (signal.aborted) {
			void promise.catch(() => undefined);
			return undefined;
		}
		return new Promise<T | undefined>((resolve, reject) => {
			let settled = false;
			const onAbort = () => {
				if (settled) { return; }
				settled = true;
				resolve(undefined);
			};
			signal.addEventListener('abort', onAbort, { once: true });
			void promise.then(
				value => {
					if (settled) { return; }
					settled = true;
					signal.removeEventListener('abort', onAbort);
					resolve(value);
				},
				err => {
					if (settled) { return; }
					settled = true;
					signal.removeEventListener('abort', onAbort);
					reject(err);
				},
			);
		});
	};
	const refreshAllowedPackages = (
		seedRoots: readonly string[] = [],
		onlySeedClosure = false,
		safeFloor?: number,
		safeFloorsByDev?: ReadonlyMap<number, number>,
		signal?: AbortSignal,
	): Promise<{ allForSeeds: string[]; depsByRoot: Map<string, string[]>; perRootAllowed: Map<string, Set<string>>; rootsWithRemoteDeps: Set<string> }> => {
		for (const root of seedRoots) {
			const normalized = paths.normalize(root);
			trackedSeedRoots.set(memberKey(normalized), normalized);
		}
		const emptyResult = () => ({
			allForSeeds: [] as string[],
			depsByRoot: new Map<string, string[]>(),
			perRootAllowed: new Map<string, Set<string>>(),
			rootsWithRemoteDeps: new Set<string>(),
		});
		const runRefresh = async () => {
			if (signal?.aborted) { return emptyResult(); }
			const effectiveFloor = safeFloor ?? (!env.now ? clockNow() : env.now());
			const wsDirs = (vscode.workspace.workspaceFolders ?? []).map(f => f.uri.fsPath);
			const effectiveFloorsByDev = safeFloorsByDev ?? sampleClocksForPaths([...seedRoots, ...roots.keys(), ...wsDirs], effectiveFloor);
			const localRawByKey = new Map<string, string>(onlySeedClosure ? globalPkgRawByKey : []);
			const localEdges = new Map<string, string[]>(onlySeedClosure ? globalPkgEdges : []);
			const localRemoteDeps = new Set<string>(onlySeedClosure ? globalPkgRemoteDeps : []);
			const localDeclaredByPkg = new Map<string, Set<string>>(onlySeedClosure ? [...globalDeclaredByPkg].map(([k, v]) => [k, new Set(v)]) : []);
			const localLoaded = new Set<string>(onlySeedClosure ? globalPkgLoaded : []);
			const queue: string[] = [];
			const queued = new Set<string>();
			const enqueueActive = (candidate: string) => {
				const normalized = paths.normalize(candidate);
				const key = memberKey(normalized);
				localRawByKey.set(key, normalized);
				if (!queued.has(key)) {
					queued.add(key);
					queue.push(normalized);
				}
			};
			const recordMissingCandidate = (candidate: string) => {
				const normalized = paths.normalize(candidate);
				const key = memberKey(normalized);
				localRawByKey.set(key, normalized);
				localEdges.delete(key);
				localRemoteDeps.delete(key);
				localDeclaredByPkg.delete(key);
			};
			if (onlySeedClosure) {
				for (const root of seedRoots) { enqueueActive(root); }
				for (const root of roots.keys()) {
					if (!localLoaded.has(memberKey(root))) { enqueueActive(root); }
				}
			} else {
				for (const root of roots.keys()) { enqueueActive(root); }
				for (const root of trackedSeedRoots.values()) { enqueueActive(root); }
				for (const root of seedRoots) { enqueueActive(root); }
			}
			for (let i = 0; i < queue.length && i < 1024; i++) {
				if (signal?.aborted) { return emptyResult(); }
				const pkg = queue[i];
				const pkgKey = memberKey(pkg);
				const parsedDeps = await waitForValueWithSignal(loadManifestDepsCached(pkg, effectiveFloor, effectiveFloorsByDev), signal);
				if (signal?.aborted) { return emptyResult(); }
				localLoaded.add(pkgKey);
				if (!parsedDeps) {
					localEdges.delete(pkgKey);
					localRemoteDeps.delete(pkgKey);
					localDeclaredByPkg.delete(pkgKey);
					continue;
				}
				if (parsedDeps.hasGitOrRegistry) { localRemoteDeps.add(pkgKey); }
				else { localRemoteDeps.delete(pkgKey); }
				const directDeps: string[] = [];
				const pkgDeclared = new Set<string>();
				for (const rel of parsedDeps.paths) {
					if (signal?.aborted) { return emptyResult(); }
					pkgDeclared.add(memberKey(paths.resolve(pkg, rel)));
					const resolved = await waitForValueWithSignal(resolveDependencyDir(pkg, rel), signal);
					if (signal?.aborted) { return emptyResult(); }
					if (!resolved) { continue; }
					pkgDeclared.add(memberKey(resolved.dir));
					if (resolved.exists) {
						enqueueActive(resolved.dir);
					} else {
						recordMissingCandidate(resolved.dir);
					}
					directDeps.push(memberKey(resolved.dir));
				}
				localEdges.set(pkgKey, directDeps);
				localDeclaredByPkg.set(pkgKey, pkgDeclared);
			}
			if (signal?.aborted) { return emptyResult(); }
			if (!onlySeedClosure) {
				globalPkgLoaded.clear();
				globalPkgRawByKey.clear();
				globalPkgEdges.clear();
				globalPkgRemoteDeps.clear();
				globalDeclaredByPkg.clear();
			}
			for (const k of localLoaded) { globalPkgLoaded.add(k); }
			for (const [k, v] of localRawByKey) { globalPkgRawByKey.set(k, v); }
			for (const [k, v] of localEdges) { globalPkgEdges.set(k, v); }
			for (const k of queued) {
				if (!localEdges.has(k)) { globalPkgEdges.delete(k); }
				if (localRemoteDeps.has(k)) { globalPkgRemoteDeps.add(k); }
				else { globalPkgRemoteDeps.delete(k); }
				const decl = localDeclaredByPkg.get(k);
				if (decl) { globalDeclaredByPkg.set(k, decl); }
				else { globalDeclaredByPkg.delete(k); }
			}
			const computeClosure = (startRaw: string): { keys: Set<string>; raws: string[]; hasRemote: boolean } => {
				const startKey = memberKey(startRaw);
				const seen = new Set<string>([startKey]);
				const raws: string[] = [];
				let hasRemote = false;
				const bfs = [startKey];
				for (let j = 0; j < bfs.length; j++) {
					const cur = bfs[j];
					if (globalPkgRemoteDeps.has(cur)) { hasRemote = true; }
					raws.push(globalPkgRawByKey.get(cur) ?? paths.normalize(startRaw));
					for (const nextKey of globalPkgEdges.get(cur) ?? []) {
						if (!seen.has(nextKey)) { seen.add(nextKey); bfs.push(nextKey); }
					}
				}
				return { keys: seen, raws, hasRemote };
			};
			const nextByRoot = new Map<string, Set<string>>();
			const nextAllowed = new Set<string>();
			const rootsWithRemoteDeps = new Set<string>();
			for (const root of new Set([...roots.keys(), ...trackedSeedRoots.values(), ...seedRoots])) {
				const closure = computeClosure(root);
				nextByRoot.set(memberKey(root), closure.keys);
				for (const k of closure.keys) { nextAllowed.add(k); }
				if (closure.hasRemote) { rootsWithRemoteDeps.add(memberKey(root)); }
			}
			const nextDeclaredManifestDirs = new Set<string>();
			for (const [pkgKey, set] of globalDeclaredByPkg) {
				if (nextAllowed.has(pkgKey)) {
					for (const dk of set) { nextDeclaredManifestDirs.add(dk); }
				}
			}
			allowedPackages.clear();
			for (const key of nextAllowed) { allowedPackages.add(key); }
			declaredManifestDirs.clear();
			for (const key of nextDeclaredManifestDirs) { declaredManifestDirs.add(key); }
			allowedByRoot.clear();
			for (const [k, set] of nextByRoot) { allowedByRoot.set(k, set); }
			pruneDisallowedKnownMembers();
			const allSeedKeys = new Set<string>();
			const depsByRoot = new Map<string, string[]>();
			for (const seed of seedRoots) {
				const { keys, raws, hasRemote } = computeClosure(seed);
				for (const k of keys) { allSeedKeys.add(k); }
				depsByRoot.set(memberKey(seed), raws);
				if (hasRemote) { rootsWithRemoteDeps.add(memberKey(seed)); }
			}
			return {
				allForSeeds: [...allSeedKeys].map(k => globalPkgRawByKey.get(k) ?? k),
				depsByRoot,
				perRootAllowed: new Map([...nextByRoot].map(([k, set]) => [k, new Set(set)])),
				rootsWithRemoteDeps,
			};
		};
		const task = refreshQueue.then(runRefresh, runRefresh);
		refreshQueue = task.then(() => undefined, () => undefined);
		if (signal) {
			return waitForValueWithSignal(task, signal).then(res => res ?? emptyResult());
		}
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
	interface ListedDirResult {
		entries: { name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }[];
		dirStamp?: DirScanStamp;
		truncated?: boolean;
	}
	const toDirScanStamp = (meta: { mtimeMs: number; ctimeMs: number; birthtimeMs?: number; dev?: number; ino?: number }): DirScanStamp => ({
		time: stampedFileTime(meta, platform),
		mtimeMs: meta.mtimeMs,
		ctimeMs: meta.ctimeMs,
		birthtimeMs: meta.birthtimeMs,
		dev: meta.dev,
		ino: meta.ino,
	});
	const listDirEntries = async (
		directory: string,
		allowSymlinkDir = false,
		safeClockFloor?: number,
		safeFloorsByDev?: ReadonlyMap<number, number>,
		maxEntries = 24576,
	): Promise<ListedDirResult> => {
		const effectiveCap = Math.max(64, maxEntries);
		if (env.readDirectory) {
			const source = env.readDirectory(directory, effectiveCap);
			const entries: { name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }[] = [];
			let truncated = false;
			if (source && typeof (source as AsyncIterable<unknown>)[Symbol.asyncIterator] === 'function') {
				for await (const item of source as AsyncIterable<{ name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }>) {
					if (entries.length >= effectiveCap) {
						truncated = true;
						break;
					}
					entries.push(item);
				}
			} else {
				const arr = await (source as Promise<{ name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }[]>);
				if (arr.length > effectiveCap) {
					entries.push(...arr.slice(0, effectiveCap));
					truncated = true;
				} else {
					entries.push(...arr);
				}
			}
			const dirMeta = await (allowSymlinkDir ? statFile(directory) : (lstatFile ? lstatFile(directory) : statFile(directory))).catch(() => undefined);
			return {
				entries,
				dirStamp: dirMeta ? toDirScanStamp(dirMeta) : undefined,
				truncated,
			};
		}
		const dirKey = memberKey(directory);
		let dirMeta;
		try {
			dirMeta = allowSymlinkDir ? await stat(directory) : await lstat(directory);
			if ((!allowSymlinkDir && dirMeta.isSymbolicLink()) || !dirMeta.isDirectory()) {
				throw Object.assign(new Error('not a directory'), { code: 'ENOTDIR' });
			}
			const dirTime = stampedFileTime(dirMeta, platform);
			const devFloor = floorForDevice(dirMeta.dev, safeClockFloor, safeFloorsByDev);
			if (devFloor !== undefined && dirTime < devFloor && dirMeta.ino > 0) {
				const cached = dirListingCache.get(dirKey);
				if (cached && cached.dev === dirMeta.dev && cached.ino === dirMeta.ino && cached.mtimeMs === dirMeta.mtimeMs && cached.ctimeMs === dirMeta.ctimeMs && cached.entries.length <= effectiveCap) {
					return { entries: cached.entries, dirStamp: toDirScanStamp(dirMeta), truncated: false };
				}
			}
		} catch (err) {
			dirListingCache.delete(dirKey);
			throw err;
		}
		const mapped: { name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }[] = [];
		let truncated = false;
		const dirHandle = await opendir(directory, { bufferSize: 64 });
		for await (const entry of dirHandle) {
			if (mapped.length >= effectiveCap) {
				truncated = true;
				break;
			}
			mapped.push({
				name: entry.name,
				kind: entry.isSymbolicLink() ? 'symlink' : entry.isDirectory() ? 'directory' : entry.isFile() ? 'file' : 'other',
			});
		}
		let postDirStamp: DirScanStamp | undefined;
		try {
			const afterMeta = allowSymlinkDir ? await stat(directory) : await lstat(directory);
			if ((allowSymlinkDir || !afterMeta.isSymbolicLink()) && afterMeta.isDirectory()) {
				const finalTime = stampedFileTime(afterMeta, platform);
				postDirStamp = toDirScanStamp(afterMeta);
				const afterFloor = floorForDevice(afterMeta.dev, safeClockFloor, safeFloorsByDev);
				if (
					!truncated
					&& afterFloor !== undefined
					&& finalTime < afterFloor
					&& afterMeta.ino > 0
					&& afterMeta.dev === dirMeta.dev
					&& afterMeta.ino === dirMeta.ino
					&& afterMeta.mtimeMs === dirMeta.mtimeMs
					&& afterMeta.ctimeMs === dirMeta.ctimeMs
				) {
					dirListingCache.set(dirKey, { dev: dirMeta.dev, ino: dirMeta.ino, mtimeMs: dirMeta.mtimeMs, ctimeMs: dirMeta.ctimeMs, entries: mapped });
				} else {
					dirListingCache.delete(dirKey);
				}
			} else {
				dirListingCache.delete(dirKey);
			}
		} catch {
			dirListingCache.delete(dirKey);
		}
		return { entries: mapped, dirStamp: postDirStamp, truncated };
	};
	const addChildDir = (childDirs: Map<string, Set<string>>, parentKey: string, childKey: string) => {
		let set = childDirs.get(parentKey);
		if (!set) { childDirs.set(parentKey, set = new Set<string>()); }
		set.add(childKey);
	};
	const markSkippedDir = (snap: RunSnapshot, dirKey: string, dirRaw?: string, cap = 16384) => {
		if (!snap.scannedDirs.has(dirKey) && (snap.skippedDirs.has(dirKey) || snap.skippedDirs.size < cap)) {
			snap.skippedDirs.add(dirKey);
			if (dirRaw !== undefined) { snap.skippedDirRaws.set(dirKey, dirRaw); }
		}
	};
	const hasRegularGraphMarker = async (
		directory: string,
		entries: readonly { name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }[],
	): Promise<boolean> => {
		if (!entries.some(entry => entry.name.toLowerCase() === '.tsuzuri-kg')) { return false; }
		if (!lstatFile) {
			return entries.some(entry => entry.name.toLowerCase() === '.tsuzuri-kg' && entry.kind === 'file');
		}
		return lstatFile(paths.join(directory, '.tsuzuri-kg')).then(m => m.isFile() && !m.isSymbolicLink(), () => false);
	};
	interface ScanBudget {
		dirsVisited: number;
		maxDirs: number;
		filesMatched: number;
		maxFiles: number;
		safeClockFloor: number;
		safeFloorsByDev?: ReadonlyMap<number, number>;
		signal?: AbortSignal;
	}
	interface PathIndexLike {
		overlaps(rawPath: string): boolean;
	}
	const scanBaseInto = async (base: string, snap: RunSnapshot, deletions?: PathIndexLike, budget?: ScanBudget) => {
		if (budget?.signal?.aborted) { return; }
		if (env.listFiles) {
			const listSeq = ++observationSeq;
			const raw = await env.listFiles(base);
			const normalized = Array.isArray(raw) ? { files: raw, nonRegularFiles: undefined, complete: true, scannedDirs: undefined, childDirs: undefined, skippedDirs: undefined } : raw;
			const complete = normalized.complete ?? true;
			if (normalized.skippedDirs) {
				for (const d of normalized.skippedDirs) { markSkippedDir(snap, memberKey(d), d); }
			}
			if (normalized.childDirs) {
				for (const [parent, children] of Object.entries(normalized.childDirs)) {
					for (const child of children) { addChildDir(snap.childDirs, memberKey(parent), memberKey(child)); }
				}
			}
			const allListed = [...normalized.files, ...(normalized.nonRegularFiles ?? [])];
			if (normalized.scannedDirs) {
				for (const dir of normalized.scannedDirs) {
					const k = memberKey(dir);
					snap.scannedDirs.add(k);
					snap.scannedDirRaws.set(k, dir);
					snap.probedChildDirs.delete(k);
					snap.probedDirRaws.delete(k);
					snap.dirScannedAtSeq.set(k, listSeq);
					const dm = await statFile(dir).catch(() => undefined);
					if (dm) { snap.dirTimesAtScan.set(k, toDirScanStamp(dm)); }
					snap.skippedDirs.delete(k);
					snap.skippedDirRaws.delete(k);
					if (!snap.childDirs.has(k)) { snap.childDirs.set(k, new Set<string>()); }
				}
			} else if (complete) {
				const baseKey = memberKey(base);
				snap.scannedDirs.add(baseKey);
				snap.scannedDirRaws.set(baseKey, base);
				snap.probedChildDirs.delete(baseKey);
				snap.probedDirRaws.delete(baseKey);
				snap.dirScannedAtSeq.set(baseKey, listSeq);
				const baseDm = await statFile(base).catch(() => undefined);
				if (baseDm) { snap.dirTimesAtScan.set(baseKey, toDirScanStamp(baseDm)); }
				snap.skippedDirs.delete(baseKey);
				snap.skippedDirRaws.delete(baseKey);
				if (!snap.childDirs.has(baseKey)) { snap.childDirs.set(baseKey, new Set<string>()); }
				for (const file of allListed) {
					let dir = paths.dirname(file);
					while (inRoot(base, dir, platform)) {
						const dk = memberKey(dir);
						snap.scannedDirs.add(dk);
						snap.scannedDirRaws.set(dk, dir);
						snap.probedChildDirs.delete(dk);
						snap.probedDirRaws.delete(dk);
						snap.dirScannedAtSeq.set(dk, listSeq);
						if (!snap.dirTimesAtScan.has(dk)) {
							const dm = await statFile(dir).catch(() => undefined);
							if (dm) { snap.dirTimesAtScan.set(dk, toDirScanStamp(dm)); }
						}
						snap.skippedDirs.delete(dk);
						snap.skippedDirRaws.delete(dk);
						if (!snap.childDirs.has(dk)) { snap.childDirs.set(dk, new Set<string>()); }
						if (dk === baseKey || paths.dirname(dir) === dir) { break; }
						const parentDir = paths.dirname(dir);
						addChildDir(snap.childDirs, memberKey(parentDir), dk);
						dir = parentDir;
					}
				}
			}
			for (const d of ignoredScanDirs) {
				const p = paths.join(base, d);
				markSkippedDir(snap, memberKey(p), p);
			}
			const kgDir = paths.join(base, 'target', 'tz', 'kg');
			markSkippedDir(snap, memberKey(kgDir), kgDir);
			for (const file of normalized.files) {
				if (!projectFile(file)) { continue; }
				const key = memberKey(file);
				snap.files.add(key);
				snap.rawFiles.set(key, file);
				if (!deletions || !deletions.overlaps(file)) { addKnownMember(key, file, false); }
			}
			for (const file of normalized.nonRegularFiles ?? []) {
				if (!projectFile(file)) { continue; }
				const key = memberKey(file);
				snap.files.add(key);
				snap.nonRegularFiles.set(key, file);
				if (!deletions || !deletions.overlaps(file)) { addKnownMember(key, file, false); }
			}
			return;
		}
		if (snap.scannedDirs.has(memberKey(base))) { return; }
		const floor = budget?.safeClockFloor;
		const floorsByDev = budget?.safeFloorsByDev;
		const maxDirs = budget?.maxDirs ?? 8192;
		const maxFiles = budget?.maxFiles ?? 16384;
		const computeEntryBudget = () => Math.max(64, (maxDirs - (budget ? budget.dirsVisited : 0)) + (maxFiles - (budget ? budget.filesMatched : 0)));
		// If `base` itself is a declared dependency directory that does not exist yet (`E1032`), record its nearest
		// existing ancestor's child directories in `probedChildDirs` (separate from `scannedDirs`, so `anc`'s own files are
		// not treated as fully scanned and a subsequent workspace scan still traverses `anc`).
		let startBase = base;
		const baseListSeq = ++observationSeq;
		let baseListed: ListedDirResult | undefined;
		try {
			baseListed = await listDirEntries(base, true, floor, floorsByDev, computeEntryBudget());
		} catch (firstErr) {
			if (!isMissingError(firstErr)) { return; }
			let anc = paths.dirname(base);
			while (anc !== startBase) {
				if (budget?.signal?.aborted) { return; }
				const ancSeq = ++observationSeq;
				let ancListed;
				try { ancListed = await listDirEntries(anc, true, floor, floorsByDev, computeEntryBudget()); } catch (err) {
					if (isMissingError(err)) { startBase = anc; anc = paths.dirname(anc); continue; }
					return;
				}
				const ancKey = memberKey(anc);
				snap.dirScannedAtSeq.set(ancKey, ancSeq);
				if (ancListed.dirStamp) { snap.dirTimesAtScan.set(ancKey, ancListed.dirStamp); }
				if (ancListed.truncated) { snap.partiallyIndexedDirs.add(ancKey); }
				snap.probedDirRaws.set(ancKey, anc);
				if (!snap.probedChildDirs.has(ancKey)) { snap.probedChildDirs.set(ancKey, new Set<string>()); }
				for (const entry of ancListed.entries) {
					const childRaw = paths.join(anc, entry.name);
					const childKey = memberKey(childRaw);
					if (entry.kind === 'directory') { addChildDir(snap.probedChildDirs, ancKey, childKey); }
					else if (entry.kind === 'symlink' || entry.kind === 'other') {
						addChildDir(snap.probedChildDirs, ancKey, childKey);
						markSkippedDir(snap, childKey, childRaw);
					}
				}
				return;
			}
			return;
		}
		const frontier: [string, number, ListedDirResult | undefined, number | undefined][] = [[base, 0, baseListed, baseListSeq]];
		let head = 0;
		while (head < frontier.length) {
			if (budget?.signal?.aborted) { return; }
			const remainingDirs = maxDirs - (budget ? budget.dirsVisited : 0);
			if (remainingDirs <= 0 || (budget && budget.filesMatched >= maxFiles)) {
				for (let u = head; u < frontier.length; u++) {
					const unvisited = frontier[u][0];
					markSkippedDir(snap, memberKey(unvisited), unvisited, maxDirs);
				}
				return;
			}
			const take = Math.min(frontier.length - head, 64, remainingDirs);
			const batch = frontier.slice(head, head + take);
			head += take;
			if (budget) { budget.dirsVisited += batch.length; }
			let batchQueued = 0;
			const maxBatchQueue = Math.max(0, maxDirs - (budget ? budget.dirsVisited : 0) - (frontier.length - head));
			const nextLevel = await Promise.all(batch.map(async ([directory, depth, preloaded, preloadedSeq]) => {
				const dirKey = memberKey(directory);
				if (snap.scannedDirs.has(dirKey)) { return [] as [string, number, undefined, undefined][]; }
				if (depth >= 32 || (budget && budget.filesMatched >= maxFiles)) {
					markSkippedDir(snap, dirKey, directory, maxDirs);
					return [] as [string, number, undefined, undefined][];
				}
				const scanSeq = preloadedSeq ?? ++observationSeq;
				let listed = preloaded;
				if (!listed) {
					try { listed = await listDirEntries(directory, depth === 0, floor, floorsByDev, computeEntryBudget()); } catch { return [] as [string, number, undefined, undefined][]; }
				}
				const entries = listed.entries;
				const hasKg = depth > 0 && (await hasRegularGraphMarker(directory, entries)
					|| (listed.truncated === true && lstatFile !== undefined && await lstatFile(paths.join(directory, '.tsuzuri-kg')).then(m => m.isFile() && !m.isSymbolicLink(), () => false)));
				if (hasKg) {
					markSkippedDir(snap, dirKey, directory, maxDirs);
					return [] as [string, number, undefined, undefined][];
				}
				let hitFileCap = false;
				let hitDirCap = Boolean(listed.truncated);
				const children: [string, number, undefined, undefined][] = [];
				const recordedChildDirKeys: string[] = [];
				for (const entry of entries) {
					const child = paths.join(directory, entry.name);
					const childKey = memberKey(child);
					if (entry.kind === 'directory') {
						if (ignoredScanDirs.has(entry.name)) {
							if (snap.skippedDirs.size < maxDirs) {
								markSkippedDir(snap, childKey, child, maxDirs);
								recordedChildDirKeys.push(childKey);
							} else {
								hitDirCap = true;
							}
							continue;
						}
						if (entry.name.startsWith('.') && !([...allowedPackages].some(pkg => inRoot(child, pkg, platform)))) {
							if (snap.skippedDirs.size < maxDirs) {
								markSkippedDir(snap, childKey, child, maxDirs);
								recordedChildDirKeys.push(childKey);
							} else {
								hitDirCap = true;
							}
							continue;
						}
						if (snap.scannedDirs.has(childKey)) {
							recordedChildDirKeys.push(childKey);
						} else if (batchQueued < maxBatchQueue) {
							batchQueued++;
							recordedChildDirKeys.push(childKey);
							children.push([child, depth + 1, undefined, undefined]);
						} else {
							hitDirCap = true;
						}
					} else {
						if (entry.kind === 'symlink' || entry.kind === 'other') {
							if (snap.skippedDirs.size < maxDirs) {
								markSkippedDir(snap, childKey, child, maxDirs);
								recordedChildDirKeys.push(childKey);
							} else {
								hitDirCap = true;
							}
						}
						if (projectFile(child) && affectsPackage(base, child, isAllowedPackage, platform)) {
							if (budget && budget.filesMatched >= maxFiles) {
								hitFileCap = true;
								break;
							}
							if (budget) { budget.filesMatched++; }
							snap.files.add(childKey);
							if (entry.kind === 'file') {
								snap.rawFiles.set(childKey, child);
							} else {
								snap.nonRegularFiles.set(childKey, child);
							}
							if (!deletions || !deletions.overlaps(child)) { addKnownMember(childKey, child, false); }
						} else if (affectsPackage(base, child, isAllowedPackage, platform)) {
							if (snap.presentOtherEntries.size >= maxFiles) {
								hitFileCap = true;
								break;
							}
							snap.presentOtherEntries.set(childKey, child);
						}
					}
				}
				if (hitFileCap) {
					markSkippedDir(snap, dirKey, directory, maxDirs);
					return [] as [string, number, undefined, undefined][];
				}
				snap.scannedDirs.add(dirKey);
				snap.scannedDirRaws.set(dirKey, directory);
				if (hitDirCap) { snap.partiallyIndexedDirs.add(dirKey); }
				else { snap.partiallyIndexedDirs.delete(dirKey); }
				snap.probedChildDirs.delete(dirKey);
				snap.probedDirRaws.delete(dirKey);
				snap.dirScannedAtSeq.set(dirKey, scanSeq);
				if (listed.dirStamp) { snap.dirTimesAtScan.set(dirKey, listed.dirStamp); }
				snap.skippedDirs.delete(dirKey);
				snap.skippedDirRaws.delete(dirKey);
				if (!snap.childDirs.has(dirKey)) { snap.childDirs.set(dirKey, new Set<string>()); }
				for (const ck of recordedChildDirKeys) {
					addChildDir(snap.childDirs, dirKey, ck);
				}
				return children;
			}));
			for (const children of nextLevel) {
				for (const child of children) { frontier.push(child); }
			}
		}
	};
	const trace: string[] = [];
	const tracing = () => env.trace ?? (process.env.TSUZURI_TRACE_WORKFLOW === '1');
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
	let clockDev: number | undefined;
	let clockSampleSeq = 0;
	/**
	 * Reads the file system's own modification-time clock so `begin` compares on the same clock as `stamped`: on Windows
	 * Server VMs, NTFS `LastWriteTime` can differ from V8's `Date.now()` by up to one 15.6 ms system-timer tick (G42).
	 * On Windows, NTFS is only guaranteed to commit `LastWriteTime` when the writing handle closes, so each Windows sample
	 * writes and closes an exclusively-created file inside a private `mkdtempSync` directory before reading `statSync`.
	 */
	interface VolumeProbe {
		dir: string;
		fd?: number;
		file?: string;
		createdParent?: string;
	}
	const volumeProbes = new Map<number, VolumeProbe>();
	const probeSampleInDir = (dir: string, holder: { fd?: number; file?: string }): { time: number; dev: number } => {
		if (platform === 'win32') {
			const samplePath = path.join(dir, `probe-${++clockSampleSeq}`);
			const fd = openSync(samplePath, fsConstants.O_CREAT | fsConstants.O_EXCL | fsConstants.O_WRONLY, 0o600);
			try {
				writeSync(fd, clockProbeByte, 0, 1);
			} finally {
				closeSync(fd);
			}
			try {
				const st = statSync(samplePath);
				return { time: stampedFileTime(st, platform), dev: st.dev };
			} finally {
				try { unlinkSync(samplePath); } catch { /* ignore */ }
			}
		}
		if (holder.fd === undefined) {
			const target = path.join(dir, 'probe');
			holder.fd = openSync(target, fsConstants.O_CREAT | fsConstants.O_EXCL | fsConstants.O_RDWR, 0o600);
			holder.file = target;
		}
		writeSync(holder.fd, clockProbeByte, 0, 1, 0);
		const st = fstatSync(holder.fd);
		return { time: stampedFileTime(st, platform), dev: st.dev };
	};
	const clockNow = (): number => {
		if (env.now) { return env.now(); }
		try {
			if (clockDir === undefined) {
				clockDir = mkdtempSync(path.join(os.tmpdir(), '.tsuzuri-clock-'));
			}
			const holder = { fd: clockFd, file: clockPath };
			const sampled = probeSampleInDir(clockDir, holder);
			clockFd = holder.fd;
			clockPath = holder.file;
			clockDev = sampled.dev;
			return sampled.time;
		} catch {
			clockDev = undefined;
			if (clockFd !== undefined) {
				try { closeSync(clockFd); } catch { /* ignore */ }
				clockFd = undefined;
			}
			clockPath = undefined;
			clockDir = undefined;
			return Date.now();
		}
	};
	/**
	 * Samples the filesystem modification-time clock on each distinct volume containing `rootsOrFolders` (such as `D:` vs
	 * `C:` on Windows CI or `ext4` `/home` vs `tmpfs` `/tmp` on Linux), placing a private `.tsuzuri/.clock-*` probe only on
	 * volumes that differ from `os.tmpdir()`'s `clockDev`.
	 */
	const sampleClocksForPaths = (dirs: readonly string[], primaryTime: number): Map<number, number> => {
		const map = new Map<number, number>();
		if (clockDev !== undefined) { map.set(clockDev, primaryTime); }
		if (env.clocksByDev) {
			for (const [devId, devTime] of env.clocksByDev()) { map.set(devId, devTime); }
			return map;
		}
		if (env.now || env.listFiles) { return map; }
		for (const rawDir of dirs) {
			try {
				const st = lstatSync(rawDir);
				if (st.isSymbolicLink() || !st.isDirectory()) { continue; }
				if (map.has(st.dev)) { continue; }
				const createProbeForRawDir = (): VolumeProbe | undefined => {
					const tsuzuriDir = path.join(rawDir, '.tsuzuri');
					let createdParent: string | undefined;
					try {
						const tst = lstatSync(tsuzuriDir);
						if (tst.isSymbolicLink() || !tst.isDirectory()) { return undefined; }
					} catch (err) {
						if (!isMissingError(err)) { return undefined; }
						mkdirSync(tsuzuriDir, { mode: 0o700 });
						createdParent = tsuzuriDir;
					}
					const probeDir = mkdtempSync(path.join(tsuzuriDir, `.clock-${process.pid}-`));
					const fresh: VolumeProbe = { dir: probeDir, createdParent };
					volumeProbes.set(st.dev, fresh);
					return fresh;
				};
				let vp = volumeProbes.get(st.dev) ?? createProbeForRawDir();
				if (!vp) { continue; }
				try {
					const sampled = probeSampleInDir(vp.dir, vp);
					map.set(sampled.dev, sampled.time);
				} catch {
					// Evict broken/deleted volume probe so `rawDir` (or another root on `st.dev`) can immediately supply a new one.
					if (vp.fd !== undefined) {
						try { closeSync(vp.fd); } catch { /* ignore */ }
					}
					volumeProbes.delete(st.dev);
					vp = createProbeForRawDir();
					if (vp) {
						const sampled = probeSampleInDir(vp.dir, vp);
						map.set(sampled.dev, sampled.time);
					}
				}
			} catch {
				// Volume may be read-only or inaccessible; cross-volume fallback applies.
			}
		}
		return map;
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
	/**
	 * Ancestor-indexed path set supporting O(1) exact/subtree existence checks (`hasUnder`) and O(affected + depth)
	 * subtree removals (`removeUnder`) without scanning unrelated members on delete storms.
	 */
	class PathTreeIndex implements PathIndexLike {
		readonly entries = new Set<string>();
		readonly rawByKey = new Map<string, string>();
		readonly childrenByDir = new Map<string, Set<string>>();

		get size(): number { return this.entries.size; }

		add(rawPath: string) {
			const norm = paths.normalize(rawPath);
			const key = memberKey(norm);
			this.entries.add(key);
			this.rawByKey.set(key, norm);
			let cur = norm;
			for (;;) {
				const parent = paths.dirname(cur);
				if (parent === cur) { break; }
				const ck = memberKey(cur);
				const pk = memberKey(parent);
				let set = this.childrenByDir.get(pk);
				if (!set) { this.childrenByDir.set(pk, set = new Set<string>()); }
				const alreadyLinked = set.has(ck);
				set.add(ck);
				if (alreadyLinked) { break; }
				cur = parent;
			}
		}

		hasExact(key: string): boolean { return this.entries.has(key); }

		hasUnder(rawPath: string): boolean {
			const key = memberKey(paths.normalize(rawPath));
			return this.entries.has(key) || (this.childrenByDir.get(key)?.size ?? 0) > 0;
		}

		hasAncestor(rawPath: string): boolean {
			let cur = paths.normalize(rawPath);
			for (;;) {
				if (this.entries.has(memberKey(cur))) { return true; }
				const parent = paths.dirname(cur);
				if (parent === cur) { return false; }
				cur = parent;
			}
		}

		overlaps(rawPath: string): boolean {
			return this.hasUnder(rawPath) || this.hasAncestor(rawPath);
		}

		removeUnder(rawPath: string) {
			const norm = paths.normalize(rawPath);
			const targetKey = memberKey(norm);
			if (!this.entries.has(targetKey) && !this.childrenByDir.has(targetKey)) { return; }
			const stack = [targetKey];
			while (stack.length) {
				const k = stack.pop()!;
				this.entries.delete(k);
				this.rawByKey.delete(k);
				const kids = this.childrenByDir.get(k);
				if (kids) {
					this.childrenByDir.delete(k);
					for (const child of kids) { stack.push(child); }
				}
			}
			let cur = norm;
			for (;;) {
				const parent = paths.dirname(cur);
				if (parent === cur) { break; }
				const ck = memberKey(cur);
				const pk = memberKey(parent);
				const pset = this.childrenByDir.get(pk);
				if (!pset) { break; }
				if (!this.entries.has(ck) && !this.childrenByDir.has(ck)) {
					pset.delete(ck);
					if (pset.size === 0) {
						this.childrenByDir.delete(pk);
						cur = parent;
						continue;
					}
				}
				break;
			}
		}

		removeExact(rawPath: string) {
			const norm = paths.normalize(rawPath);
			const targetKey = memberKey(norm);
			if (!this.entries.delete(targetKey)) { return; }
			this.rawByKey.delete(targetKey);
			let cur = norm;
			for (;;) {
				const parent = paths.dirname(cur);
				if (parent === cur) { break; }
				const ck = memberKey(cur);
				const pk = memberKey(parent);
				const pset = this.childrenByDir.get(pk);
				if (!pset) { break; }
				if (!this.entries.has(ck) && !this.childrenByDir.has(ck)) {
					pset.delete(ck);
					if (pset.size === 0) {
						this.childrenByDir.delete(pk);
						cur = parent;
						continue;
					}
				}
				break;
			}
		}

		evictOldestIfOver(limit: number) {
			while (this.entries.size >= limit) {
				const oldestKey = this.entries.values().next().value;
				if (oldestKey === undefined) { break; }
				const raw = this.rawByKey.get(oldestKey) ?? oldestKey;
				this.removeExact(raw);
			}
		}

		clone(): PathTreeIndex {
			const copy = new PathTreeIndex();
			for (const k of this.entries) { copy.entries.add(k); }
			for (const [k, v] of this.rawByKey) { copy.rawByKey.set(k, v); }
			for (const [k, set] of this.childrenByDir) { copy.childrenByDir.set(k, new Set(set)); }
			return copy;
		}
	}

	const knownMembers = new PathTreeIndex();
	const knownMembersByRoot = new Map<string, PathTreeIndex>();
	const activeDeletedPaths = new PathTreeIndex();
	const pendingDeleteReconciles = new Map<string, number>();
	const withPendingDeleteReconcile = <T>(key: string, fn: () => Promise<T>): Promise<T> => {
		pendingDeleteReconciles.set(key, (pendingDeleteReconciles.get(key) ?? 0) + 1);
		return fn().finally(() => {
			const next = (pendingDeleteReconciles.get(key) ?? 1) - 1;
			if (next <= 0) { pendingDeleteReconciles.delete(key); }
			else { pendingDeleteReconciles.set(key, next); }
		});
	};
	const liveScannedDirs = new Set<string>();
	const liveScannedDirRaws = new Map<string, string>();
	const livePartiallyIndexedDirs = new Set<string>();
	const liveChildDirs = new Map<string, Set<string>>();
	const liveProbedChildDirs = new Map<string, Set<string>>();
	const liveSkippedDirs = new Set<string>();
	const livePendingCreatesByDir = new Map<string, number>();
	const liveEntries = new PathTreeIndex();
	const liveVersions = new Map<string, LiveVersionEntry>();
	const liveEditedKeys = new Set<string>();
	const isWatchedPath = (rawPath: string): boolean => {
		for (const folder of vscode.workspace.workspaceFolders ?? []) {
			if (inRoot(folder.uri.fsPath, rawPath, platform)) { return true; }
		}
		for (const root of roots.keys()) {
			if (inRoot(root, rawPath, platform)) { return true; }
		}
		return false;
	};
	const addLiveEntryBounded = (rawPath: string, limit = 32768) => {
		const norm = paths.normalize(rawPath);
		const key = memberKey(norm);
		if (liveEntries.hasExact(key)) { liveEntries.removeExact(norm); }
		while (liveEntries.size >= limit) {
			const oldestKey = liveEntries.entries.values().next().value;
			if (oldestKey === undefined) { break; }
			const evictedRaw = liveEntries.rawByKey.get(oldestKey) ?? oldestKey;
			liveEntries.removeExact(evictedRaw);
			const parentKey = memberKey(paths.dirname(evictedRaw));
			if (liveScannedDirs.delete(parentKey)) {
				liveScannedDirRaws.delete(parentKey);
				liveSkippedDirs.add(parentKey);
			}
		}
		liveEntries.add(norm);
	};
	const putLiveVersion = (key: string, entry: LiveVersionEntry) => {
		liveVersions.delete(key);
		if (liveVersions.size >= 16384) {
			const oldest = liveVersions.keys().next().value;
			if (oldest !== undefined) { liveVersions.delete(oldest); }
		}
		liveVersions.set(key, entry);
	};
	const removeUnderLiveIndex = (rawPath: string) => {
		const norm = paths.normalize(rawPath);
		const targetKey = memberKey(norm);
		const parentKey = memberKey(paths.dirname(norm));
		liveChildDirs.get(parentKey)?.delete(targetKey);
		liveProbedChildDirs.get(parentKey)?.delete(targetKey);
		const affectedKeys = new Set<string>([targetKey]);
		const stack = [targetKey];
		while (stack.length) {
			const k = stack.pop()!;
			for (const child of liveEntries.childrenByDir.get(k) ?? []) {
				if (!affectedKeys.has(child)) { affectedKeys.add(child); stack.push(child); }
			}
			for (const child of liveChildDirs.get(k) ?? []) {
				if (!affectedKeys.has(child)) { affectedKeys.add(child); stack.push(child); }
			}
		}
		liveEntries.removeUnder(norm);
		for (const k of affectedKeys) {
			liveVersions.delete(k);
			liveEditedKeys.delete(k);
			liveScannedDirs.delete(k);
			liveScannedDirRaws.delete(k);
			livePartiallyIndexedDirs.delete(k);
			liveChildDirs.delete(k);
			liveProbedChildDirs.delete(k);
			liveSkippedDirs.delete(k);
		}
	};
	const snapshotLiveBoundary = (): SaveBoundary => {
		const scannedDirs = new Set<string>();
		const scannedDirRaws = new Map<string, string>();
		const partiallyIndexedDirs = new Set<string>(livePartiallyIndexedDirs);
		const skippedDirs = new Set<string>();
		for (const sk of liveSkippedDirs) {
			if (skippedDirs.size < 8192) { skippedDirs.add(sk); }
		}
		for (const dk of liveScannedDirs) {
			if ((livePendingCreatesByDir.get(dk) ?? 0) > 0) {
				if (skippedDirs.size < 8192) { skippedDirs.add(dk); }
			} else {
				scannedDirs.add(dk);
				const dr = liveScannedDirRaws.get(dk);
				if (dr !== undefined) { scannedDirRaws.set(dk, dr); }
			}
		}
		const childDirs = new Map<string, Set<string>>();
		for (const [k, v] of liveChildDirs) { childDirs.set(k, new Set(v)); }
		const probedChildDirs = new Map<string, Set<string>>();
		for (const [k, v] of liveProbedChildDirs) {
			if ((livePendingCreatesByDir.get(k) ?? 0) === 0) { probedChildDirs.set(k, new Set(v)); }
		}
		return {
			seq: ++observationSeq,
			scannedDirs,
			scannedDirRaws,
			partiallyIndexedDirs,
			childDirs,
			probedChildDirs,
			skippedDirs,
			entries: liveEntries.clone(),
			versions: new Map(liveVersions),
			editedKeys: new Set(liveEditedKeys),
			confirmedAbsentAtStart: new Set<string>(),
			confirmedPresentAtStart: new Set<string>(),
			confirmedStartVersions: new Map<string, string>(),
		};
	};
	const deletedAtSeq = new Map<string, number>();
	const createdAtSeq = new Map<string, number>();
	const createdPathsIndex = new PathTreeIndex();
	const recordCreatedSeq = (rawPath: string, verifiedSeq?: number): number => {
		const norm = paths.normalize(rawPath);
		const key = memberKey(norm);
		const seq = verifiedSeq ?? ++observationSeq;
		const prev = createdAtSeq.get(key) ?? 0;
		if (seq <= prev) { return prev; }
		if (!createdAtSeq.has(key) && createdAtSeq.size >= 4096) {
			const oldest = createdAtSeq.keys().next().value;
			if (oldest !== undefined) {
				const oldRaw = createdPathsIndex.rawByKey.get(oldest) ?? oldest;
				createdPathsIndex.removeExact(oldRaw);
				createdAtSeq.delete(oldest);
			}
		}
		createdPathsIndex.add(norm);
		createdAtSeq.set(key, seq);
		return seq;
	};
	const latestCreateOverlapSeq = (rawPath: string): number => {
		const norm = paths.normalize(rawPath);
		let best = 0;
		let cur = norm;
		for (;;) {
			const s = createdAtSeq.get(memberKey(cur));
			if (s !== undefined && s > best) { best = s; }
			const parent = paths.dirname(cur);
			if (parent === cur) { break; }
			cur = parent;
		}
		const targetKey = memberKey(norm);
		if (createdPathsIndex.hasUnder(norm)) {
			const stack = [targetKey];
			while (stack.length) {
				const k = stack.pop()!;
				const s = createdAtSeq.get(k);
				if (s !== undefined && s > best) { best = s; }
				const kids = createdPathsIndex.childrenByDir.get(k);
				if (kids) {
					for (const child of kids) { stack.push(child); }
				}
			}
		}
		return best;
	};
	const latestWatcherStartSeq = new Map<string, number>();
	const lastObservedAliveSeq = new Map<string, number>();
	const recordObservedAlive = (key: string, seq: number) => {
		const prev = lastObservedAliveSeq.get(key) ?? 0;
		if (seq <= prev) { return; }
		if (!lastObservedAliveSeq.has(key) && lastObservedAliveSeq.size >= 8192) {
			const oldest = lastObservedAliveSeq.keys().next().value;
			if (oldest !== undefined) { lastObservedAliveSeq.delete(oldest); }
		}
		lastObservedAliveSeq.set(key, seq);
	};
	const inFlightStamps = new Map<string, { rerunKind?: 'create' | 'change' }>();
	const processedWrites = new Map<string, number>();
	const lastProcessedSizes = new Map<string, number>();
	const recordProcessedWrite = (key: string, size?: number) => {
		if (!processedWrites.has(key) && processedWrites.size >= 4096) {
			const oldest = processedWrites.keys().next().value;
			if (oldest !== undefined) {
				processedWrites.delete(oldest);
				lastProcessedSizes.delete(oldest);
			}
		}
		processedWrites.set(key, (processedWrites.get(key) ?? 0) + 1);
		if (typeof size === 'number') { lastProcessedSizes.set(key, size); }
	};
	const activeScanDeletions = new Set<PathTreeIndex>();
	const pendingScans = new Set<Promise<unknown>>();
	const pendingWatcherTasks = new Set<Promise<unknown>>();
	const inFlightRuns = new Map<symbol, WeakRef<RunStart>>();
	const runTokens = new WeakMap<RunStart, symbol>();
	let observationSeq = 0;
	let deletionSeq = 0;
	let activeWatcherIo = 0;
	const watcherIoWaiters: (() => void)[] = [];
	const withWatcherConcurrency = async <T>(fn: () => Promise<T>): Promise<T> => {
		if (activeWatcherIo >= 8) {
			await new Promise<void>(resolve => watcherIoWaiters.push(resolve));
		}
		activeWatcherIo++;
		try {
			return await fn();
		} finally {
			activeWatcherIo--;
			const next = watcherIoWaiters.shift();
			if (next) { next(); }
		}
	};
	const trackWatcher = <T>(task: Promise<T>): Promise<T> => {
		pendingWatcherTasks.add(task);
		void task.finally(() => pendingWatcherTasks.delete(task));
		return task;
	};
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
	const clearActiveDeletedExactAndAncestors = (rawPath: string) => {
		const norm = paths.normalize(rawPath);
		activeDeletedPaths.removeExact(norm);
		let cur = paths.dirname(norm);
		for (;;) {
			if (activeDeletedPaths.hasExact(memberKey(cur))) {
				const ancRaw = activeDeletedPaths.rawByKey.get(memberKey(cur)) ?? cur;
				activeDeletedPaths.removeExact(ancRaw);
			}
			const parent = paths.dirname(cur);
			if (parent === cur) { break; }
			cur = parent;
		}
	};
	/**
	 * Verifies on disk that `rawPath` actually exists before recording `createdAtSeq` or clearing `activeDeletedPaths`
	 * tombstones, so delayed `onDidCreate` notifications for already-deleted paths never unlock duplicate deletions.
	 */
	const confirmCreatedPath = (rawPath: string) => {
		const norm = paths.normalize(rawPath);
		const parentKey = memberKey(paths.dirname(norm));
		livePendingCreatesByDir.set(parentKey, (livePendingCreatesByDir.get(parentKey) ?? 0) + 1);
		const checkSeq = ++observationSeq;
		void trackWatcher(withWatcherConcurrency(async () => {
			try {
				const meta = await (lstatFile ? lstatFile(rawPath) : statFile(rawPath)).catch(() => undefined);
				if (!meta) { return; }
				if (latestDeleteSeqFor(rawPath) <= checkSeq) {
					recordCreatedSeq(norm, checkSeq);
					const ck = memberKey(norm);
					if (isWatchedPath(norm)) {
						addLiveEntryBounded(norm);
						if (meta.isDirectory?.() === true || meta.isSymbolicLink?.() === true) {
							if (liveScannedDirs.has(parentKey)) { addChildDir(liveChildDirs, parentKey, ck); }
							if (liveProbedChildDirs.has(parentKey)) { addChildDir(liveProbedChildDirs, parentKey, ck); }
							if (!liveScannedDirs.has(ck)) { liveSkippedDirs.add(ck); }
						}
					}
					if (activeDeletedPaths.overlaps(rawPath)) {
						clearActiveDeletedExactAndAncestors(rawPath);
					}
				}
				const rootKey = memberKey(norm);
				if (!activeDeletedPaths.hasUnder(norm)) { return; }
				const descendants: string[] = [];
				const stack = [rootKey];
				while (stack.length) {
					const k = stack.pop()!;
					if (k !== rootKey && activeDeletedPaths.hasExact(k)) {
						descendants.push(activeDeletedPaths.rawByKey.get(k) ?? k);
					}
					const kids = activeDeletedPaths.childrenByDir.get(k);
					if (kids) {
						for (const child of kids) { stack.push(child); }
					}
				}
				await Promise.all(descendants.map(async descRaw => {
					const subSeq = ++observationSeq;
					const ok = await (lstatFile ? lstatFile(descRaw) : statFile(descRaw)).then(() => true, () => false);
					if (ok && latestDeleteSeqFor(descRaw) <= subSeq) {
						recordCreatedSeq(descRaw, subSeq);
						if (isWatchedPath(descRaw)) { addLiveEntryBounded(descRaw); }
						clearActiveDeletedExactAndAncestors(descRaw);
					}
				}));
			} finally {
				const rem = (livePendingCreatesByDir.get(parentKey) ?? 1) - 1;
				if (rem <= 0) { livePendingCreatesByDir.delete(parentKey); }
				else { livePendingCreatesByDir.set(parentKey, rem); }
			}
		}));
	};
	const clearActiveDeletedForExisting = clearActiveDeletedExactAndAncestors;
	const addKnownMember = (_key: string, rawPath: string, confirmAlive = true) => {
		knownMembers.add(rawPath);
		if (confirmAlive) { clearActiveDeletedForExisting(rawPath); }
		for (const root of roots.keys()) {
			if (inRoot(root, rawPath, platform) && affectsPackage(root, rawPath, isAllowedForRoot(root), platform)) {
				let idx = knownMembersByRoot.get(memberKey(root));
				if (!idx) { knownMembersByRoot.set(memberKey(root), idx = new PathTreeIndex()); }
				idx.add(rawPath);
			}
		}
	};
	const trackScan = <T>(task: Promise<T>): Promise<T> => {
		pendingScans.add(task);
		void task.finally(() => pendingScans.delete(task));
		return task;
	};
	const createEmptySnapshot = (seed?: RunSnapshot): RunSnapshot => ({
		files: new Set<string>(seed?.files),
		unhashedFiles: new Set<string>(seed?.unhashedFiles),
		presentOtherEntries: new Map<string, string>(seed?.presentOtherEntries),
		rawFiles: new Map<string, string>(seed?.rawFiles),
		nonRegularFiles: new Map<string, string>(seed?.nonRegularFiles),
		scannedDirs: new Set<string>(seed?.scannedDirs),
		partiallyIndexedDirs: new Set<string>(seed?.partiallyIndexedDirs),
		scannedDirRaws: new Map<string, string>(seed?.scannedDirRaws),
		dirScannedAtSeq: new Map<string, number>(seed?.dirScannedAtSeq),
		dirTimesAtScan: new Map<string, DirScanStamp>(seed?.dirTimesAtScan),
		childDirs: new Map<string, Set<string>>([...(seed?.childDirs ?? [])].map(([k, v]) => [k, new Set<string>(v)])),
		probedChildDirs: new Map<string, Set<string>>([...(seed?.probedChildDirs ?? [])].map(([k, v]) => [k, new Set<string>(v)])),
		probedDirRaws: new Map<string, string>(seed?.probedDirRaws),
		skippedDirs: new Set<string>(seed?.skippedDirs),
		skippedDirRaws: new Map<string, string>(seed?.skippedDirRaws),
		timesAtStart: new Map<string, number>(seed?.timesAtStart),
		rawMetaAtStart: new Map<string, RawFileMeta>(seed?.rawMetaAtStart),
		sizesAtStart: new Map<string, number>(seed?.sizesAtStart),
		entryKindsAtStart: new Map<string, 'regular' | 'nonRegular'>(seed?.entryKindsAtStart),
		versionsAtStart: new Map<string, string>(seed?.versionsAtStart),
		capturedAtSeq: new Map<string, number>(seed?.capturedAtSeq),
		capturedEndSeq: new Map<string, number>(seed?.capturedEndSeq),
		started: seed?.started,
		clockDev: seed?.clockDev,
		clocksByDev: seed?.clocksByDev ? new Map(seed.clocksByDev) : undefined,
		saveBoundary: seed?.saveBoundary,
	});
	const recordSnapshotStamps = async (
		snap: RunSnapshot,
		signal?: AbortSignal,
		hashBudget?: HashBudget,
		priorityFloor?: number,
		probeDirs: readonly string[] = [],
	) => {
		const safeClockFloor = clockNow();
		const safeFloorsByDev = sampleClocksForPaths(probeDirs, safeClockFloor);
		const combined = new Map<string, string>();
		for (const [k, rawPath] of snap.nonRegularFiles) {
			if (!snap.timesAtStart.has(k)) { combined.set(k, rawPath); }
		}
		for (const [k, rawPath] of snap.rawFiles) {
			if (!snap.timesAtStart.has(k)) { combined.set(k, rawPath); }
		}
		let entries = [...combined.entries()];
		// When a cold-read budget applies across many files, order recently modified files (`>= floor`) ahead of cold files
		// so pre-run saves at the run-start tick receive full SHA-256 fingerprints before cold workspace files consume budget.
		if (hashBudget && entries.length > 8) {
			const recentCutoff = priorityFloor !== undefined ? Math.min(priorityFloor, safeClockFloor) : safeClockFloor;
			const stampedTimes = new Map<string, number>();
			for (let i = 0; i < entries.length; i += 16) {
				if (signal?.aborted) { return; }
				await Promise.all(entries.slice(i, i + 16).map(async ([k, rawPath]) => {
					const meta = await (lstatFile ? lstatFile(rawPath) : statFile(rawPath)).catch(() => undefined);
					if (meta) { stampedTimes.set(k, stampedFileTime(meta, platform)); }
				}));
			}
			const recent: [string, string][] = [];
			const cold: [string, string][] = [];
			for (const item of entries) {
				const t = stampedTimes.get(item[0]);
				if (t !== undefined && t >= recentCutoff) { recent.push(item); }
				else { cold.push(item); }
			}
			entries = [...recent, ...cold];
		}
		// Capture both listed regular files and listed symlinks through `observeFileAtomically` so a symlink replaced by a
		// regular file (or vice versa) between listing and stamping records its actual kind and content fingerprint.
		for (let i = 0; i < entries.length; i += 8) {
			if (signal?.aborted) { return; }
			const slice = entries.slice(i, i + 8);
			await Promise.all(slice.map(async ([key, rawPath]) => {
				if (snap.timesAtStart.has(key) || signal?.aborted) { return; }
				const delAt = deletionSeq;
				const outcome = await observeFileAtomically(rawPath, safeClockFloor, undefined, hashBudget, safeFloorsByDev);
				if (outcome.kind !== 'ok' && outcome.kind !== 'nonRegular') { return; }
				const fileTime = stampedFileTime(outcome.info, platform);
				if (deletionSeq === delAt) {
					clearActiveDeletedForExisting(rawPath);
					recordObservedAlive(key, outcome.seq);
					if (isWatchedPath(rawPath)) {
						addLiveEntryBounded(rawPath);
						liveEditedKeys.delete(key);
						putLiveVersion(key, {
							time: fileTime,
							rawMeta: outcome.rawMeta,
							size: outcome.kind === 'ok' ? outcome.info.size : undefined,
							entryKind: outcome.kind === 'ok' ? 'regular' : 'nonRegular',
							version: outcome.kind === 'ok' && !outcome.unhashedByBudget ? outcome.version : undefined,
							unhashed: outcome.kind === 'ok' ? Boolean(outcome.unhashedByBudget) : false,
							dev: outcome.rawMeta.dev,
						});
					}
				}
				snap.capturedAtSeq.set(key, outcome.seq);
				snap.capturedEndSeq.set(key, outcome.endSeq);
				snap.timesAtStart.set(key, fileTime);
				snap.rawMetaAtStart.set(key, outcome.rawMeta);
				if (outcome.kind === 'ok') {
					snap.nonRegularFiles.delete(key);
					snap.skippedDirs.delete(key);
					snap.rawFiles.set(key, rawPath);
					snap.entryKindsAtStart.set(key, 'regular');
					if (typeof outcome.info.size === 'number') { snap.sizesAtStart.set(key, outcome.info.size); }
					if (outcome.unhashedByBudget) { snap.unhashedFiles.add(key); }
					else if (outcome.version !== undefined) { snap.versionsAtStart.set(key, outcome.version); }
				} else {
					snap.nonRegularFiles.set(key, rawPath);
					snap.entryKindsAtStart.set(key, 'nonRegular');
				}
			}));
		}
	};
	const mergeSnapIntoLiveIndex = (snap: RunSnapshot, deletions: PathTreeIndex) => {
		for (const dirKey of snap.scannedDirs) {
			const dirRaw = snap.scannedDirRaws.get(dirKey);
			if (!dirRaw || !isWatchedPath(dirRaw)) { continue; }
			const scanSeq = snap.dirScannedAtSeq.get(dirKey) ?? 0;
			if (deletions.overlaps(dirRaw) || latestDeleteSeqFor(dirRaw) > scanSeq) { continue; }
			liveScannedDirs.add(dirKey);
			liveScannedDirRaws.set(dirKey, dirRaw);
			if (snap.partiallyIndexedDirs.has(dirKey)) { livePartiallyIndexedDirs.add(dirKey); }
			else { livePartiallyIndexedDirs.delete(dirKey); }
			liveProbedChildDirs.delete(dirKey);
			liveSkippedDirs.delete(dirKey);
			const nextKids = new Set<string>();
			for (const ck of snap.childDirs.get(dirKey) ?? []) {
				const childRaw = snap.scannedDirRaws.get(ck) ?? snap.skippedDirRaws.get(ck);
				if (childRaw ? (!deletions.overlaps(childRaw) && latestDeleteSeqFor(childRaw) <= scanSeq) : ((deletedAtSeq.get(ck) ?? 0) <= scanSeq)) {
					nextKids.add(ck);
				}
			}
			for (const existingCk of liveChildDirs.get(dirKey) ?? []) {
				const cSeq = createdAtSeq.get(existingCk) ?? 0;
				if (cSeq > scanSeq && (deletedAtSeq.get(existingCk) ?? 0) < cSeq) { nextKids.add(existingCk); }
			}
			liveChildDirs.set(dirKey, nextKids);
		}
		for (const [ancKey, set] of snap.probedChildDirs) {
			const ancRaw = snap.probedDirRaws.get(ancKey);
			if (!ancRaw || !isWatchedPath(ancRaw)) { continue; }
			const scanSeq = snap.dirScannedAtSeq.get(ancKey) ?? 0;
			if (!liveScannedDirs.has(ancKey) && !deletions.overlaps(ancRaw) && latestDeleteSeqFor(ancRaw) <= scanSeq) {
				const nextProbed = new Set<string>();
				for (const ck of set) {
					if ((deletedAtSeq.get(ck) ?? 0) <= scanSeq) { nextProbed.add(ck); }
				}
				for (const existingCk of liveProbedChildDirs.get(ancKey) ?? []) {
					const cSeq = createdAtSeq.get(existingCk) ?? 0;
					if (cSeq > scanSeq && (deletedAtSeq.get(existingCk) ?? 0) < cSeq) { nextProbed.add(existingCk); }
				}
				liveProbedChildDirs.set(ancKey, nextProbed);
			}
		}
		for (const sk of snap.skippedDirs) {
			if (liveSkippedDirs.size >= 8192) { break; }
			const skRaw = snap.skippedDirRaws.get(sk);
			if (skRaw && (!isWatchedPath(skRaw) || deletions.overlaps(skRaw))) { continue; }
			if (!liveScannedDirs.has(sk)) { liveSkippedDirs.add(sk); }
		}
		// Insert `presentOtherEntries` first and project sources (`rawFiles` / `nonRegularFiles`) last so project sources
		// remain newest in FIFO order if the 32,768-entry index cap ever evicts entries (which also demotes parent dirs).
		for (const rawPath of snap.presentOtherEntries.values()) {
			if (isWatchedPath(rawPath) && !deletions.overlaps(rawPath)) { addLiveEntryBounded(rawPath); }
		}
		for (const rawPath of snap.nonRegularFiles.values()) {
			if (isWatchedPath(rawPath) && !deletions.overlaps(rawPath)) { addLiveEntryBounded(rawPath); }
		}
		for (const rawPath of snap.rawFiles.values()) {
			if (isWatchedPath(rawPath) && !deletions.overlaps(rawPath)) { addLiveEntryBounded(rawPath); }
		}
	};
	const scanTrees = (bases: readonly string[], seed?: RunSnapshot, limits?: { maxDirs: number; maxFiles: number }, signal?: AbortSignal): Promise<RunSnapshot> => {
		const uniqueBases: string[] = [];
		const seen = new Set<string>();
		for (const base of bases) {
			const key = memberKey(base);
			if (!seen.has(key)) { seen.add(key); uniqueBases.push(base); }
		}
		const deletionsDuringScan = new PathTreeIndex();
		activeScanDeletions.add(deletionsDuringScan);
		return trackScan((async () => {
			try {
				const snap = createEmptySnapshot(seed);
				const primaryFloor = clockNow();
				const budget: ScanBudget = {
					dirsVisited: 0,
					maxDirs: limits?.maxDirs ?? 8192,
					filesMatched: 0,
					maxFiles: limits?.maxFiles ?? 16384,
					safeClockFloor: primaryFloor,
					safeFloorsByDev: sampleClocksForPaths(uniqueBases, primaryFloor),
					signal,
				};
				for (const base of uniqueBases) {
					if (signal?.aborted) { break; }
					await scanBaseInto(base, snap, deletionsDuringScan, budget);
				}
				if (!signal?.aborted) { mergeSnapIntoLiveIndex(snap, deletionsDuringScan); }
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
			if (prevChildKey !== undefined) {
				const probed = snapshot.probedChildDirs.get(curKey);
				if (probed !== undefined && !probed.has(prevChildKey)) { return true; }
			}
			if (snapshot.skippedDirs.has(curKey) || snapshot.partiallyIndexedDirs.has(curKey)) { return false; }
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
			if (prevChildKey !== undefined) {
				const probed = snapshot.probedChildDirs.get(curKey);
				if (probed !== undefined && !probed.has(prevChildKey)) { return true; }
			}
			if (snapshot.skippedDirs.has(curKey) || snapshot.partiallyIndexedDirs.has(curKey)) { return false; }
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
	const isNewlyCreatedInBoundary = (boundary: SaveBoundary | undefined, file: string): boolean => {
		if (!boundary) { return false; }
		const normalizedFile = paths.normalize(file);
		let current = paths.dirname(normalizedFile);
		let prevChildKey: string | undefined;
		for (;;) {
			const curKey = memberKey(current);
			if (prevChildKey !== undefined) {
				const probed = boundary.probedChildDirs.get(curKey);
				if (probed !== undefined && !probed.has(prevChildKey)) { return true; }
			}
			if (boundary.skippedDirs.has(curKey) || boundary.partiallyIndexedDirs.has(curKey)) { return false; }
			if (boundary.scannedDirs.has(curKey)) {
				if (prevChildKey === undefined) {
					return !boundary.entries.hasExact(memberKey(normalizedFile));
				}
				const children = boundary.childDirs.get(curKey);
				return children !== undefined && !children.has(prevChildKey);
			}
			const parent = paths.dirname(current);
			if (parent === current) { return false; }
			prevChildKey = curKey;
			current = parent;
		}
	};
	const isCoveredDirInBoundary = (boundary: SaveBoundary, normalizedTarget: string): boolean => {
		const targetKey = memberKey(normalizedTarget);
		if (boundary.skippedDirs.has(targetKey) || boundary.partiallyIndexedDirs.has(targetKey) || boundary.scannedDirs.has(targetKey) || boundary.probedChildDirs.has(targetKey)) {
			return false;
		}
		let current = paths.dirname(normalizedTarget);
		let prevChildKey = targetKey;
		for (;;) {
			const curKey = memberKey(current);
			if (prevChildKey !== targetKey) {
				const probed = boundary.probedChildDirs.get(curKey);
				if (probed !== undefined && !probed.has(prevChildKey)) { return true; }
			}
			if (boundary.skippedDirs.has(curKey) || boundary.partiallyIndexedDirs.has(curKey)) { return false; }
			if (boundary.scannedDirs.has(curKey)) {
				const children = boundary.childDirs.get(curKey);
				if (prevChildKey === targetKey) {
					return children !== undefined && !children.has(targetKey);
				}
				return children !== undefined && !children.has(prevChildKey);
			}
			const parent = paths.dirname(current);
			if (parent === current) { return false; }
			prevChildKey = curKey;
			current = parent;
		}
	};
	const resolveBaselineClockForDev = (
		dev: number | undefined,
		primaryStarted: number | undefined,
		primaryClockDev: number | undefined,
		clocksByDev: ReadonlyMap<number, number> | undefined,
	): number | undefined => {
		if (dev !== undefined && clocksByDev?.has(dev)) { return clocksByDev.get(dev); }
		if (primaryStarted === undefined) { return undefined; }
		if (primaryClockDev === undefined || dev === undefined || dev === primaryClockDev) { return primaryStarted; }
		return undefined;
	};
	const isDeletionProvenBySnapshotDirTime = (
		snapshot: RunSnapshot,
		normalizedTarget: string,
		runStarted: number | undefined,
		runClockDev: number | undefined,
		runClocksByDev?: ReadonlyMap<number, number>,
	): boolean => {
		if (runStarted === undefined) { return false; }
		const targetKey = memberKey(normalizedTarget);
		if (
			snapshot.files.has(targetKey)
			|| snapshot.presentOtherEntries.has(targetKey)
			|| snapshot.scannedDirs.has(targetKey)
			|| snapshot.skippedDirs.has(targetKey)
			|| snapshot.probedChildDirs.has(targetKey)
		) {
			return false;
		}
		const postCreateSeq = latestCreateOverlapSeq(normalizedTarget);
		let current = paths.dirname(normalizedTarget);
		let prevChildKey = targetKey;
		for (;;) {
			const curKey = memberKey(current);
			if (snapshot.skippedDirs.has(curKey) || snapshot.partiallyIndexedDirs.has(curKey)) { return false; }
			if (snapshot.scannedDirs.has(curKey)) {
				const children = snapshot.childDirs.get(curKey);
				const absentFromScan = prevChildKey === targetKey
					? Boolean(children && !children.has(targetKey))
					: Boolean(children && !children.has(prevChildKey));
				if (!absentFromScan) { return false; }
				const scanSeq = snapshot.dirScannedAtSeq.get(curKey);
				if (scanSeq === undefined || postCreateSeq > scanSeq) { return false; }
				const dirStamp = snapshot.dirTimesAtScan.get(curKey);
				if (!dirStamp) { return false; }
				const devStart = resolveBaselineClockForDev(dirStamp.dev, runStarted, runClockDev, runClocksByDev);
				return devStart !== undefined && dirStamp.time < devStart;
			}
			const parent = paths.dirname(current);
			if (parent === current) { return false; }
			prevChildKey = curKey;
			current = parent;
		}
	};
	/**
	 * Determines whether `targetPath` was already absent before the save-time boundary:
	 * - either confirmed absent by the watcher-maintained index at `markStart` (`effBoundary`), or
	 * - when `effBoundary` still listed a file deleted shortly before `markStart` whose watcher notification arrived late,
	 *   proven pre-start because `snapshot` found it absent AND the containing directory's own modification timestamp on
	 *   the same device is strictly older than `runStarted` (any deletion at or after `markStart` updates the directory
	 *   timestamp to `>= runStarted`).
	 */
	const isDeletionBeforeBoundary = (
		boundary: SaveBoundary | undefined,
		snapshot: RunSnapshot | undefined,
		targetPath: string,
		runStarted?: number,
		runClockDev?: number,
		runClocksByDev?: ReadonlyMap<number, number>,
	): boolean => {
		const normalized = paths.normalize(targetPath);
		if (env.listFiles && !projectFile(normalized)) { return false; }
		const targetKey = memberKey(normalized);
		const effBoundary = boundary ?? snapshot?.saveBoundary;
		const effStarted = runStarted ?? snapshot?.started;
		const effClockDev = runClockDev !== undefined ? runClockDev : snapshot?.clockDev;
		const effClocksByDev = runClocksByDev ?? snapshot?.clocksByDev;
		if (snapshot) {
			if (snapshot.files.has(targetKey) || snapshot.presentOtherEntries.has(targetKey) || snapshot.scannedDirs.has(targetKey) || snapshot.skippedDirs.has(targetKey)) {
				return false;
			}
		}
		if (effBoundary) {
			const boundaryCapSeq = effBoundary.verifiedSeq ?? effBoundary.seq;
			if (latestCreateOverlapSeq(normalized) <= boundaryCapSeq && effBoundary.confirmedAbsentAtStart.has(targetKey)) {
				return true;
			}
			if (effBoundary.confirmedPresentAtStart.has(targetKey)) {
				return false;
			}
		}
		if (effBoundary && latestCreateOverlapSeq(normalized) <= effBoundary.seq && !effBoundary.entries.hasUnder(normalized) && !effBoundary.scannedDirs.has(targetKey)) {
			let ancConsistent = true;
			if (snapshot) {
				for (let dir = paths.dirname(normalized); ; ) {
					const dk = memberKey(dir);
					if ((snapshot.scannedDirs.has(dk) || snapshot.skippedDirs.has(dk)) && !effBoundary.scannedDirs.has(dk)) {
						ancConsistent = false;
						break;
					}
					const parent = paths.dirname(dir);
					if (parent === dir) { break; }
					dir = parent;
				}
			}
			if (ancConsistent && isCoveredDirInBoundary(effBoundary, normalized)) { return true; }
		}
		if (snapshot && isDeletionProvenBySnapshotDirTime(snapshot, normalized, effStarted, effClockDev, effClocksByDev)) {
			return true;
		}
		return false;
	};
	const isProvenAbsentFromSnapshot = (snapshot: RunSnapshot | undefined, targetPath: string): boolean =>
		isDeletionBeforeBoundary(snapshot?.saveBoundary, snapshot, targetPath, snapshot?.started, snapshot?.clockDev, snapshot?.clocksByDev);
	/**
	 * Determines whether a delete notification for `targetPath` invalidates `snapshot`:
	 * - returns `false` when `targetPath` was already absent before the run (`isDeletionBeforeBoundary`);
	 * - when `snapshot` captured `targetPath` (e.g. a file replaced before the run began whose old `onDidDelete` arrived
	 *   late), checks the current entry on disk and returns `false` if and only if the entry still exists unchanged from
	 *   `snapshot` (restoring live membership/tombstone state so a later real deletion is still detected).
	 */
	const restoreLiveExistingDirOrLink = (rawPath: string) => {
		const norm = paths.normalize(rawPath);
		const ck = memberKey(norm);
		const parentKey = memberKey(paths.dirname(norm));
		clearActiveDeletedExactAndAncestors(norm);
		if (isWatchedPath(norm)) {
			addLiveEntryBounded(norm);
			if (liveScannedDirs.has(parentKey)) { addChildDir(liveChildDirs, parentKey, ck); }
			if (liveProbedChildDirs.has(parentKey)) { addChildDir(liveProbedChildDirs, parentKey, ck); }
			if (!liveScannedDirs.has(ck)) { liveSkippedDirs.add(ck); }
		}
		void trackScan((async () => {
			await refreshAllowedPackages([]);
			if (isWatchedPath(norm) || isAllowedPackage(norm)) {
				await scanTrees([norm], undefined, { maxDirs: 512, maxFiles: 2048 });
			}
		})());
	};
	const reconcileDeleteAgainstSnapshot = async (
		boundary: SaveBoundary | undefined,
		snapshot: RunSnapshot | undefined,
		targetPath: string,
		runStarted?: number,
		runClockDev?: number,
		runClocksByDev?: ReadonlyMap<number, number>,
	): Promise<boolean> => {
		if (isDeletionBeforeBoundary(boundary, snapshot, targetPath, runStarted, runClockDev, runClocksByDev)) {
			return false;
		}
		if (!snapshot) { return true; }
		const normalized = paths.normalize(targetPath);
		const targetKey = memberKey(normalized);
		if (snapshot.files.has(targetKey) && snapshot.timesAtStart.has(targetKey)) {
			const checkSeq = ++observationSeq;
			const current = await withWatcherConcurrency(() =>
				observeFileAtomically(normalized, undefined, () => !snapshot.unhashedFiles.has(targetKey)));
			if (current.kind === 'missing' || current.kind === 'error') { return true; }
			if (current.kind === 'unstable') {
				if (latestDeleteSeqFor(normalized) <= checkSeq) {
					clearActiveDeletedExactAndAncestors(normalized);
					if (projectFile(normalized)) { addKnownMember(targetKey, normalized); }
					if (isWatchedPath(normalized)) { addLiveEntryBounded(normalized); }
				}
				return true;
			}
			const curEv: WriteEventRecord = {
				file: normalized,
				time: stampedFileTime(current.info, platform),
				rawMeta: current.rawMeta,
				size: current.kind === 'ok' ? current.info.size : undefined,
				entryKind: current.kind === 'ok' ? 'regular' : 'nonRegular',
				kind: 'change',
				version: current.kind === 'ok' ? current.version : undefined,
				unhashed: current.kind === 'ok' ? Boolean(current.unhashedByBudget) || current.version === undefined : false,
				completedSeq: current.seq,
				endSeq: current.endSeq,
				detail: 'delete-reconcile',
			};
			if (latestDeleteSeqFor(normalized) <= checkSeq) {
				if (current.kind === 'nonRegular') {
					restoreLiveExistingDirOrLink(normalized);
				} else {
					addKnownMember(targetKey, normalized);
					if (isWatchedPath(normalized)) {
						addLiveEntryBounded(normalized);
						putLiveVersion(targetKey, {
							time: curEv.time,
							size: curEv.size,
							entryKind: current.kind === 'ok' ? 'regular' : 'nonRegular',
							version: curEv.version,
							unhashed: curEv.unhashed,
							rawMeta: current.rawMeta,
						});
					}
				}
			}
			if (changedAgainstSnapshot(snapshot, curEv)) { return true; }
			const prevRaw = snapshot.rawMetaAtStart.get(targetKey);
			if (prevRaw) {
				if (current.rawMeta.mtimeMs !== prevRaw.mtimeMs || (platform !== 'win32' && current.rawMeta.ctimeMs !== prevRaw.ctimeMs)) {
					return true;
				}
				if (prevRaw.ino && current.rawMeta.ino && (current.rawMeta.ino !== prevRaw.ino || current.rawMeta.dev !== prevRaw.dev)) {
					return true;
				}
			}
			return false;
		}
		if (snapshot.scannedDirs.has(targetKey)) {
			if (snapshot.partiallyIndexedDirs.has(targetKey)) { return true; }
			const checkSeq = ++observationSeq;
			const meta = await withWatcherConcurrency(() =>
				(lstatFile ? lstatFile(normalized) : statFile(normalized)).catch(() => undefined));
			if (!meta) { return true; }
			if (latestDeleteSeqFor(normalized) <= checkSeq && (meta.isDirectory?.() === true || meta.isSymbolicLink?.() === true)) {
				restoreLiveExistingDirOrLink(normalized);
			}
			if (meta.isSymbolicLink?.() === true || meta.isDirectory?.() === false) { return true; }
			const dirStamp = snapshot.dirTimesAtScan.get(targetKey);
			if (!dirStamp || stampedFileTime(meta, platform) !== dirStamp.time) { return true; }
			if (dirStamp.mtimeMs !== undefined && meta.mtimeMs !== dirStamp.mtimeMs) { return true; }
			if (platform !== 'win32' && dirStamp.ctimeMs !== undefined && meta.ctimeMs !== dirStamp.ctimeMs) { return true; }
			if (dirStamp.ino && meta.ino && (meta.ino !== dirStamp.ino || meta.dev !== dirStamp.dev)) { return true; }
			if (dirStamp.birthtimeMs !== undefined && meta.birthtimeMs !== undefined && meta.birthtimeMs !== dirStamp.birthtimeMs) { return true; }
			for (const [subKey, subRaw] of snapshot.scannedDirRaws) {
				if (subKey === targetKey || !inRoot(normalized, subRaw, platform)) { continue; }
				if (snapshot.partiallyIndexedDirs.has(subKey)) { return true; }
				const subMeta = await withWatcherConcurrency(() =>
					(lstatFile ? lstatFile(subRaw) : statFile(subRaw)).catch(() => undefined));
				const subStamp = snapshot.dirTimesAtScan.get(subKey);
				if (!subMeta || subMeta.isSymbolicLink?.() === true || subMeta.isDirectory?.() === false) { return true; }
				if (!subStamp || stampedFileTime(subMeta, platform) !== subStamp.time) { return true; }
				if (subStamp.ino && subMeta.ino && (subMeta.ino !== subStamp.ino || subMeta.dev !== subStamp.dev)) { return true; }
			}
			for (const fileKey of snapshot.files) {
				const fileRaw = snapshot.rawFiles.get(fileKey) ?? snapshot.nonRegularFiles.get(fileKey);
				if (!fileRaw || !inRoot(normalized, fileRaw, platform)) { continue; }
				const obs = await withWatcherConcurrency(() =>
					observeFileAtomically(fileRaw, undefined, () => !snapshot.unhashedFiles.has(fileKey)));
				if (obs.kind === 'missing' || obs.kind === 'unstable' || obs.kind === 'error') { return true; }
				const childEv: WriteEventRecord = {
					file: fileRaw,
					time: stampedFileTime(obs.info, platform),
					rawMeta: obs.rawMeta,
					size: obs.kind === 'ok' ? obs.info.size : undefined,
					entryKind: obs.kind === 'ok' ? 'regular' : 'nonRegular',
					kind: 'change',
					version: obs.kind === 'ok' ? obs.version : undefined,
					unhashed: obs.kind === 'ok' ? Boolean(obs.unhashedByBudget) || obs.version === undefined : false,
					completedSeq: obs.seq,
					endSeq: obs.endSeq,
					detail: 'dir-delete-reconcile',
				};
				if (latestDeleteSeqFor(fileRaw) <= checkSeq) {
					if (obs.kind === 'nonRegular') {
						restoreLiveExistingDirOrLink(fileRaw);
					} else {
						addKnownMember(fileKey, fileRaw);
						if (isWatchedPath(fileRaw)) {
							addLiveEntryBounded(fileRaw);
							putLiveVersion(fileKey, {
								time: childEv.time,
								size: childEv.size,
								entryKind: 'regular',
								version: childEv.version,
								unhashed: childEv.unhashed,
								rawMeta: obs.rawMeta,
							});
						}
					}
				}
				if (changedAgainstSnapshot(snapshot, childEv)) { return true; }
			}
			return false;
		}
		return true;
	};
	const differsFromBoundaryVersion = (base: LiveVersionEntry, event: WriteEventRecord): boolean => {
		if (event.entryKind !== undefined && base.entryKind !== event.entryKind) { return true; }
		if (event.time !== base.time) { return true; }
		if (base.rawMeta && event.rawMeta) {
			if (event.rawMeta.mtimeMs !== base.rawMeta.mtimeMs || (platform !== 'win32' && event.rawMeta.ctimeMs !== base.rawMeta.ctimeMs)) {
				return true;
			}
			if (base.rawMeta.ino && event.rawMeta.ino && (event.rawMeta.ino !== base.rawMeta.ino || event.rawMeta.dev !== base.rawMeta.dev)) {
				return true;
			}
		}
		if (base.size !== undefined && event.size !== undefined && base.size !== event.size) { return true; }
		if (base.unhashed || event.unhashed) { return true; }
		if (base.version !== undefined && event.version !== undefined && base.version !== event.version) { return true; }
		return false;
	};
	const wasRecreatedAfterBaseline = (
		snap: RunSnapshot | undefined,
		boundary: SaveBoundary | undefined,
		event: WriteEventRecord,
	): boolean => {
		const delSeq = event.tombstoneDeleteSeq;
		if (!delSeq) { return false; }
		const effBoundary = boundary ?? snap?.saveBoundary;
		const key = memberKey(event.file);
		if (effBoundary?.entries.hasExact(key)) {
			return delSeq > effBoundary.seq;
		}
		if (snap?.files.has(key)) {
			const cap = snap.capturedAtSeq.get(key);
			return cap !== undefined ? delSeq > cap : false;
		}
		return true;
	};
	const changedWithoutCoverage = (
		snap: RunSnapshot | undefined,
		boundary: SaveBoundary | undefined,
		event: WriteEventRecord,
		baselineTime: number,
		baselineClockDev?: number,
		baselineClocksByDev?: ReadonlyMap<number, number>,
	): boolean => {
		const effBoundary = boundary ?? snap?.saveBoundary;
		const effClocks = baselineClocksByDev ?? snap?.clocksByDev;
		const key = memberKey(event.file);
		const devBaseline = resolveBaselineClockForDev(event.rawMeta?.dev, baselineTime, baselineClockDev, effClocks);
		const confirmedVer = effBoundary?.confirmedStartVersions.get(key);
		if (confirmedVer !== undefined) {
			if (event.unhashed || event.entryKind === 'nonRegular') { return true; }
			if (event.version !== undefined && event.version !== confirmedVer) { return true; }
			if (event.version === confirmedVer) {
				if (event.kind === 'create') { return wasRecreatedAfterBaseline(snap, effBoundary, event); }
				return false;
			}
		}
		if (effBoundary && !effBoundary.editedKeys.has(key)) {
			const baseVer = effBoundary.entries.hasExact(key) ? effBoundary.versions.get(key) : undefined;
			if (baseVer !== undefined) {
				if (differsFromBoundaryVersion(baseVer, event)) { return true; }
				if (baseVer.version !== undefined && event.version === undefined) { return true; }
				if (devBaseline === undefined) {
					if (event.kind === 'create') { return wasRecreatedAfterBaseline(snap, effBoundary, event); }
					return false;
				}
			}
		}
		if (devBaseline !== undefined) {
			if (event.time > devBaseline) { return true; }
		} else {
			// When the path lies outside snapshot coverage on a different volume with no unedited start-time version,
			// treat `change` conservatively (`true`) and `create` by structural new-path evidence below.
			if (event.kind !== 'create') { return true; }
		}
		if (event.kind === 'create') {
			return wasRecreatedAfterBaseline(snap, effBoundary, event)
				|| (snap ? isNewlyCreatedAfterSnapshot(snap, event.file) : isNewlyCreatedInBoundary(effBoundary, event.file));
		}
		return false;
	};
	/**
	 * Evaluates whether `event` represents a change relative to `snap` on the file's own volume:
	 * - file known to be absent from `snap` (whether reported as `create` or `change`) -> changed;
	 * - observed entry kind (`regular` vs `nonRegular` symlink), timestamp, or byte size differs from `snap` -> changed;
	 * - when full hashing was skipped by the 16 MiB file limit or 64 MiB `prepare`/watcher budget (`unhashedFiles` or
	 *   `event.unhashed`), conservatively invalidates (`true`) rather than relying on partial content samples;
	 * - otherwise compares full SHA-256 `version` against `snap.versionsAtStart`.
	 */
	const changedAgainstSnapshot = (snap: RunSnapshot, event: WriteEventRecord): boolean => {
		const key = memberKey(event.file);
		if (isNewlyCreatedAfterSnapshot(snap, event.file)) { return true; }
		const prevTime = snap.timesAtStart.get(key);
		if (prevTime === undefined) { return false; }
		const prevKind = snap.entryKindsAtStart.get(key);
		if (prevKind !== undefined && event.entryKind !== undefined && prevKind !== event.entryKind) { return true; }
		if (event.time !== prevTime) { return true; }
		const prevSize = snap.sizesAtStart.get(key);
		if (prevSize !== undefined && event.size !== undefined && event.size !== prevSize) { return true; }
		if (snap.unhashedFiles.has(key) || event.unhashed) { return true; }
		if (event.version !== undefined) {
			const baseVer = snap.versionsAtStart.get(key);
			if (baseVer !== undefined && baseVer !== event.version) { return true; }
		}
		return false;
	};
	const changedSinceSaveBoundary = (snap: RunSnapshot, event: WriteEventRecord, duringPrepare = false): boolean => {
		const b = snap.saveBoundary;
		if (!b) { return false; }
		const key = memberKey(event.file);
		const confirmedVer = b.confirmedStartVersions.get(key);
		if (confirmedVer !== undefined) {
			if (event.unhashed || snap.unhashedFiles.has(key) || event.entryKind === 'nonRegular' || snap.entryKindsAtStart.get(key) === 'nonRegular') {
				return true;
			}
			const snapVer = snap.versionsAtStart.get(key);
			if (snapVer !== undefined && snapVer !== confirmedVer) { return true; }
			if (event.version !== undefined && event.version !== confirmedVer) { return true; }
			return false;
		}
		const devStart = resolveBaselineClockForDev(event.rawMeta?.dev, snap.started, snap.clockDev, snap.clocksByDev);
		if (b.editedKeys.has(key)) {
			return duringPrepare && (devStart === undefined || event.time > devStart);
		}
		const baseVer = b.entries.hasExact(key) ? b.versions.get(key) : undefined;
		if (baseVer !== undefined) {
			if (devStart === undefined || event.time > devStart) {
				return differsFromBoundaryVersion(baseVer, event);
			}
			if (event.time <= baseVer.time && baseVer.version !== undefined) {
				if (event.unhashed || (event.version !== undefined && event.version !== baseVer.version)) {
					return true;
				}
			}
			return false;
		}
		if (devStart !== undefined) {
			const snapTime = snap.timesAtStart.get(key);
			const snapRaw = snap.rawMetaAtStart.get(key);
			if (!isCoveredDirInBoundary(b, event.file) && snapTime !== undefined && snapTime > devStart) {
				if (snapRaw !== undefined && Math.trunc(snapRaw.ctimeMs) <= devStart) {
					return false;
				}
				return true;
			}
			if (duringPrepare && event.time > devStart) {
				if (!isNewlyCreatedInBoundary(b, event.file) && event.rawMeta !== undefined && Math.trunc(event.rawMeta.ctimeMs) <= devStart) {
					return false;
				}
				return true;
			}
		}
		return false;
	};
	/**
	 * Reconciles `event` against `snap` using `[completedSeq, endSeq]` vs `[capturedAtSeq, capturedEndSeq]`:
	 * - an event already proven newer than the `markStart` save-time boundary (`confirmedPostStart` or `changedSinceSaveBoundary`) stays `true`;
	 * - if `event` finished reading strictly before `snap` started reading the file, it is superseded -> `false`;
	 * - if the read intervals overlapped and `event` appears to differ from `snap`, re-reads the current settled file once
	 *   so an older watcher read finishing late after `prepare` never falsely invalidates diagnostics.
	 */
	const reconcileEventAgainstSnapshot = async (snap: RunSnapshot, event: WriteEventRecord): Promise<boolean> => {
		if (event.confirmedPostStart) { return true; }
		if (changedSinceSaveBoundary(snap, event)) { return true; }
		const key = memberKey(event.file);
		const snapStart = snap.capturedAtSeq.get(key);
		if (snapStart !== undefined && event.endSeq < snapStart) { return false; }
		if (!changedAgainstSnapshot(snap, event)) { return false; }
		const snapEnd = snap.capturedEndSeq.get(key) ?? snapStart;
		if (snapEnd !== undefined && event.completedSeq <= snapEnd) {
			const settled = await withWatcherConcurrency(() => observeFileAtomically(event.file, undefined, () => !snap.unhashedFiles.has(key)));
			if (settled.kind === 'missing' || settled.kind === 'unstable' || settled.kind === 'error') { return true; }
			const settledTime = stampedFileTime(settled.info, platform);
			const settledEv: WriteEventRecord = {
				file: event.file,
				time: settledTime,
				rawMeta: settled.rawMeta,
				size: settled.kind === 'ok' ? settled.info.size : undefined,
				entryKind: settled.kind === 'ok' ? 'regular' : 'nonRegular',
				kind: event.kind,
				version: settled.kind === 'ok' ? settled.version : undefined,
				unhashed: settled.kind === 'ok' ? Boolean(settled.unhashedByBudget) : false,
				completedSeq: settled.seq,
				endSeq: settled.endSeq,
				detail: event.detail,
			};
			return changedAgainstSnapshot(snap, settledEv);
		}
		return true;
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
	const isAncestorOfAllowedPackage = (rawPath: string): boolean => {
		const norm = paths.normalize(rawPath);
		for (const pkgKey of allowedPackages) {
			if (inRoot(norm, pkgKey, platform)) { return true; }
		}
		return false;
	};
	const shouldConfirmCreatedPath = (rawPath: string): boolean => {
		if (activeDeletedPaths.overlaps(rawPath) || isAncestorOfAllowedPackage(rawPath)) { return true; }
		const scope = containingScope(rawPath);
		return scope
			? affectsPackage(scope, rawPath, isAllowedPackage, platform)
			: affectsRoot(paths.dirname(rawPath), rawPath, platform);
	};
	function pruneDisallowedKnownMembers() {
		for (const [key, raw] of [...knownMembers.rawByKey]) {
			const scope = containingScope(raw);
			if (scope && !affectsPackage(scope, raw, isAllowedPackage, platform)) {
				knownMembers.removeUnder(raw);
				void key;
			}
		}
		for (const [rootKey, rootIdx] of knownMembersByRoot) {
			const rootRaw = [...roots.keys()].find(r => memberKey(r) === rootKey);
			if (!rootRaw) {
				knownMembersByRoot.delete(rootKey);
				continue;
			}
			for (const [, raw] of [...rootIdx.rawByKey]) {
				if (!affectsPackage(rootRaw, raw, isAllowedForRoot(rootRaw), platform)) {
					rootIdx.removeUnder(raw);
				}
			}
		}
	}
	/**
	 * Numbers every change. A run keeps the number reached at its saveAll (`epoch`), and a change numbered after it in
	 * its root (or outside it, for a result there) makes its result stale.
	 */
	let changes = 0;
	/** The number of the last removal of each root's workspace folder, so a run that started before it shows nothing. */
	const removed = new Map<string, number>();
	/**
	 * Classifies and invalidates every root affected by deleting `file` BEFORE mutating `knownMembers`, deduplicating
	 * duplicate notifications across per-root and workspace watchers until the path is recreated, and preserving shown or
	 * in-flight results when their snapshot proves `file` was already absent when the run started.
	 */
	let heldDeletesPredicate: ((fsPath: string) => boolean) | undefined;
	const heldDeleteUris: vscode.Uri[] = [];
	let heldWritesPredicate: ((fsPath: string) => boolean) | undefined;
	const heldWriteCallbacks: (() => void)[] = [];
	function deleted(uri: vscode.Uri) {
		if (heldDeletesPredicate?.(uri.fsPath)) {
			heldDeleteUris.push(uri);
			return;
		}
		const file = uri.fsPath;
		const normFile = paths.normalize(file);
		const deletedKey = memberKey(normFile);
		const lastDel = deletedAtSeq.get(deletedKey) ?? 0;
		const sawRecreateAfterDelete = (createdAtSeq.get(deletedKey) ?? 0) > lastDel;
		if (!sawRecreateAfterDelete && activeDeletedPaths.hasExact(deletedKey) && !pendingDeleteReconciles.has(deletedKey)) { return; }
		activeDeletedPaths.evictOldestIfOver(1024);
		deletionSeq++;
		activeDeletedPaths.add(normFile);
		if (deletedAtSeq.size >= 2048) {
			const oldest = deletedAtSeq.keys().next().value;
			if (oldest) { deletedAtSeq.delete(oldest); }
		}
		const delSeq = ++observationSeq;
		deletedAtSeq.set(deletedKey, delSeq);
		dirListingCache.delete(memberKey(paths.dirname(normFile)));
		dirListingCache.delete(deletedKey);
		fileDigestCache.delete(deletedKey);
		const scope = containingScope(normFile);
		const hadKnownAny = knownMembers.hasUnder(normFile);
		const relevantOutside = hadKnownAny || (scope
			? affectsPackage(scope, normFile, isAllowedPackage, platform)
			: affectsRoot(paths.dirname(normFile), normFile, platform));
		const matchingInRoots: string[] = [];
		let scheduledReconcile = false;
		for (const [root, state] of roots) {
			if (inRoot(root, normFile, platform)) {
				const hadKnownForRoot = knownMembersByRoot.get(memberKey(root))?.hasUnder(normFile) ?? false;
				if (hadKnownForRoot || affectsPackage(root, normFile, isAllowedForRoot(root), platform)) {
					matchingInRoots.push(memberKey(root));
					if (state.shownSnapshot) {
						if (isProvenAbsentFromSnapshot(state.shownSnapshot, normFile)) {
							continue;
						}
						const snapAtCheck = state.shownSnapshot;
						if ((snapAtCheck.files.has(deletedKey) && snapAtCheck.timesAtStart.has(deletedKey)) || snapAtCheck.scannedDirs.has(deletedKey)) {
							scheduledReconcile = true;
							const shownAtCheck = state.shown;
							void trackWatcher(withPendingDeleteReconcile(deletedKey, () => reconcileDeleteAgainstSnapshot(
								snapAtCheck.saveBoundary,
								snapAtCheck,
								normFile,
								snapAtCheck.started,
								snapAtCheck.clockDev,
								snapAtCheck.clocksByDev,
							)).then(invalidated => {
								if (!invalidated) { return; }
								state.changed = ++changes;
								state.changedBy = `delete:${file}`;
								if (roots.get(root) === state && state.shownSnapshot === snapAtCheck && state.shown === shownAtCheck) {
									clear(root, state, `delete-in-root file=${file} epoch=${state.changed}`);
								}
							}));
							continue;
						}
					}
					state.changed = ++changes;
					state.changedBy = `delete:${file}`;
					clear(root, state, `delete-in-root file=${file} epoch=${state.changed}`);
				}
			} else if (relevantOutside) {
				if (state.external && state.shownSnapshot) {
					if (isProvenAbsentFromSnapshot(state.shownSnapshot, normFile)) {
						continue;
					}
					const snapAtCheck = state.shownSnapshot;
					if ((snapAtCheck.files.has(deletedKey) && snapAtCheck.timesAtStart.has(deletedKey)) || snapAtCheck.scannedDirs.has(deletedKey)) {
						scheduledReconcile = true;
						const shownAtCheck = state.shown;
						void trackWatcher(withPendingDeleteReconcile(deletedKey, () => reconcileDeleteAgainstSnapshot(
							snapAtCheck.saveBoundary,
							snapAtCheck,
							normFile,
							snapAtCheck.started,
							snapAtCheck.clockDev,
							snapAtCheck.clocksByDev,
						)).then(invalidated => {
							if (!invalidated) { return; }
							state.outside = ++changes;
							state.outsideBy = `delete:${file}`;
							if (state.external && roots.get(root) === state && state.shownSnapshot === snapAtCheck && state.shown === shownAtCheck) {
								clear(root, state, `outside delete:${file} epoch=${state.outside}`);
							}
						}));
						continue;
					}
				}
				state.outside = ++changes;
				state.outsideBy = `delete:${file}`;
				if (state.external) { clear(root, state, `outside delete:${file} epoch=${state.outside}`); }
			}
		}
		const affectedRootSet = new Set(matchingInRoots);
		for (const [tokenKey, ref] of [...inFlightRuns]) {
			const run = ref.deref();
			if (!run) { inFlightRuns.delete(tokenKey); continue; }
			if (!run.deleteEvents) { continue; }
			let pushEvent = false;
			if (matchingInRoots.length) {
				if ((run.inRootDeleteCount ?? 0) < 8192) {
					run.inRootDeleteCount = (run.inRootDeleteCount ?? 0) + 1;
					pushEvent = true;
				} else {
					run.overflowedDeleteRoots ??= new Set<string>();
					for (const rk of matchingInRoots) { run.overflowedDeleteRoots.add(rk); }
				}
			}
			if (relevantOutside) {
				if ((run.outsideDeleteCount ?? 0) < 8192) {
					run.outsideDeleteCount = (run.outsideDeleteCount ?? 0) + 1;
					pushEvent = true;
				} else {
					run.outsideDeleteOverflow = true;
				}
			}
			if (pushEvent) {
				run.deleteEvents.push({ file: normFile, seq: delSeq, affectedRoots: affectedRootSet, relevantOutside });
			}
		}
		for (const activeDeletions of activeScanDeletions) { activeDeletions.add(normFile); }
		knownMembers.removeUnder(normFile);
		removeUnderLiveIndex(normFile);
		for (const rootIdx of knownMembersByRoot.values()) { rootIdx.removeUnder(normFile); }
		if (!scheduledReconcile && hadKnownAny) {
			const verifySeq = ++observationSeq;
			void trackWatcher(withPendingDeleteReconcile(deletedKey, () => withWatcherConcurrency(async () => {
				const meta = await (lstatFile ? lstatFile(normFile) : statFile(normFile)).catch(() => undefined);
				if (!meta || latestDeleteSeqFor(normFile) > verifySeq) { return; }
				if (meta.isDirectory?.() === true || meta.isSymbolicLink?.() === true) {
					restoreLiveExistingDirOrLink(normFile);
					return;
				}
				const obs = await observeFileAtomically(normFile, undefined, () => true);
				if (obs.kind === 'missing' || obs.kind === 'error') { return; }
				if (latestDeleteSeqFor(normFile) > verifySeq) { return; }
				clearActiveDeletedExactAndAncestors(normFile);
				if (projectFile(normFile)) { addKnownMember(deletedKey, normFile); }
				if (isWatchedPath(normFile)) {
					addLiveEntryBounded(normFile);
					if (obs.kind !== 'unstable') {
						putLiveVersion(deletedKey, {
							time: stampedFileTime(obs.info, platform),
							size: obs.kind === 'ok' ? obs.info.size : undefined,
							entryKind: obs.kind === 'ok' ? 'regular' : 'nonRegular',
							version: obs.kind === 'ok' ? obs.version : undefined,
							unhashed: obs.kind === 'ok' ? Boolean(obs.unhashedByBudget) || obs.version === undefined : false,
							rawMeta: obs.rawMeta,
						});
					}
				}
			})));
		}
		if (paths.basename(normFile).toLowerCase() === 'tsuzuri.toml') {
			invalidateManifestForFile(normFile);
		}
		if (shouldRefreshForManifest(normFile)) {
			void trackScan(scheduleBackgroundRefresh());
		}
	}
	function rootState(root: string, refresh = true): RootResult {
		let state = roots.get(root);
		if (!state) {
			allowedPackages.add(memberKey(root));
			if (!allowedByRoot.has(memberKey(root))) { allowedByRoot.set(memberKey(root), new Set([memberKey(root)])); }
			const created: RootResult = {
				uris: [], external: false, shown: -Infinity,
				changed: changes, nonDeleteChanged: changes,
				outside: changes, nonDeleteOutside: changes,
				written: -Infinity, writtenCrossDev: false,
				writtenOutside: -Infinity, writtenOutsideCrossDev: false,
				// Every deletion under the root (a folder that is deleted or moved arrives as one event of the folder), and the
				// sources created or written under it, which the workspace's watcher misses for a root outside the workspace
				// folders (`tsuzuri.projectPath`, an absolute `project` of a debug configuration).
				watcher: vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(root, '**')),
			};
			if (refresh) {
				void trackScan(refreshAllowedPackages([root]).then(res => scanTrees(res.allForSeeds)));
			}
			created.watcher.onDidDelete(deleted);
			const onWrite = (kind: 'create' | 'change') => (uri: vscode.Uri) => {
				if (heldWritesPredicate?.(uri.fsPath)) {
					heldWriteCallbacks.push(() => onWrite(kind)(uri));
					return;
				}
				if (kind === 'create') {
					dirListingCache.delete(memberKey(paths.dirname(uri.fsPath)));
					if (activeDeletedPaths.overlaps(uri.fsPath) || isAncestorOfAllowedPackage(uri.fsPath) || affectsPackage(root, uri.fsPath, isAllowedPackage, platform)) {
						confirmCreatedPath(uri.fsPath);
					}
				}
				if (!projectFile(uri.fsPath)) { return; }
				if (paths.basename(uri.fsPath).toLowerCase() === 'tsuzuri.toml') {
					invalidateManifestForFile(uri.fsPath);
				}
				const check = async () => {
					if (shouldRefreshForManifest(uri.fsPath)) { await scheduleBackgroundRefresh(); }
					if (affectsPackage(root, uri.fsPath, isAllowedPackage, platform)) { await stamped(uri, kind); }
				};
				void trackWatcher(check());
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
		const next = ++changes;
		state.outside = next;
		state.outsideBy = by;
		state.nonDeleteOutside = next;
		state.nonDeleteOutsideBy = by;
		if (state.external) { clear(root, state, `outside ${by} epoch=${state.outside}`); }
	}
	/**
	 * An edit of `file` in the editor (G39 spec 3) changes the roots that contain it, and when it is a Tsuzuri source, also
	 * the results of the other roots that point outside their root.
	 */
	function edited(file: string, source: boolean) {
		clearActiveDeletedForExisting(file);
		if (liveEditedKeys.size >= 8192) {
			const oldest = liveEditedKeys.values().next().value;
			if (oldest !== undefined) { liveEditedKeys.delete(oldest); }
		}
		liveEditedKeys.add(memberKey(file));
		for (const [root, state] of roots) {
			if (inRoot(root, file, platform)) {
				const next = ++changes;
				state.changed = next;
				state.changedBy = `edit:${file}`;
				state.nonDeleteChanged = next;
				state.nonDeleteChangedBy = `edit:${file}`;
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
				const next = ++changes;
				state.changed = next;
				state.changedBy = `${file} (${detail})`;
				state.nonDeleteChanged = next;
				state.nonDeleteChangedBy = `${file} (${detail})`;
				clear(root, state, `stat-error-in-root file=${file} (${detail}) epoch=${state.changed}`);
			} else if (relevantOutside) {
				changedOutside(root, state, `${file} (${detail})`);
			}
		}
	}
	function written(
		file: string,
		time: number,
		detail: string,
		kind: 'create' | 'change' = 'change',
		version?: string,
		size?: number,
		startSeq?: number,
		endSeq?: number,
		entryKind: 'regular' | 'nonRegular' = 'regular',
		rawMeta?: RawFileMeta,
		unhashedByBudget = false,
	) {
		const key = memberKey(file);
		const seq = startSeq ?? ++observationSeq;
		const finishSeq = endSeq ?? seq;
		if ((latestWatcherStartSeq.get(key) ?? 0) > seq) { return; }
		if (latestWatcherStartSeq.size >= 4096) {
			const oldest = latestWatcherStartSeq.keys().next().value;
			if (oldest !== undefined) { latestWatcherStartSeq.delete(oldest); }
		}
		latestWatcherStartSeq.set(key, seq);
		const lastDel = latestDeleteSeqFor(file);
		const prevAlive = lastObservedAliveSeq.get(key) ?? 0;
		const tombstoneDeleteSeq = kind === 'create' && lastDel > prevAlive ? lastDel : undefined;
		recordObservedAlive(key, seq);
		if (kind === 'create') {
			dirListingCache.delete(memberKey(paths.dirname(file)));
			if (lastDel <= seq) { recordCreatedSeq(file, seq); }
		}
		addKnownMember(key, file);
		if (isWatchedPath(file)) {
			addLiveEntryBounded(file);
			liveEditedKeys.delete(key);
			const prevLive = liveVersions.get(key);
			const canReusePrevVersion = version === undefined
				&& !unhashedByBudget
				&& entryKind === 'regular'
				&& prevLive?.entryKind === 'regular'
				&& prevLive.time === time
				&& prevLive.size === size
				&& (!prevLive.rawMeta || !rawMeta || (
					prevLive.rawMeta.mtimeMs === rawMeta.mtimeMs
					&& prevLive.rawMeta.ctimeMs === rawMeta.ctimeMs
					&& prevLive.rawMeta.ino === rawMeta.ino
				));
			putLiveVersion(key, {
				time,
				rawMeta,
				size,
				entryKind,
				version: canReusePrevVersion ? prevLive?.version : version,
				unhashed: canReusePrevVersion ? prevLive?.unhashed : unhashedByBudget,
				dev: rawMeta?.dev,
			});
		}
		const event: WriteEventRecord = {
			file,
			time,
			rawMeta,
			size,
			entryKind,
			kind,
			version,
			unhashed: unhashedByBudget,
			tombstoneDeleteSeq,
			completedSeq: seq,
			endSeq: finishSeq,
			detail,
		};
		const matchingInRoots: string[] = [];
		let affectsOutsideAnyRoot = false;
		for (const root of roots.keys()) {
			if (inRoot(root, file, platform)) {
				if (affectsPackage(root, file, isAllowedForRoot(root), platform)) {
					matchingInRoots.push(memberKey(root));
				}
			} else {
				affectsOutsideAnyRoot = true;
			}
		}
		for (const [tokenKey, ref] of [...inFlightRuns]) {
			const run = ref.deref();
			if (!run) {
				inFlightRuns.delete(tokenKey);
				continue;
			}
			if (!run.writeEvents) { continue; }
			let pushEvent = false;
			if (matchingInRoots.length) {
				if ((run.inRootWriteCount ?? 0) < 8192) {
					run.inRootWriteCount = (run.inRootWriteCount ?? 0) + 1;
					pushEvent = true;
				} else {
					run.overflowedRoots ??= new Set<string>();
					for (const rk of matchingInRoots) { run.overflowedRoots.add(rk); }
				}
			}
			if (affectsOutsideAnyRoot || roots.size === 0) {
				if ((run.outsideWriteCount ?? 0) < 8192) {
					run.outsideWriteCount = (run.outsideWriteCount ?? 0) + 1;
					pushEvent = true;
				} else {
					run.outsideWriteOverflow = true;
				}
			}
			// Give each run its own copy so `prepare` never mutates a `WriteEventRecord` shared across concurrent runs.
			if (pushEvent) { run.writeEvents.push({ ...event }); }
		}
		const sameProbeDev = clockDev === undefined || rawMeta?.dev === undefined || rawMeta.dev === clockDev;
		for (const [root, state] of roots) {
			if (inRoot(root, file, platform)) {
				if (!affectsPackage(root, file, isAllowedForRoot(root), platform)) { continue; }
				if (state.shownSnapshot && isCoveredBySnapshot(state.shownSnapshot, file)) {
					const snapAtCheck = state.shownSnapshot;
					const shownAtCheck = state.shown;
					void trackWatcher(reconcileEventAgainstSnapshot(snapAtCheck, event).then(changed => {
						if (changed && roots.get(root) === state && state.shownSnapshot === snapAtCheck && state.shown === shownAtCheck) {
							clear(root, state, `snapshot-write-in-root file=${file} time=${time} (${detail})`);
						}
					}));
					continue;
				}
				if (sameProbeDev && time >= state.written) { state.written = time; state.writtenBy = `${file} (${detail})`; }
				if (!sameProbeDev) { state.writtenCrossDev = true; }
				if (changedWithoutCoverage(state.shownSnapshot, state.shownSnapshot?.saveBoundary, event, state.shown, state.shownClockDev, state.shownClocksByDev)) {
					clear(root, state, `write-in-root file=${file} time=${time} (${detail}) shown=${state.shown}`);
				}
			} else {
				if (state.external && state.shownSnapshot && isCoveredBySnapshot(state.shownSnapshot, file)) {
					const snapAtCheck = state.shownSnapshot;
					const shownAtCheck = state.shown;
					void trackWatcher(reconcileEventAgainstSnapshot(snapAtCheck, event).then(changed => {
						if (changed && roots.get(root) === state && state.shownSnapshot === snapAtCheck && state.shown === shownAtCheck) {
							clear(root, state, `snapshot-write-outside file=${file} time=${time} (${detail})`);
						}
					}));
					continue;
				}
				if (sameProbeDev && time >= state.writtenOutside) { state.writtenOutside = time; state.writtenOutsideBy = `${file} (${detail})`; }
				if (!sameProbeDev) { state.writtenOutsideCrossDev = true; }
				if (state.external && changedWithoutCoverage(state.shownSnapshot, state.shownSnapshot?.saveBoundary, event, state.shown, state.shownClockDev, state.shownClocksByDev)) {
					clear(root, state, `write-outside file=${file} time=${time} (${detail}) shown=${state.shown}`);
				}
			}
		}
		recordProcessedWrite(key, size);
	}
	function endRun(run?: RunStart) {
		if (!run) { return; }
		const sym = runTokens.get(run);
		if (sym !== undefined) {
			inFlightRuns.delete(sym);
			runTokens.delete(run);
		}
	}
	const waitWithSignal = async (promise: Promise<void>, signal?: AbortSignal): Promise<void> => {
		await waitForValueWithSignal(promise, signal);
	};
	const verifySaveBoundaryAsync = async (
		boundary: SaveBoundary,
		initialRoots: readonly string[],
		started: number,
		startedSeq: number,
		boundaryClockDev: number | undefined,
		boundaryClocksByDev: ReadonlyMap<number, number> | undefined,
		getSignal: () => AbortSignal | undefined,
	): Promise<void> => {
		const checkStat = lstatFile ?? statFile;
		const allowedSnapshot = [...allowedPackages];
		const inSeedScope = (rawPath: string) => {
			const key = memberKey(rawPath);
			return initialRoots.some(r => inRoot(r, rawPath, platform))
				|| allowedSnapshot.some(pkgKey => key === pkgKey || key.startsWith(pkgKey + paths.sep));
		};
		const isPreStartMissing = async (rawPath: string): Promise<boolean> => {
			if (latestDeleteSeqFor(rawPath) > startedSeq) { return false; }
			if (env.listFiles) { return true; }
			const parentDir = paths.dirname(rawPath);
			if (parentDir === rawPath) { return false; }
			const pm = await checkStat(parentDir).catch(() => undefined);
			if (!pm) { return latestDeleteSeqFor(parentDir) <= startedSeq; }
			const pDevStart = resolveBaselineClockForDev(pm.dev, started, boundaryClockDev, boundaryClocksByDev);
			if (pDevStart === undefined) { return false; }
			return stampedFileTime(pm, platform) < pDevStart;
		};
		const seedProjFiles: [string, string][] = [];
		const otherProjFiles: [string, string][] = [];
		const nonProjFiles: [string, string][] = [];
		for (const [fk, fr] of boundary.entries.rawByKey) {
			if (projectFile(fr)) {
				if (inSeedScope(fr)) { seedProjFiles.push([fk, fr]); }
				else { otherProjFiles.push([fk, fr]); }
			} else {
				nonProjFiles.push([fk, fr]);
			}
		}
		const filesToCheck = [...seedProjFiles, ...otherProjFiles, ...nonProjFiles].slice(0, 256);
		let dirtyRehashed = 0;
		const dirtyBudget: HashBudget = { bytesUsed: 0, maxBytes: 4 * 1024 * 1024 };
		for (let i = 0; i < filesToCheck.length; i += 16) {
			if (getSignal()?.aborted) { return; }
			const chunk = filesToCheck.slice(i, i + 16);
			await Promise.all(chunk.map(async ([fk, fr]) => {
				if (getSignal()?.aborted) { return; }
				const isProj = projectFile(fr);
				try {
					const fm = await checkStat(fr);
					if (getSignal()?.aborted) { return; }
					boundary.confirmedPresentAtStart.add(fk);
					if (!isProj) { return; }
					const baseVer = boundary.versions.get(fk);
					const matchesBase = !boundary.editedKeys.has(fk)
						&& baseVer !== undefined
						&& !baseVer.unhashed
						&& baseVer.version !== undefined
						&& stampedFileTime(fm, platform) === baseVer.time
						&& (baseVer.size === undefined || fm.size === undefined || fm.size === baseVer.size)
						&& (!baseVer.rawMeta || (
							fm.mtimeMs === baseVer.rawMeta.mtimeMs
							&& fm.ctimeMs === baseVer.rawMeta.ctimeMs
							&& (!baseVer.rawMeta.ino || !fm.ino || (fm.ino === baseVer.rawMeta.ino && fm.dev === baseVer.rawMeta.dev))
						));
					const fmDevStart = resolveBaselineClockForDev(fm.dev, started, boundaryClockDev, boundaryClocksByDev);
					const withinStartClock = env.listFiles || fmDevStart === undefined || (stampedFileTime(fm, platform) <= fmDevStart && Math.trunc(fm.ctimeMs) <= fmDevStart);
					if (matchesBase && baseVer?.version !== undefined) {
						boundary.confirmedStartVersions.set(fk, baseVer.version);
					} else if (withinStartClock && inSeedScope(fr) && dirtyRehashed < 16) {
						dirtyRehashed++;
						const obs = await observeFileAtomically(fr, undefined, () => true, dirtyBudget);
						if (getSignal()?.aborted) { return; }
						const obsDevStart = obs.kind === 'ok'
							? resolveBaselineClockForDev(obs.rawMeta.dev, started, boundaryClockDev, boundaryClocksByDev)
							: undefined;
						const obsWithinStart = obs.kind === 'ok'
							&& (env.listFiles || obsDevStart === undefined || (stampedFileTime(obs.info, platform) <= obsDevStart && Math.trunc(obs.rawMeta.ctimeMs) <= obsDevStart));
						if (obs.kind === 'ok' && obsWithinStart && !obs.unhashedByBudget) {
							boundary.versions.set(fk, {
								time: stampedFileTime(obs.info, platform),
								size: obs.info.size,
								entryKind: 'regular',
								version: obs.version,
								unhashed: false,
								rawMeta: obs.rawMeta,
							});
							if (obs.version !== undefined) {
								boundary.confirmedStartVersions.set(fk, obs.version);
							}
						} else if (boundary.editedKeys.has(fk)) {
							boundary.versions.delete(fk);
						}
					} else if (boundary.editedKeys.has(fk)) {
						boundary.versions.delete(fk);
					}
				} catch (err) {
					if (!getSignal()?.aborted && isMissingError(err) && await isPreStartMissing(fr)) {
						boundary.confirmedAbsentAtStart.add(fk);
						boundary.entries.removeExact(fr);
						boundary.versions.delete(fk);
					}
				}
			}));
		}
		const dirCandidates: [string, string][] = [];
		const otherDirs: [string, string][] = [];
		for (const [dk, dr] of boundary.scannedDirRaws) {
			if (inSeedScope(dr)) { dirCandidates.push([dk, dr]); }
			else { otherDirs.push([dk, dr]); }
		}
		const dirsToCheck = env.listFiles ? [] : [...dirCandidates, ...otherDirs].slice(0, 256);
		for (let i = 0; i < dirsToCheck.length; i += 16) {
			if (getSignal()?.aborted) { return; }
			const chunk = dirsToCheck.slice(i, i + 16);
			await Promise.all(chunk.map(async ([dk, dr]) => {
				if (getSignal()?.aborted) { return; }
				try {
					const dm = await checkStat(dr);
					if (dm.isSymbolicLink?.() !== true && dm.isDirectory?.() !== false) {
						boundary.confirmedPresentAtStart.add(dk);
					}
				} catch (err) {
					if (!getSignal()?.aborted && isMissingError(err) && await isPreStartMissing(dr)) {
						boundary.confirmedAbsentAtStart.add(dk);
						boundary.scannedDirs.delete(dk);
						boundary.childDirs.get(memberKey(paths.dirname(dr)))?.delete(dk);
						for (const [subK, subR] of boundary.scannedDirRaws) {
							if (inRoot(dr, subR, platform)) {
								boundary.confirmedAbsentAtStart.add(subK);
								boundary.scannedDirs.delete(subK);
							}
						}
						for (const [fk, fr] of boundary.entries.rawByKey) {
							if (inRoot(dr, fr, platform) && !boundary.confirmedPresentAtStart.has(fk)) {
								boundary.confirmedAbsentAtStart.add(fk);
							}
						}
						boundary.entries.removeUnder(dr);
					}
				}
			}));
		}
		boundary.verifiedSeq = ++observationSeq;
	};
	const activeRunSignals = new WeakMap<RunStart, AbortSignal>();
	/**
	 * Synchronously registers `initialRoots` and records the save-time change counter (`epoch`) right after `saveAll(false)`
	 * before any asynchronous root discovery (`refreshRoots`), then `prepare` snapshots the selected roots before compilation.
	 */
	function markStart(initialRoots: readonly string[] = [], signal?: AbortSignal): RunStart {
		for (const root of initialRoots) { rootState(root, false); }
		const started = clockNow();
		const wsDirs = (vscode.workspace.workspaceFolders ?? []).map(f => f.uri.fsPath);
		const clocksByDev = sampleClocksForPaths([...initialRoots, ...roots.keys(), ...wsDirs], started);
		const startedSeq = ++observationSeq;
		const saveBoundary = snapshotLiveBoundary();
		let runRef: RunStart | undefined;
		const boundaryVerifyPromise = signal?.aborted
			? Promise.resolve()
			: trackScan(verifySaveBoundaryAsync(saveBoundary, initialRoots, started, startedSeq, clockDev, clocksByDev, () => (runRef ? activeRunSignals.get(runRef) : undefined) ?? signal));
		const run: RunStart = {
			epoch: changes,
			started,
			startedSeq,
			clockDev,
			clocksByDev,
			saveBoundary,
			boundaryVerifyPromise,
			candidateRoots: [...initialRoots],
			watcherBytesUsed: 0,
			writeEvents: [],
			deleteEvents: [],
		};
		runRef = run;
		if (signal) { activeRunSignals.set(run, signal); }
		for (const [tokenKey, ref] of [...inFlightRuns]) {
			if (!ref.deref()) { inFlightRuns.delete(tokenKey); }
		}
		if (inFlightRuns.size >= 64) {
			const [oldestKey, oldestRef] = inFlightRuns.entries().next().value as [symbol, WeakRef<RunStart>];
			const evicted = oldestRef.deref();
			if (evicted) { evicted.evicted = true; }
			inFlightRuns.delete(oldestKey);
		}
		const sym = Symbol();
		runTokens.set(run, sym);
		inFlightRuns.set(sym, new WeakRef(run));
		return run;
	}
	/**
	 * Establishes verified run-start file baselines (`timesAtStart`, `sizesAtStart`, `versionsAtStart`) for `selectedRoots`
	 * and their transitive path dependencies (`allForSeeds`) — and, when an external path, Git, or registry dependency is
	 * present, a bounded workspace baseline (`maxDirs: 2048, maxFiles: 4096`, bounded total cold-read budget) — reusing
	 * `dirListingCache` and `fileDigestCache` while keeping `mark.started` as the save-time clock for uncovered paths.
	 */
	async function prepare(selectedRoots: readonly string[], markInput?: RunStart, signal?: AbortSignal): Promise<RunStart> {
		const mark = markInput ?? markStart(selectedRoots, signal);
		if (signal) { activeRunSignals.set(mark, signal); }
		for (const root of selectedRoots) { rootState(root, false); }
		mark.candidateRoots = [...selectedRoots];
		if (signal?.aborted) { return mark; }
		if (mark.boundaryVerifyPromise) { await waitWithSignal(mark.boundaryVerifyPromise, signal); }
		if (signal?.aborted) { return mark; }
		const { allForSeeds, depsByRoot, perRootAllowed, rootsWithRemoteDeps } = await refreshAllowedPackages(selectedRoots, true, mark.started, mark.clocksByDev, signal);
		if (signal?.aborted) { return mark; }
		const hashBudget: HashBudget = {
			bytesUsed: 0,
			maxBytes: maxPrepareFingerprintBytes,
		};
		const rootSnapshot = await scanTrees(allForSeeds, undefined, undefined, signal);
		rootSnapshot.started = mark.started;
		rootSnapshot.clockDev = mark.clockDev;
		rootSnapshot.clocksByDev = mark.clocksByDev ? new Map(mark.clocksByDev) : undefined;
		rootSnapshot.saveBoundary = mark.saveBoundary;
		if (signal?.aborted) { return mark; }
		// Prioritize project inputs (`rootSnapshot`) before spending fingerprinting budget on sibling workspace folders.
		await recordSnapshotStamps(rootSnapshot, signal, hashBudget, mark.started, allForSeeds);
		if (signal?.aborted) { return mark; }
		const hasExternalDeps = selectedRoots.some(root =>
			rootsWithRemoteDeps.has(memberKey(root))
			|| (depsByRoot.get(memberKey(root)) ?? []).some(dep => !inRoot(root, dep, platform)));
		mark.hasExternalDeps = hasExternalDeps;
		const wsFolders = (vscode.workspace.workspaceFolders ?? []).map(folder => folder.uri.fsPath);
		const fullSnapshot = hasExternalDeps && wsFolders.length
			? await scanTrees(wsFolders, rootSnapshot, { maxDirs: 2048, maxFiles: 4096 }, signal)
			: rootSnapshot;
		fullSnapshot.started = mark.started;
		fullSnapshot.clockDev = mark.clockDev;
		fullSnapshot.clocksByDev = mark.clocksByDev ? new Map(mark.clocksByDev) : undefined;
		fullSnapshot.saveBoundary = mark.saveBoundary;
		if (signal?.aborted) { return mark; }
		if (fullSnapshot !== rootSnapshot) {
			await recordSnapshotStamps(fullSnapshot, signal, hashBudget, mark.started, wsFolders);
			if (signal?.aborted) { return mark; }
		}
		mark.snapshotReadySeq = ++observationSeq;
		mark.rootSnapshot = rootSnapshot;
		mark.fullSnapshot = fullSnapshot;
		mark.allowedByRoot = perRootAllowed;
		if (mark.writeEvents?.length) {
			const pending = mark.writeEvents;
			mark.writeEvents = [];
			mark.inRootWriteCount = 0;
			mark.outsideWriteCount = 0;
			const boundaryClock = mark.clockDev;
			const boundaryClocksByDev = mark.clocksByDev;
			const isNewerThanSaveBoundary = (ev: WriteEventRecord): boolean => {
				const k = memberKey(ev.file);
				const b = mark.saveBoundary;
				if (wasRecreatedAfterBaseline(fullSnapshot, b, ev)) { return true; }
				const devStart = resolveBaselineClockForDev(ev.rawMeta?.dev, mark.started, boundaryClock, boundaryClocksByDev);
				const coveredByFull = isCoveredBySnapshot(fullSnapshot, ev.file);
				if (fullSnapshot.files.has(k) && coveredByFull) {
					if (changedAgainstSnapshot(fullSnapshot, ev)) {
						return mark.startedSeq !== undefined && ev.completedSeq > mark.startedSeq;
					}
					if (changedSinceSaveBoundary(fullSnapshot, ev, true)) {
						return true;
					}
					if (devStart === undefined) {
						return isNewlyCreatedInBoundary(b, ev.file);
					}
					// `ev` matched `fullSnapshot` and `changedSinceSaveBoundary` was false: if `b` had already scanned the parent
					// directory and did NOT see `ev.file` yet, distinguish a delayed pre-`markStart` creation from a post-`markStart`
					// old-`mtime` move/same-tick create via the parent directory's own modification timestamp (`dirStamp.time < parentDevStart`).
					if (isNewlyCreatedInBoundary(b, ev.file)) {
						const parentKey = memberKey(paths.dirname(paths.normalize(ev.file)));
						const parentStamp = fullSnapshot.dirTimesAtScan.get(parentKey);
						if (!parentStamp) { return true; }
						const parentDevStart = resolveBaselineClockForDev(parentStamp.dev, mark.started, boundaryClock, boundaryClocksByDev);
						return parentDevStart === undefined || parentStamp.time >= parentDevStart;
					}
					return false;
				}
				if (isNewlyCreatedAfterSnapshot(fullSnapshot, ev.file)) { return true; }
				if (!coveredByFull && isNewlyCreatedInBoundary(b, ev.file)) {
					return devStart === undefined || ev.time > devStart || platform === 'win32';
				}
				if (devStart === undefined) {
					return changedWithoutCoverage(fullSnapshot, b, ev, mark.started, boundaryClock, boundaryClocksByDev);
				}
				return ev.time > devStart;
			};
			const latestByFile = new Map<string, WriteEventRecord>();
			for (const ev of pending) {
				const k = memberKey(ev.file);
				if (isNewerThanSaveBoundary(ev)) {
					latestByFile.set(k, { ...ev, confirmedPostStart: true });
					continue;
				}
				const capturedSeq = fullSnapshot.capturedAtSeq.get(k);
				if (capturedSeq !== undefined && ev.endSeq < capturedSeq) { continue; }
				const prev = latestByFile.get(k);
				if (prev?.confirmedPostStart) { continue; }
				if (!prev || ev.completedSeq >= prev.completedSeq) { latestByFile.set(k, ev); }
			}
			const kept: WriteEventRecord[] = [];
			for (const ev of latestByFile.values()) {
				const changed = ev.confirmedPostStart
					? true
					: isCoveredBySnapshot(fullSnapshot, ev.file)
						? await reconcileEventAgainstSnapshot(fullSnapshot, ev)
						: changedWithoutCoverage(fullSnapshot, mark.saveBoundary, ev, mark.started, mark.clockDev, mark.clocksByDev);
				if (changed) {
					kept.push({ ...ev, confirmedPostStart: true });
				}
			}
			const arrivedDuringReconcile = mark.writeEvents ?? [];
			mark.writeEvents = [...kept, ...arrivedDuringReconcile];
		}
		recordTrace(`begin roots=[${selectedRoots.join(', ')}] epoch=${mark.epoch} started=${mark.started} wall=${Date.now()}`);
		return mark;
	}
	function begin(startedRoots: readonly string[], signal?: AbortSignal): Promise<RunStart> {
		return prepare(startedRoots, markStart(startedRoots, signal), signal);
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
	const selectWatcherHashTarget = (
		file: string,
		info: { mtimeMs: number; ctimeMs: number; size?: number; dev?: number },
		seq: number,
	): { needHash: boolean; budget?: HashBudget } => {
		const key = memberKey(file);
		const time = stampedFileTime(info, platform);
		const estBytes = typeof info.size === 'number' && info.size > 0 ? info.size : 0;
		const runsNeedingHash: RunStart[] = [];
		let anyRunOverBudget = false;
		for (const [tokenKey, ref] of [...inFlightRuns]) {
			const run = ref.deref();
			if (!run) {
				inFlightRuns.delete(tokenKey);
				continue;
			}
			const cands = run.candidateRoots;
			if (cands && cands.length > 0 && run.hasExternalDeps === false) {
				const relevantToCandidate = cands.some(r =>
					inRoot(r, file, platform) && affectsPackage(r, file, isAllowedForRoot(r, run.allowedByRoot), platform));
				if (!relevantToCandidate) { continue; }
			}
			const snap = run.fullSnapshot ?? run.rootSnapshot;
			let runNeeds = false;
			if (snap) {
				if (isCoveredBySnapshot(snap, file)) {
					if (!snap.unhashedFiles.has(key)) {
						const end = snap.capturedEndSeq.get(key);
						if (snap.timesAtStart.get(key) === time || (end !== undefined && seq <= end)) {
							runNeeds = true;
						}
					}
				} else {
					const b = snap.saveBoundary ?? run.saveBoundary;
					if (b?.confirmedStartVersions.has(key)) {
						runNeeds = true;
					} else if (b?.entries.hasExact(key) && !b.editedKeys.has(key)) {
						const bv = b.versions.get(key);
						if (bv !== undefined && bv.version !== undefined && bv.time === time && (bv.size === undefined || info.size === undefined || bv.size === info.size)) {
							runNeeds = true;
						}
					}
				}
			} else {
				const devStart = resolveBaselineClockForDev(info.dev, run.started, run.clockDev, run.clocksByDev);
				if (devStart === undefined || time <= devStart) {
					runNeeds = true;
				} else {
					const b = run.saveBoundary;
					if (b?.confirmedStartVersions.has(key)) {
						runNeeds = true;
					} else if (b?.entries.hasExact(key) && !b.editedKeys.has(key)) {
						const bv = b.versions.get(key);
						if (bv !== undefined && bv.time === time) { runNeeds = true; }
					}
				}
			}
			if (runNeeds) {
				if ((run.watcherBytesUsed ?? 0) + estBytes <= maxPrepareFingerprintBytes) {
					runsNeedingHash.push(run);
				} else {
					anyRunOverBudget = true;
				}
			}
		}
		let shownNeeds = false;
		for (const [root, state] of roots) {
			const snap = state.shownSnapshot;
			if (!snap) { continue; }
			if (inRoot(root, file, platform)) {
				if (!affectsPackage(root, file, isAllowedForRoot(root), platform)) { continue; }
			} else if (!state.external) {
				continue;
			}
			if (isCoveredBySnapshot(snap, file)) {
				if (snap.unhashedFiles.has(key)) { continue; }
				const end = snap.capturedEndSeq.get(key);
				if (snap.timesAtStart.get(key) === time || (end !== undefined && seq <= end)) {
					shownNeeds = true;
					break;
				}
			} else {
				const b = snap.saveBoundary;
				if (b?.confirmedStartVersions.has(key)) {
					shownNeeds = true;
					break;
				}
				if (b?.entries.hasExact(key) && !b.editedKeys.has(key)) {
					const bv = b.versions.get(key);
					if (bv !== undefined && bv.version !== undefined && bv.time === time && (bv.size === undefined || info.size === undefined || bv.size === info.size)) {
						shownNeeds = true;
						break;
					}
				}
			}
		}
		if (!runsNeedingHash.length && !shownNeeds) {
			if (anyRunOverBudget) {
				return { needHash: true, budget: { bytesUsed: maxPrepareFingerprintBytes, maxBytes: maxPrepareFingerprintBytes } };
			}
			return { needHash: false };
		}
		if (runsNeedingHash.length) {
			const maxUsed = Math.max(...runsNeedingHash.map(r => r.watcherBytesUsed ?? 0));
			const sharedBudget: HashBudget = { bytesUsed: maxUsed, maxBytes: maxPrepareFingerprintBytes };
			return {
				needHash: true,
				budget: new Proxy(sharedBudget, {
					set(target, prop, value) {
						if (prop === 'bytesUsed' && typeof value === 'number') {
							const delta = value - target.bytesUsed;
							target.bytesUsed = value;
							if (delta !== 0) {
								for (const r of runsNeedingHash) {
									r.watcherBytesUsed = Math.max(0, (r.watcherBytesUsed ?? 0) + delta);
								}
							}
							return true;
						}
						return Reflect.set(target, prop, value);
					},
				}),
			};
		}
		return { needHash: true };
	};
	const stamped = (uri: vscode.Uri, kind: 'create' | 'change'): Promise<void> => {
		const filePath = uri.fsPath;
		const key = memberKey(filePath);
		const active = inFlightStamps.get(key);
		if (active) {
			active.rerunKind = active.rerunKind === 'create' || kind === 'create' ? 'create' : 'change';
			return Promise.resolve();
		}
		const state: { rerunKind?: 'create' | 'change' } = {};
		inFlightStamps.set(key, state);
		return (async () => {
			try {
				let currentKind: 'create' | 'change' | undefined = kind;
				while (currentKind) {
					const runKind = currentKind;
					state.rerunKind = undefined;
					const outcome = await withWatcherConcurrency(async () => {
						let targetBudget: HashBudget | undefined;
						return observeFileAtomically(
							filePath,
							undefined,
							(info, seq) => {
								const sel = selectWatcherHashTarget(filePath, info, seq);
								targetBudget = sel.budget;
								return sel.needHash;
							},
							{
								get bytesUsed() { return targetBudget?.bytesUsed ?? 0; },
								set bytesUsed(v: number) { if (targetBudget) { targetBudget.bytesUsed = v; } },
								get maxBytes() { return targetBudget ? targetBudget.maxBytes : Infinity; },
							},
						);
					});
					if (outcome.kind === 'missing') {
						recordTrace(`stat-missing file=${filePath} code=missing`);
						recordProcessedWrite(key);
					} else if (outcome.kind === 'unstable') {
						recordTrace(`stat-error file=${filePath} code=concurrent-write`);
						unclassifiedWrite(filePath, 'stat-error=concurrent-write');
						recordProcessedWrite(key);
					} else if (outcome.kind === 'error') {
						const code = (outcome.error as NodeJS.ErrnoException)?.code ?? String(outcome.error);
						recordTrace(`stat-error file=${filePath} code=${code}`);
						unclassifiedWrite(filePath, `stat-error=${code}`);
						recordProcessedWrite(key);
					} else if (latestDeleteSeqFor(filePath) > outcome.seq) {
						recordTrace(`stat-missing file=${filePath} code=deleted-during-read`);
						recordProcessedWrite(key);
					} else {
						const time = stampedFileTime(outcome.info, platform);
						if (outcome.kind === 'nonRegular') {
							written(filePath, time, `nonRegular mtimeMs=${outcome.info.mtimeMs} ctimeMs=${outcome.info.ctimeMs}`, runKind, undefined, undefined, outcome.seq, outcome.endSeq, 'nonRegular', outcome.rawMeta);
						} else {
							written(filePath, time, `mtimeMs=${outcome.info.mtimeMs} ctimeMs=${outcome.info.ctimeMs}`, runKind, outcome.version, outcome.info.size, outcome.seq, outcome.endSeq, 'regular', outcome.rawMeta, Boolean(outcome.unhashedByBudget));
						}
					}
					currentKind = state.rerunKind;
				}
			} finally {
				inFlightStamps.delete(key);
			}
		})();
	};
	const watchSource = (kind: 'create' | 'change') => (uri: vscode.Uri) => {
		if (heldWritesPredicate?.(uri.fsPath)) {
			heldWriteCallbacks.push(() => watchSource(kind)(uri));
			return;
		}
		if (kind === 'create') {
			dirListingCache.delete(memberKey(paths.dirname(uri.fsPath)));
			if (shouldConfirmCreatedPath(uri.fsPath)) { confirmCreatedPath(uri.fsPath); }
		}
		if (paths.basename(uri.fsPath).toLowerCase() === 'tsuzuri.toml') {
			invalidateManifestForFile(uri.fsPath);
		}
		const check = async () => {
			if (shouldRefreshForManifest(uri.fsPath)) { await scheduleBackgroundRefresh(); }
			const folder = vscode.workspace.getWorkspaceFolder(uri)?.uri.fsPath;
			if (folder && !affectsPackage(folder, uri.fsPath, isAllowedPackage, platform)) { return; }
			await stamped(uri, kind);
		};
		void trackWatcher(check());
	};
	const sources = vscode.workspace.createFileSystemWatcher(`**/${sourceFiles}`);
	// Each root's own watcher sees the deletions under it; this one sees those outside it, where a path dependency's
	// deleted folder also arrives as one event, and clears deletion tombstones only once a recreated path is confirmed to exist.
	const removals = vscode.workspace.createFileSystemWatcher('**', false, true, false);
	context.subscriptions.push(sources, sources.onDidCreate(watchSource('create')), sources.onDidChange(watchSource('change')), removals,
		removals.onDidCreate(uri => {
			dirListingCache.delete(memberKey(paths.dirname(uri.fsPath)));
			if (shouldConfirmCreatedPath(uri.fsPath)) { confirmCreatedPath(uri.fsPath); }
		}),
		removals.onDidDelete(deleted),
		vscode.workspace.onDidChangeTextDocument(event => {
			const document = event.document.uri;
			if (event.contentChanges.length && document.scheme === 'file') { edited(document.fsPath, projectFile(document.fsPath)); }
		}),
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
				knownMembers.removeUnder(folder.uri.fsPath);
				removeUnderLiveIndex(folder.uri.fsPath);
				for (const rootIdx of knownMembersByRoot.values()) { rootIdx.removeUnder(folder.uri.fsPath); }
				for (const [key, raw] of [...trackedSeedRoots]) {
					if (inRoot(folder.uri.fsPath, raw, platform)) { trackedSeedRoots.delete(key); }
				}
			}
			if (event.added.length || event.removed.length) {
				void trackScan(refreshAllowedPackages([]));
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
			for (const vp of volumeProbes.values()) {
				if (vp.fd !== undefined) {
					try { closeSync(vp.fd); } catch { /* ignore */ }
				}
				if (vp.file !== undefined) {
					try { unlinkSync(vp.file); } catch { /* ignore */ }
				}
				try { rmSync(vp.dir, { recursive: true, force: true }); } catch { /* ignore */ }
				if (vp.createdParent !== undefined) {
					try { rmdirSync(vp.createdParent); } catch { /* ignore if non-empty */ }
				}
			}
			volumeProbes.clear();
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
		if (start.boundaryVerifyPromise) { await start.boundaryVerifyPromise; }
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
		const external = [...grouped.keys()].some(file => !inRoot(root, file, platform));
		const rootKey = memberKey(root);
		const rootAllowed = isAllowedForRoot(root, start.allowedByRoot);
		let inRootWriteChange: WriteEventRecord | undefined;
		let outsideWriteChange: WriteEventRecord | undefined;
		let inRootDeleteChange: string | undefined;
		let outsideDeleteChange: string | undefined;
		const liveEvents = start.writeEvents ?? [];
		const liveDeletes = start.deleteEvents ?? [];
		// Unified live-indexed pass over `start.writeEvents` and `start.deleteEvents` so writes arriving while a delete
		// reconciliation awaits disk I/O (and deletes arriving while a write reconciliation awaits disk I/O) are both visited.
		let wIdx = 0;
		let dIdx = 0;
		const writesSettled = () => Boolean(inRootWriteChange && (!external || outsideWriteChange));
		const deletesSettled = () => Boolean(inRootDeleteChange && (!external || outsideDeleteChange));
		while ((wIdx < liveEvents.length && !writesSettled()) || (dIdx < liveDeletes.length && !deletesSettled())) {
			while (wIdx < liveEvents.length && !writesSettled()) {
				const ev = liveEvents[wIdx++];
				if (inRoot(root, ev.file, platform)) {
					if (inRootWriteChange || !affectsPackage(root, ev.file, rootAllowed, platform)) { continue; }
					const changed = ev.confirmedPostStart
						? true
						: rootSnapshot && isCoveredBySnapshot(rootSnapshot, ev.file)
							? await reconcileEventAgainstSnapshot(rootSnapshot, ev)
							: changedWithoutCoverage(rootSnapshot, start.saveBoundary, ev, start.started, start.clockDev, start.clocksByDev);
					if (changed) { inRootWriteChange = ev; }
				} else if (external && !outsideWriteChange) {
					const changed = ev.confirmedPostStart
						? true
						: fullSnapshot && isCoveredBySnapshot(fullSnapshot, ev.file)
							? await reconcileEventAgainstSnapshot(fullSnapshot, ev)
							: changedWithoutCoverage(fullSnapshot, start.saveBoundary, ev, start.started, start.clockDev, start.clocksByDev);
					if (changed) { outsideWriteChange = ev; }
				}
			}
			while (dIdx < liveDeletes.length && !deletesSettled()) {
				const delEv = liveDeletes[dIdx++];
				if (inRoot(root, delEv.file, platform)) {
					if (inRootDeleteChange || (!delEv.affectedRoots.has(rootKey) && !affectsPackage(root, delEv.file, rootAllowed, platform))) {
						continue;
					}
					if (await reconcileDeleteAgainstSnapshot(start.saveBoundary, rootSnapshot, delEv.file, start.started, start.clockDev, start.clocksByDev)) {
						inRootDeleteChange = delEv.file;
					}
				} else if (external && !outsideDeleteChange && delEv.relevantOutside) {
					if (await reconcileDeleteAgainstSnapshot(start.saveBoundary, fullSnapshot, delEv.file, start.started, start.clockDev, start.clocksByDev)) {
						outsideDeleteChange = delEv.file;
					}
				}
			}
		}
		const fallbackUncoveredRoot = !start.writeEvents;
		const fallbackUncoveredOutside = external && !start.writeEvents;
		const rootVolWritten = Boolean(state && state.writtenCrossDev);
		const outsideVolWritten = Boolean(state && state.writtenOutsideCrossDev);
		const nonDeleteRootChanged = !start.deleteEvents ? Boolean(state && state.changed > start.epoch) : Boolean(state && state.nonDeleteChanged > start.epoch);
		const nonDeleteOutsideChanged = external && (!start.deleteEvents ? Boolean(state && state.outside > start.epoch) : Boolean(state && state.nonDeleteOutside > start.epoch));
		const removedAt = removed.get(root) ?? 0;
		const dropReason = !state ? 'missing-root'
			: start.evicted ? 'in-flight-evicted'
				: start.overflowedRoots?.has(rootKey) ? 'in-root-write-overflow'
					: start.overflowedDeleteRoots?.has(rootKey) ? 'in-root-delete-overflow'
						: nonDeleteRootChanged ? `changed(${state.nonDeleteChanged}>${start.epoch} by ${state.nonDeleteChangedBy ?? state.changedBy ?? '?'})`
							: inRootDeleteChange ? `changed(delete:${inRootDeleteChange})`
								: removedAt > start.epoch ? `removed(${removedAt}>${start.epoch})`
									: inRootWriteChange ? `write-in-root(${inRootWriteChange.file} ${inRootWriteChange.detail})`
										: fallbackUncoveredRoot && (state.written > start.started || rootVolWritten) ? `written(${state.written}>${start.started} by ${state.writtenBy ?? '?'})`
											: (external && start.outsideWriteOverflow) ? 'outside-write-overflow'
												: (external && start.outsideDeleteOverflow) ? 'outside-delete-overflow'
													: nonDeleteOutsideChanged ? `outside(${state.nonDeleteOutside}>${start.epoch} by ${state.nonDeleteOutsideBy ?? state.outsideBy ?? '?'})`
														: outsideDeleteChange ? `outside(delete:${outsideDeleteChange})`
															: outsideWriteChange ? `write-outside(${outsideWriteChange.file} ${outsideWriteChange.detail})`
																: fallbackUncoveredOutside && (state.writtenOutside > start.started || outsideVolWritten) ? `writtenOutside(${state.writtenOutside}>${start.started} by ${state.writtenOutsideBy ?? '?'})`
																	: undefined;
		if (!state || dropReason) {
			recordTrace(`drop root=${root} files=${grouped.size} external=${external} epoch=${start.epoch} started=${start.started} reason=${dropReason}`);
			return;
		}
		clear(root, state);
		state.shown = start.started;
		state.shownClockDev = start.clockDev;
		state.shownClocksByDev = start.clocksByDev ? new Map(start.clocksByDev) : undefined;
		// Deduplicate the full compiler result once, right before publishing, so LSP withdrawals during the await above are shown.
		for (const [file, entries] of grouped) {
			const uri = vscode.Uri.file(file);
			const server = vscode.languages.getDiagnostics(uri).filter(item => item.source === 'tsuzuri').map(position);
			const added = entries.filter(entry => !reportedByServer(position(entry), server));
			if (!added.length) { continue; }
			diagnostics.set(uri, added);
			state.uris.push(uri);
		}
		state.external = state.uris.length > 0 && external;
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
			const controller = new AbortController();
			const cancellation = token.onCancellationRequested(() => controller.abort());
			let activeRun: RunStart | undefined;
			try {
				if (token.isCancellationRequested) { return undefined; }
				const mark = markStart([root], controller.signal);
				activeRun = mark;
				const start = await prepare([root], mark, controller.signal);
				activeRun = start;
				if (token.isCancellationRequested || controller.signal.aborted) { return undefined; }
				output.show(true);
				const result = await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: 'Tsuzuri: Building for Debug', cancellable: true },
					async (_progress, progressToken) => {
						const cancel = progressToken.onCancellationRequested(() => controller.abort());
						try {
							// PB26: on macOS the build leaves its DWARF in the objects of the build cache, so no dsymutil runs.
							const debugMap = (await compilerDebugMap(context, root)).build ? ['--debug-map'] : [];
							return await runCompiler(context, root, [...commandArguments('debug', root), ...debugMap, '--json'], {
								signal: controller.signal, onOutput: text => output.append(text),
							});
						} finally { cancel.dispose(); }
					});
				await publishDiagnostics(root, result.stderr, start);
				if (result.code !== 0) { throw new Error('Tsuzuri debug build failed. See Problems and Tsuzuri Output.'); }
				if (controller.signal.aborted) { return undefined; }
			} finally {
				endRun(activeRun);
				cancellation.dispose();
			}
			const program = outputPath(root, 'debug');
			const resolved: vscode.DebugConfiguration = {
				...configuration, ...lldbLaunch(program, formatters(context), await exists(`${program}.dwarf`), configuration), cwd: root,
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
	const ready = async () => {
		while (pendingScans.size || pendingWatcherTasks.size) {
			await Promise.all([...pendingScans, ...pendingWatcherTasks]);
		}
	};
	const processedCount = (targetPath: string) => processedWrites.get(memberKey(targetPath)) ?? 0;
	const lastProcessedSize = (targetPath: string) => lastProcessedSizes.get(memberKey(targetPath));
	const pruneRoots = async (staleRoots: readonly string[], activeTestingRoots?: ReadonlySet<string>): Promise<void> => {
		const staleKeys = new Set<string>(staleRoots.map(r => memberKey(paths.normalize(r))));
		const keptKeys = new Set<string>();
		if (activeTestingRoots) {
			for (const r of activeTestingRoots) { keptKeys.add(memberKey(paths.normalize(r))); }
		}
		for (const folder of vscode.workspace.workspaceFolders ?? []) {
			keptKeys.add(memberKey(paths.normalize(folder.uri.fsPath)));
		}
		for (const document of vscode.workspace.textDocuments ?? []) {
			if (document.languageId === 'tsuzuri' && document.uri.scheme === 'file') {
				const found = await projectRootFor(document.uri).catch(() => undefined);
				if (found && await documentHasProject(document.uri, found, document).catch(() => false)) {
					keptKeys.add(memberKey(paths.normalize(found.root)));
				}
			}
		}
		const isStillValidDebugRoot = async (rawRoot: string, rk: string): Promise<boolean> => {
			if (staleKeys.has(rk)) { return false; }
			if (keptKeys.has(rk)) { return true; }
			if (env.listFiles) {
				const res = await Promise.resolve(env.listFiles(rawRoot)).catch(() => []);
				const files = Array.isArray(res) ? res : res.files;
				return files.some(f => projectFile(f));
			}
			const stillValid = await directoryExists(rawRoot).catch(() => false)
				&& await projectRoots.hasSources(rawRoot).catch(() => false)
				&& memberKey((await directoryRoot(rawRoot).catch(() => ({ root: '' }))).root) === rk;
			if (stillValid) { keptKeys.add(rk); }
			return stillValid;
		};
		let removedAny = false;
		for (const [root, state] of [...roots]) {
			const rk = memberKey(root);
			if (staleKeys.has(rk) || !await isStillValidDebugRoot(root, rk)) {
				removed.set(root, ++changes);
				clear(root, state, `prune-retired-root epoch=${changes}`);
				state.watcher.dispose();
				roots.delete(root);
				allowedByRoot.delete(rk);
				knownMembersByRoot.delete(rk);
				removedAny = true;
			}
		}
		for (const [rk, rawRoot] of [...trackedSeedRoots]) {
			if (staleKeys.has(rk) || !await isStillValidDebugRoot(rawRoot, rk)) {
				trackedSeedRoots.delete(rk);
				removedAny = true;
			}
		}
		if (removedAny) {
			await trackScan(refreshAllowedPackages([], false));
		}
	};
	const holdDeletes = (predicate: (fsPath: string) => boolean) => {
		heldDeletesPredicate = predicate;
		return async () => {
			heldDeletesPredicate = undefined;
			const batch = heldDeleteUris.splice(0, heldDeleteUris.length);
			for (const u of batch) { deleted(u); }
			await ready();
		};
	};
	const holdWrites = (predicate: (fsPath: string) => boolean) => {
		heldWritesPredicate = predicate;
		return async () => {
			heldWritesPredicate = undefined;
			const batch = heldWriteCallbacks.splice(0, heldWriteCallbacks.length);
			for (const cb of batch) { cb(); }
			await ready();
		};
	};
	return { markStart, prepare, begin, endRun, pruneRoots, track, publishDiagnostics, ensureDebugger, trace, ready, processedCount, lastProcessedSize, holdDeletes, holdWrites };
}
