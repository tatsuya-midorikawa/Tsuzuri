import { createHash } from 'node:crypto';
import { closeSync, constants as fsConstants, fstatSync, mkdtempSync, openSync, rmSync, statSync, unlinkSync, writeSync } from 'node:fs';
import { lstat, open as fsOpen, readdir, readFile, realpath, stat } from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { Action, affectsPackage, affectsRoot, commandArguments, defaultNamespace, directoryExists, exists, filePresent, inRoot, isMissingError, isNamespace, jsonLines, lldbLaunch, outputPath, parseManifestDependencies, plainPath, projectFile, ProjectRoot, ProjectRoots, reportedByServer, rootSpelling, sourceFiles, sourcePosition, stampedFileTime, supportsDebug } from './core';
import { runCompiler, toolchain } from './toolchain';

const clockProbeByte = Buffer.of(0);
const ignoredScanDirs = new Set(['.git', '.tsuzuri', '.vscode-test']);
const maxManifestBytes = 1024 * 1024;
const maxFingerprintBytes = 16 * 1024 * 1024;
const maxPrepareFingerprintBytes = 64 * 1024 * 1024;

/** Overrides for unit tests of `registerWorkflow`. */
export interface WorkflowEnvironment {
	platform?: string;
	now?: () => number;
	statFile?: (file: string) => Promise<{ mtimeMs: number; ctimeMs: number; size?: number; dev?: number; ino?: number; isSymbolicLink?: () => boolean; isFile?: () => boolean; isDirectory?: () => boolean }>;
	lstatFile?: (file: string) => Promise<{ mtimeMs: number; ctimeMs: number; size?: number; isSymbolicLink: () => boolean; isFile: () => boolean; isDirectory: () => boolean }>;
	fileVersion?: (file: string) => string | undefined | Promise<string | undefined>;
	readManifest?: (manifestFile: string) => string | undefined | Promise<string | undefined>;
	readDirectory?: (directory: string) => Promise<{ name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }[]>;
	listFiles?: (directory: string) => string[] | { files: string[]; nonRegularFiles?: string[]; complete?: boolean; scannedDirs?: string[]; childDirs?: Record<string, string[]>; skippedDirs?: string[] } | Promise<string[] | { files: string[]; nonRegularFiles?: string[]; complete?: boolean; scannedDirs?: string[]; childDirs?: Record<string, string[]>; skippedDirs?: string[] }>;
	trace?: boolean;
}

export interface RunSnapshot {
	files: Set<string>;
	unhashedFiles: Set<string>;
	presentOtherEntries: Set<string>;
	rawFiles: Map<string, string>;
	nonRegularFiles: Map<string, string>;
	scannedDirs: Set<string>;
	dirScannedAtSeq: Map<string, number>;
	childDirs: Map<string, Set<string>>;
	probedChildDirs: Map<string, Set<string>>;
	skippedDirs: Set<string>;
	timesAtStart: Map<string, number>;
	sizesAtStart: Map<string, number>;
	entryKindsAtStart: Map<string, 'regular' | 'nonRegular'>;
	versionsAtStart: Map<string, string>;
	capturedAtSeq: Map<string, number>;
	capturedEndSeq: Map<string, number>;
}

export interface WriteEventRecord {
	file: string;
	time: number;
	size?: number;
	entryKind?: 'regular' | 'nonRegular';
	kind: 'create' | 'change';
	version?: string;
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
	const lstatFile = env.lstatFile ?? (env.statFile ? undefined : lstat);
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
	interface DigestCacheEntry {
		dev: number;
		ino: number;
		mtimeMs: number;
		ctimeMs: number;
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
	const fileDigestCache = new Map<string, DigestCacheEntry>();
	const dirListingCache = new Map<string, DirCacheEntry>();
	const putFileDigestCache = (key: string, entry: DigestCacheEntry) => {
		fileDigestCache.delete(key);
		if (fileDigestCache.size >= 8192) {
			const oldest = fileDigestCache.keys().next().value;
			if (oldest !== undefined) { fileDigestCache.delete(oldest); }
		}
		fileDigestCache.set(key, entry);
	};
	type ObservedFileOutcome =
		| { kind: 'ok'; info: { mtimeMs: number; ctimeMs: number; size?: number }; version?: string; unhashedByBudget?: boolean; bytesHashed: number; seq: number; endSeq: number }
		| { kind: 'nonRegular'; info: { mtimeMs: number; ctimeMs: number }; seq: number; endSeq: number }
		| { kind: 'missing' }
		| { kind: 'unstable' }
		| { kind: 'error'; error: unknown };
	/**
	 * Captures `(mtimeMs, ctimeMs, size)` and (when `shouldHash` allows) SHA-256 content version from the SAME file version
	 * on disk, revalidating against the path afterwards so concurrent saves never pair an older timestamp with newer bytes,
	 * and honoring an optional total cold-read byte budget (`hashBudget`) so `prepare` cannot read unbounded workspace data.
	 */
	const observeFileAtomically = async (
		file: string,
		safeClockFloor?: number,
		shouldHash?: (info: { mtimeMs: number; ctimeMs: number; size?: number }, seq: number) => boolean,
		hashBudget?: { bytesUsed: number; maxBytes: number },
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
					return { kind: 'nonRegular', info, seq: attemptSeq, endSeq: ++observationSeq };
				}
				const rawStat = info as { mtimeMs: number; ctimeMs: number; size?: number; dev?: number; ino?: number };
				if (shouldHash && !shouldHash(rawStat, attemptSeq)) {
					fileDigestCache.delete(key);
					return { kind: 'ok', info: rawStat, version: undefined, bytesHashed: 0, seq: attemptSeq, endSeq: ++observationSeq };
				}
				const stampedTime = stampedFileTime(rawStat, platform);
				const cacheEligible = safeClockFloor !== undefined && stampedTime < safeClockFloor;
				if (cacheEligible && rawStat.dev !== undefined && rawStat.ino !== undefined && rawStat.ino > 0 && typeof rawStat.size === 'number') {
					const cached = fileDigestCache.get(key);
					if (cached && cached.dev === rawStat.dev && cached.ino === rawStat.ino && cached.mtimeMs === rawStat.mtimeMs && cached.ctimeMs === rawStat.ctimeMs && cached.size === rawStat.size) {
						return { kind: 'ok', info: rawStat, version: cached.version, bytesHashed: 0, seq: attemptSeq, endSeq: ++observationSeq };
					}
				}
				const estBytes = typeof rawStat.size === 'number' ? rawStat.size : 0;
				const skipByCapOrBudget = estBytes > maxFingerprintBytes || Boolean(hashBudget && hashBudget.bytesUsed + estBytes > hashBudget.maxBytes);
				let version: string | undefined;
				let bytesReadTotal = 0;
				let skippedByBudget = skipByCapOrBudget;
				if (!skipByCapOrBudget) {
					if (env.fileVersion) {
						try {
							version = await env.fileVersion(file);
							bytesReadTotal = estBytes;
						} catch (err) {
							return isMissingError(err) ? { kind: 'missing' } : { kind: 'error', error: err };
						}
					} else {
						let handle;
						let replacedWithNonFile = false;
						try {
							handle = await fsOpen(file, 'r');
							const openedMeta = await handle.stat();
							if (!openedMeta.isFile()) {
								replacedWithNonFile = true;
							} else if (openedMeta.size > maxFingerprintBytes || (hashBudget && hashBudget.bytesUsed + openedMeta.size > hashBudget.maxBytes)) {
								skippedByBudget = true;
							} else {
								const hash = createHash('sha256');
								const buf = Buffer.allocUnsafe(65536);
								let total = 0;
								for (;;) {
									const { bytesRead } = await handle.read(buf, 0, buf.length, null);
									if (bytesRead <= 0) { break; }
									total += bytesRead;
									if (total > maxFingerprintBytes || (hashBudget && hashBudget.bytesUsed + total > hashBudget.maxBytes)) {
										skippedByBudget = true;
										break;
									}
									hash.update(buf.subarray(0, bytesRead));
								}
								if (!skippedByBudget) {
									bytesReadTotal = total;
									version = `${total}:${hash.digest('hex')}`;
								}
							}
						} catch {
							version = undefined;
							bytesReadTotal = 0;
						} finally {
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
					if (!skippedByBudget && hashBudget) { hashBudget.bytesUsed += bytesReadTotal; }
					if (!skippedByBudget && safeClockFloor !== undefined && stampedTime < safeClockFloor && rawStat.dev !== undefined && rawStat.ino !== undefined && rawStat.ino > 0 && typeof rawStat.size === 'number') {
						putFileDigestCache(key, { dev: rawStat.dev, ino: rawStat.ino, mtimeMs: rawStat.mtimeMs, ctimeMs: rawStat.ctimeMs, size: rawStat.size, version });
					} else {
						fileDigestCache.delete(key);
					}
					return { kind: 'ok', info: rawStat, version, unhashedByBudget: skippedByBudget, bytesHashed: bytesReadTotal, seq: attemptSeq, endSeq: ++observationSeq };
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
				return { kind: 'nonRegular', info: pathMeta, seq: attemptSeq, endSeq: ++observationSeq };
			}
			if (shouldHash && !shouldHash(pathMeta, attemptSeq)) {
				fileDigestCache.delete(key);
				return { kind: 'ok', info: pathMeta, version: undefined, bytesHashed: 0, seq: attemptSeq, endSeq: ++observationSeq };
			}
			const pathTime = stampedFileTime(pathMeta, platform);
			if (safeClockFloor !== undefined && pathTime < safeClockFloor && pathMeta.ino > 0) {
				const cached = fileDigestCache.get(key);
				if (cached && cached.dev === pathMeta.dev && cached.ino === pathMeta.ino && cached.mtimeMs === pathMeta.mtimeMs && cached.ctimeMs === pathMeta.ctimeMs && cached.size === pathMeta.size) {
					return { kind: 'ok', info: pathMeta, version: cached.version, bytesHashed: 0, seq: attemptSeq, endSeq: ++observationSeq };
				}
			}
			if (pathMeta.size > maxFingerprintBytes || (hashBudget && hashBudget.bytesUsed + pathMeta.size > hashBudget.maxBytes)) {
				let afterMeta;
				try { afterMeta = await lstat(file); } catch (err) {
					return isMissingError(err) ? { kind: 'missing' } : { kind: 'error', error: err };
				}
				if (!afterMeta.isSymbolicLink() && afterMeta.isFile() && afterMeta.dev === pathMeta.dev && afterMeta.ino === pathMeta.ino && afterMeta.mtimeMs === pathMeta.mtimeMs && afterMeta.ctimeMs === pathMeta.ctimeMs && afterMeta.size === pathMeta.size) {
					fileDigestCache.delete(key);
					return { kind: 'ok', info: pathMeta, version: undefined, unhashedByBudget: true, bytesHashed: 0, seq: attemptSeq, endSeq: ++observationSeq };
				}
				continue;
			}
			let handle;
			try {
				handle = await fsOpen(file, 'r');
				const openedMeta = await handle.stat();
				if (!openedMeta.isFile() || openedMeta.dev !== pathMeta.dev || openedMeta.ino !== pathMeta.ino) {
					continue;
				}
				let version: string | undefined;
				let total = 0;
				let skippedByBudget = openedMeta.size > maxFingerprintBytes || Boolean(hashBudget && hashBudget.bytesUsed + openedMeta.size > hashBudget.maxBytes);
				if (!skippedByBudget) {
					const hash = createHash('sha256');
					const buf = Buffer.allocUnsafe(65536);
					for (;;) {
						const { bytesRead } = await handle.read(buf, 0, buf.length, null);
						if (bytesRead <= 0) { break; }
						total += bytesRead;
						if (total > maxFingerprintBytes || (hashBudget && hashBudget.bytesUsed + total > hashBudget.maxBytes)) {
							skippedByBudget = true;
							break;
						}
						hash.update(buf.subarray(0, bytesRead));
					}
					if (!skippedByBudget) {
						version = `${total}:${hash.digest('hex')}`;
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
					&& (skippedByBudget || total === openedMeta.size)
				) {
					if (!skippedByBudget && hashBudget) { hashBudget.bytesUsed += total; }
					const openedTime = stampedFileTime(openedMeta, platform);
					if (!skippedByBudget && safeClockFloor !== undefined && openedTime < safeClockFloor && openedMeta.ino > 0) {
						putFileDigestCache(key, {
							dev: openedMeta.dev,
							ino: openedMeta.ino,
							mtimeMs: openedMeta.mtimeMs,
							ctimeMs: openedMeta.ctimeMs,
							size: openedMeta.size,
							version,
						});
					} else {
						fileDigestCache.delete(key);
					}
					return { kind: 'ok', info: openedMeta, version, unhashedByBudget: skippedByBudget, bytesHashed: skippedByBudget ? 0 : total, seq: attemptSeq, endSeq: ++observationSeq };
				}
			} catch (err) {
				if (isMissingError(err)) { return { kind: 'missing' }; }
				return { kind: 'error', error: err };
			} finally {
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
				if (parent === cur) { return undefined; }
				cur = parent;
				spelledCur = paths.dirname(spelledCur);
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
	const refreshAllowedPackages = (seedRoots: readonly string[] = []): Promise<{ allForSeeds: string[]; depsByRoot: Map<string, string[]>; perRootAllowed: Map<string, Set<string>>; rootsWithRemoteDeps: Set<string> }> => {
		for (const root of seedRoots) {
			const normalized = paths.normalize(root);
			trackedSeedRoots.set(memberKey(normalized), normalized);
		}
		const runRefresh = async () => {
			const nextAllowed = new Set<string>();
			const rawByKey = new Map<string, string>();
			const edges = new Map<string, string[]>();
			const pkgHasRemoteDeps = new Set<string>();
			const queue: string[] = [];
			const queued = new Set<string>();
			const enqueueActive = (candidate: string) => {
				const normalized = paths.normalize(candidate);
				const key = memberKey(normalized);
				rawByKey.set(key, normalized);
				nextAllowed.add(key);
				if (!queued.has(key)) {
					queued.add(key);
					queue.push(normalized);
				}
			};
			const recordMissingCandidate = (candidate: string) => {
				const normalized = paths.normalize(candidate);
				const key = memberKey(normalized);
				rawByKey.set(key, normalized);
				nextAllowed.add(key);
			};
			for (const root of roots.keys()) { enqueueActive(root); }
			for (const root of trackedSeedRoots.values()) { enqueueActive(root); }
			for (const root of seedRoots) { enqueueActive(root); }
			for (let i = 0; i < queue.length && i < 1024; i++) {
				const pkg = queue[i];
				const pkgKey = memberKey(pkg);
				const manifestText = await readManifestText(paths.join(pkg, 'Tsuzuri.toml'));
				if (!manifestText) { continue; }
				const parsedDeps = parseManifestDependencies(manifestText);
				if (parsedDeps.hasGitOrRegistry) { pkgHasRemoteDeps.add(pkgKey); }
				const directDeps: string[] = [];
				for (const rel of parsedDeps.paths) {
					const resolved = await resolveDependencyDir(pkg, rel);
					if (!resolved) { continue; }
					if (resolved.exists) {
						enqueueActive(resolved.dir);
					} else {
						recordMissingCandidate(resolved.dir);
					}
					directDeps.push(memberKey(resolved.dir));
				}
				edges.set(pkgKey, directDeps);
			}
			const computeClosure = (startRaw: string): { keys: Set<string>; raws: string[]; hasRemote: boolean } => {
				const startKey = memberKey(startRaw);
				const seen = new Set<string>([startKey]);
				const raws: string[] = [];
				let hasRemote = false;
				const bfs = [startKey];
				for (let j = 0; j < bfs.length; j++) {
					const cur = bfs[j];
					if (pkgHasRemoteDeps.has(cur)) { hasRemote = true; }
					raws.push(rawByKey.get(cur) ?? paths.normalize(startRaw));
					for (const nextKey of edges.get(cur) ?? []) {
						if (!seen.has(nextKey)) { seen.add(nextKey); bfs.push(nextKey); }
					}
				}
				return { keys: seen, raws, hasRemote };
			};
			const nextByRoot = new Map<string, Set<string>>();
			const rootsWithRemoteDeps = new Set<string>();
			for (const root of new Set([...roots.keys(), ...trackedSeedRoots.values(), ...seedRoots])) {
				const closure = computeClosure(root);
				nextByRoot.set(memberKey(root), closure.keys);
				if (closure.hasRemote) { rootsWithRemoteDeps.add(memberKey(root)); }
			}
			allowedPackages.clear();
			for (const key of nextAllowed) { allowedPackages.add(key); }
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
				allForSeeds: [...allSeedKeys].map(k => rawByKey.get(k)!),
				depsByRoot,
				perRootAllowed: new Map([...nextByRoot].map(([k, set]) => [k, new Set(set)])),
				rootsWithRemoteDeps,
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
	const listDirEntries = async (directory: string, allowSymlinkDir = false, safeClockFloor?: number): Promise<{ name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }[]> => {
		if (env.readDirectory) { return env.readDirectory(directory); }
		const dirKey = memberKey(directory);
		let dirMeta;
		try {
			dirMeta = allowSymlinkDir ? await stat(directory) : await lstat(directory);
			if ((!allowSymlinkDir && dirMeta.isSymbolicLink()) || !dirMeta.isDirectory()) {
				throw Object.assign(new Error('not a directory'), { code: 'ENOTDIR' });
			}
			const dirTime = stampedFileTime(dirMeta, platform);
			if (safeClockFloor !== undefined && dirTime < safeClockFloor && dirMeta.ino > 0) {
				const cached = dirListingCache.get(dirKey);
				if (cached && cached.dev === dirMeta.dev && cached.ino === dirMeta.ino && cached.mtimeMs === dirMeta.mtimeMs && cached.ctimeMs === dirMeta.ctimeMs) {
					return cached.entries;
				}
			}
		} catch (err) {
			dirListingCache.delete(dirKey);
			throw err;
		}
		const rawEntries = await readdir(directory, { withFileTypes: true });
		const mapped = rawEntries.map((entry): { name: string; kind: 'file' | 'directory' | 'symlink' | 'other' } => ({
			name: entry.name,
			kind: entry.isSymbolicLink() ? 'symlink' : entry.isDirectory() ? 'directory' : entry.isFile() ? 'file' : 'other',
		}));
		if (safeClockFloor !== undefined) {
			try {
				const afterMeta = allowSymlinkDir ? await stat(directory) : await lstat(directory);
				if (
					(allowSymlinkDir || !afterMeta.isSymbolicLink())
					&& afterMeta.isDirectory()
					&& stampedFileTime(afterMeta, platform) < safeClockFloor
					&& afterMeta.ino > 0
					&& afterMeta.dev === dirMeta.dev
					&& afterMeta.ino === dirMeta.ino
					&& afterMeta.mtimeMs === dirMeta.mtimeMs
					&& afterMeta.ctimeMs === dirMeta.ctimeMs
				) {
					if (dirListingCache.size >= 4096) {
						const oldest = dirListingCache.keys().next().value;
						if (oldest !== undefined) { dirListingCache.delete(oldest); }
					}
					dirListingCache.set(dirKey, { dev: dirMeta.dev, ino: dirMeta.ino, mtimeMs: dirMeta.mtimeMs, ctimeMs: dirMeta.ctimeMs, entries: mapped });
				} else {
					dirListingCache.delete(dirKey);
				}
			} catch { /* ignore */ }
		}
		return mapped;
	};
	const addChildDir = (childDirs: Map<string, Set<string>>, parentKey: string, childKey: string) => {
		let set = childDirs.get(parentKey);
		if (!set) { childDirs.set(parentKey, set = new Set<string>()); }
		set.add(childKey);
	};
	const markSkippedDir = (snap: RunSnapshot, dirKey: string) => {
		if (!snap.scannedDirs.has(dirKey)) { snap.skippedDirs.add(dirKey); }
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
		signal?: AbortSignal;
	}
	interface PathIndexLike {
		overlaps(rawPath: string): boolean;
	}
	const scanBaseInto = async (base: string, snap: RunSnapshot, deletions?: PathIndexLike, budget?: ScanBudget) => {
		if (budget?.signal?.aborted) { return; }
		if (env.listFiles) {
			const raw = await env.listFiles(base);
			const normalized = Array.isArray(raw) ? { files: raw, nonRegularFiles: undefined, complete: true, scannedDirs: undefined, childDirs: undefined, skippedDirs: undefined } : raw;
			const complete = normalized.complete ?? true;
			if (normalized.skippedDirs) {
				for (const d of normalized.skippedDirs) { markSkippedDir(snap, memberKey(d)); }
			}
			if (normalized.childDirs) {
				for (const [parent, children] of Object.entries(normalized.childDirs)) {
					for (const child of children) { addChildDir(snap.childDirs, memberKey(parent), memberKey(child)); }
				}
			}
			const allListed = [...normalized.files, ...(normalized.nonRegularFiles ?? [])];
			const listSeq = ++observationSeq;
			if (normalized.scannedDirs) {
				for (const dir of normalized.scannedDirs) {
					const k = memberKey(dir);
					snap.scannedDirs.add(k);
					snap.probedChildDirs.delete(k);
					snap.dirScannedAtSeq.set(k, listSeq);
					snap.skippedDirs.delete(k);
					if (!snap.childDirs.has(k)) { snap.childDirs.set(k, new Set<string>()); }
				}
			} else if (complete) {
				const baseKey = memberKey(base);
				snap.scannedDirs.add(baseKey);
				snap.probedChildDirs.delete(baseKey);
				snap.dirScannedAtSeq.set(baseKey, listSeq);
				snap.skippedDirs.delete(baseKey);
				if (!snap.childDirs.has(baseKey)) { snap.childDirs.set(baseKey, new Set<string>()); }
				for (const file of allListed) {
					let dir = paths.dirname(file);
					while (inRoot(base, dir, platform)) {
						const dk = memberKey(dir);
						snap.scannedDirs.add(dk);
						snap.probedChildDirs.delete(dk);
						snap.dirScannedAtSeq.set(dk, listSeq);
						snap.skippedDirs.delete(dk);
						if (!snap.childDirs.has(dk)) { snap.childDirs.set(dk, new Set<string>()); }
						if (dk === baseKey || paths.dirname(dir) === dir) { break; }
						const parentDir = paths.dirname(dir);
						addChildDir(snap.childDirs, memberKey(parentDir), dk);
						dir = parentDir;
					}
				}
			}
			for (const d of ignoredScanDirs) { markSkippedDir(snap, memberKey(paths.join(base, d))); }
			markSkippedDir(snap, memberKey(paths.join(base, 'target', 'tz', 'kg')));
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
		// If `base` itself is a declared dependency directory that does not exist yet (`E1032`), record its nearest
		// existing ancestor's child directories in `probedChildDirs` (separate from `scannedDirs`, so `anc`'s own files are
		// not treated as fully scanned and a subsequent workspace scan still traverses `anc`).
		let startBase = base;
		if (!await listDirEntries(base, true, floor).then(() => true, err => !isMissingError(err))) {
			let anc = paths.dirname(base);
			while (anc !== startBase) {
				if (budget?.signal?.aborted) { return; }
				let entries;
				try { entries = await listDirEntries(anc, true, floor); } catch (err) {
					if (isMissingError(err)) { startBase = anc; anc = paths.dirname(anc); continue; }
					return;
				}
				const ancKey = memberKey(anc);
				snap.dirScannedAtSeq.set(ancKey, ++observationSeq);
				if (!snap.probedChildDirs.has(ancKey)) { snap.probedChildDirs.set(ancKey, new Set<string>()); }
				for (const entry of entries) {
					const childKey = memberKey(paths.join(anc, entry.name));
					if (entry.kind === 'directory') { addChildDir(snap.probedChildDirs, ancKey, childKey); }
					else if (entry.kind === 'symlink' || entry.kind === 'other') {
						addChildDir(snap.probedChildDirs, ancKey, childKey);
						markSkippedDir(snap, childKey);
					}
				}
				return;
			}
			return;
		}
		const maxDirs = budget?.maxDirs ?? 8192;
		const maxFiles = budget?.maxFiles ?? 16384;
		let frontier: [string, number][] = [[base, 0]];
		while (frontier.length) {
			if (budget?.signal?.aborted) { return; }
			const remainingDirs = maxDirs - (budget ? budget.dirsVisited : 0);
			if (remainingDirs <= 0 || (budget && budget.filesMatched >= maxFiles)) {
				for (const [unvisited] of frontier) { markSkippedDir(snap, memberKey(unvisited)); }
				return;
			}
			const take = Math.min(frontier.length, 64, remainingDirs);
			const batch = frontier.slice(0, take);
			frontier = frontier.slice(take);
			if (budget) { budget.dirsVisited += batch.length; }
			const nextLevel = await Promise.all(batch.map(async ([directory, depth]) => {
				const dirKey = memberKey(directory);
				if (snap.scannedDirs.has(dirKey)) { return [] as [string, number][]; }
				if (depth >= 32 || (budget && budget.filesMatched >= maxFiles)) {
					markSkippedDir(snap, dirKey);
					return [] as [string, number][];
				}
				let entries;
				try { entries = await listDirEntries(directory, depth === 0, floor); } catch { return [] as [string, number][]; }
				if (depth > 0 && await hasRegularGraphMarker(directory, entries)) {
					markSkippedDir(snap, dirKey);
					return [] as [string, number][];
				}
				let hitFileCap = false;
				const children: [string, number][] = [];
				for (const entry of entries) {
					const child = paths.join(directory, entry.name);
					const childKey = memberKey(child);
					if (entry.kind === 'directory') {
						if (ignoredScanDirs.has(entry.name)) {
							markSkippedDir(snap, childKey);
							continue;
						}
						if (entry.name.startsWith('.') && !([...allowedPackages].some(pkg => inRoot(child, pkg, platform)))) {
							markSkippedDir(snap, childKey);
							continue;
						}
						if (!snap.scannedDirs.has(childKey)) { children.push([child, depth + 1]); }
					} else {
						if (entry.kind === 'symlink' || entry.kind === 'other') {
							markSkippedDir(snap, childKey);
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
							snap.presentOtherEntries.add(childKey);
						}
					}
				}
				if (hitFileCap) {
					markSkippedDir(snap, dirKey);
					return [] as [string, number][];
				}
				snap.scannedDirs.add(dirKey);
				snap.probedChildDirs.delete(dirKey);
				snap.dirScannedAtSeq.set(dirKey, ++observationSeq);
				snap.skippedDirs.delete(dirKey);
				if (!snap.childDirs.has(dirKey)) { snap.childDirs.set(dirKey, new Set<string>()); }
				for (const entry of entries) {
					if (entry.kind === 'directory' || entry.kind === 'symlink' || entry.kind === 'other') {
						addChildDir(snap.childDirs, dirKey, memberKey(paths.join(directory, entry.name)));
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
	}

	const knownMembers = new PathTreeIndex();
	const knownMembersByRoot = new Map<string, PathTreeIndex>();
	const activeDeletedPaths = new PathTreeIndex();
	const deletedAtSeq = new Map<string, number>();
	const createdAtSeq = new Map<string, number>();
	const createdPathsIndex = new PathTreeIndex();
	const recordCreatedSeq = (rawPath: string): number => {
		const norm = paths.normalize(rawPath);
		const key = memberKey(norm);
		const seq = ++observationSeq;
		if (createdAtSeq.size >= 4096) {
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
	const inFlightStamps = new Map<string, { rerunKind?: 'create' | 'change' }>();
	const processedWrites = new Map<string, number>();
	const lastProcessedSizes = new Map<string, number>();
	const activeScanDeletions = new Set<PathTreeIndex>();
	const pendingScans = new Set<Promise<unknown>>();
	const pendingWatcherTasks = new Set<Promise<unknown>>();
	const inFlightRuns = new Map<symbol, WeakRef<RunStart>>();
	const runTokens = new WeakMap<RunStart, symbol>();
	let observationSeq = 0;
	let deletionSeq = 0;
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
	const hasOverlappingDeleteAfter = (rawPath: string, sinceSeq: number): boolean => {
		if (latestDeleteSeqFor(rawPath) > sinceSeq) { return true; }
		const norm = paths.normalize(rawPath);
		const targetKey = memberKey(norm);
		if (!activeDeletedPaths.hasUnder(norm)) { return false; }
		const stack = [targetKey];
		while (stack.length) {
			const k = stack.pop()!;
			if ((deletedAtSeq.get(k) ?? 0) > sinceSeq) { return true; }
			const kids = activeDeletedPaths.childrenByDir.get(k);
			if (kids) {
				for (const child of kids) { stack.push(child); }
			}
		}
		return false;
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
	const confirmRecreatedIfTombstoned = (rawPath: string) => {
		const startSeq = recordCreatedSeq(rawPath);
		if (!activeDeletedPaths.overlaps(rawPath)) { return; }
		void trackWatcher((async () => {
			const existsRoot = await (lstatFile ? lstatFile(rawPath) : statFile(rawPath)).then(() => true, () => false);
			if (!existsRoot) { return; }
			if (latestDeleteSeqFor(rawPath) <= startSeq) {
				clearActiveDeletedExactAndAncestors(rawPath);
			}
			const norm = paths.normalize(rawPath);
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
					clearActiveDeletedExactAndAncestors(descRaw);
				}
			}));
		})());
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
		presentOtherEntries: new Set<string>(seed?.presentOtherEntries),
		rawFiles: new Map<string, string>(seed?.rawFiles),
		nonRegularFiles: new Map<string, string>(seed?.nonRegularFiles),
		scannedDirs: new Set<string>(seed?.scannedDirs),
		dirScannedAtSeq: new Map<string, number>(seed?.dirScannedAtSeq),
		childDirs: new Map<string, Set<string>>([...(seed?.childDirs ?? [])].map(([k, v]) => [k, new Set<string>(v)])),
		probedChildDirs: new Map<string, Set<string>>([...(seed?.probedChildDirs ?? [])].map(([k, v]) => [k, new Set<string>(v)])),
		skippedDirs: new Set<string>(seed?.skippedDirs),
		timesAtStart: new Map<string, number>(seed?.timesAtStart),
		sizesAtStart: new Map<string, number>(seed?.sizesAtStart),
		entryKindsAtStart: new Map<string, 'regular' | 'nonRegular'>(seed?.entryKindsAtStart),
		versionsAtStart: new Map<string, string>(seed?.versionsAtStart),
		capturedAtSeq: new Map<string, number>(seed?.capturedAtSeq),
		capturedEndSeq: new Map<string, number>(seed?.capturedEndSeq),
	});
	const recordSnapshotStamps = async (snap: RunSnapshot, signal?: AbortSignal, hashBudget?: { bytesUsed: number; maxBytes: number }) => {
		const safeClockFloor = clockNow();
		const nonRegularEntries = [...snap.nonRegularFiles.entries()];
		for (let i = 0; i < nonRegularEntries.length; i += 8) {
			if (signal?.aborted) { return; }
			const slice = nonRegularEntries.slice(i, i + 8);
			await Promise.all(slice.map(async ([key, rawPath]) => {
				if (snap.timesAtStart.has(key) || signal?.aborted) { return; }
				const seq = ++observationSeq;
				const delAt = deletionSeq;
				const meta = await (lstatFile ? lstatFile(rawPath) : statFile(rawPath)).catch(() => undefined);
				if (!meta) { return; }
				const endSeq = ++observationSeq;
				if (deletionSeq === delAt) { clearActiveDeletedForExisting(rawPath); }
				snap.capturedAtSeq.set(key, seq);
				snap.capturedEndSeq.set(key, endSeq);
				snap.timesAtStart.set(key, stampedFileTime(meta, platform));
				snap.entryKindsAtStart.set(key, 'nonRegular');
			}));
		}
		const entries = [...snap.rawFiles.entries()];
		// Bound concurrency to 8 and total cold-read bytes via `hashBudget` while reusing `fileDigestCache` for files
		// strictly older than `safeClockFloor`; files whose content hash was skipped by budget keep their metadata baseline
		// and are recorded in `unhashedFiles` so same-tick/same-size ties are treated conservatively as changed.
		for (let i = 0; i < entries.length; i += 8) {
			if (signal?.aborted) { return; }
			const slice = entries.slice(i, i + 8);
			await Promise.all(slice.map(async ([key, rawPath]) => {
				if (snap.timesAtStart.has(key) || signal?.aborted) { return; }
				const delAt = deletionSeq;
				const outcome = await observeFileAtomically(rawPath, safeClockFloor, undefined, hashBudget);
				if (outcome.kind !== 'ok' && outcome.kind !== 'nonRegular') { return; }
				if (deletionSeq === delAt) { clearActiveDeletedForExisting(rawPath); }
				snap.capturedAtSeq.set(key, outcome.seq);
				snap.capturedEndSeq.set(key, outcome.endSeq);
				snap.timesAtStart.set(key, stampedFileTime(outcome.info, platform));
				snap.entryKindsAtStart.set(key, outcome.kind === 'ok' ? 'regular' : 'nonRegular');
				if (outcome.kind === 'ok') {
					if (typeof outcome.info.size === 'number') { snap.sizesAtStart.set(key, outcome.info.size); }
					if (outcome.unhashedByBudget) { snap.unhashedFiles.add(key); }
					else if (outcome.version !== undefined) { snap.versionsAtStart.set(key, outcome.version); }
				}
			}));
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
				const budget: ScanBudget = {
					dirsVisited: 0,
					maxDirs: limits?.maxDirs ?? 8192,
					filesMatched: 0,
					maxFiles: limits?.maxFiles ?? 16384,
					safeClockFloor: clockNow(),
					signal,
				};
				for (const base of uniqueBases) {
					if (signal?.aborted) { break; }
					await scanBaseInto(base, snap, deletionsDuringScan, budget);
				}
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
			if (prevChildKey !== undefined) {
				const probed = snapshot.probedChildDirs.get(curKey);
				if (probed !== undefined && !probed.has(prevChildKey)) { return true; }
			}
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
	 * Returns the sequence number of the directory read that proved `targetPath` was already absent when `snapshot` was
	 * captured, or `undefined` when `snapshot` cannot prove `targetPath` was absent.
	 */
	const provenAbsentAtSeq = (snapshot: RunSnapshot | undefined, targetPath: string): number | undefined => {
		if (!snapshot) { return undefined; }
		const normalized = paths.normalize(targetPath);
		const targetKey = memberKey(normalized);
		if (env.listFiles && !projectFile(normalized)) { return undefined; }
		if (
			snapshot.files.has(targetKey)
			|| snapshot.presentOtherEntries.has(targetKey)
			|| snapshot.scannedDirs.has(targetKey)
			|| snapshot.skippedDirs.has(targetKey)
			|| snapshot.probedChildDirs.has(targetKey)
		) {
			return undefined;
		}
		let current = paths.dirname(normalized);
		let prevChildKey = targetKey;
		const postCreateSeq = latestCreateOverlapSeq(normalized);
		const validAbsentSeq = (seq: number | undefined) => seq !== undefined && postCreateSeq <= seq ? seq : undefined;
		for (;;) {
			const curKey = memberKey(current);
			if (prevChildKey !== targetKey) {
				const probed = snapshot.probedChildDirs.get(curKey);
				if (probed !== undefined && !probed.has(prevChildKey)) {
					return validAbsentSeq(snapshot.dirScannedAtSeq.get(curKey));
				}
			}
			if (snapshot.skippedDirs.has(curKey)) { return undefined; }
			if (snapshot.scannedDirs.has(curKey)) {
				const children = snapshot.childDirs.get(curKey);
				if (prevChildKey === targetKey) {
					return children !== undefined && !children.has(targetKey) && !snapshot.files.has(targetKey) && !snapshot.presentOtherEntries.has(targetKey)
						? validAbsentSeq(snapshot.dirScannedAtSeq.get(curKey))
						: undefined;
				}
				return children !== undefined && !children.has(prevChildKey)
					? validAbsentSeq(snapshot.dirScannedAtSeq.get(curKey))
					: undefined;
			}
			const parent = paths.dirname(current);
			if (parent === current) { return undefined; }
			prevChildKey = curKey;
			current = parent;
		}
	};
	const isProvenAbsentFromSnapshot = (snapshot: RunSnapshot | undefined, targetPath: string): boolean =>
		provenAbsentAtSeq(snapshot, targetPath) !== undefined;
	/**
	 * Evaluates whether `event` represents a change relative to `snap` on the file's own volume:
	 * - file known to be absent from `snap` (whether reported as `create` or `change`) -> changed;
	 * - observed entry kind (`regular` vs `nonRegular` symlink), timestamp, or byte size differs from `snap` -> changed;
	 * - timestamp matches `snap.timesAtStart` -> changed iff content `version` differs from `snap.versionsAtStart` (or if
	 *   hashing was skipped by budget and `event.time >= fallbackStart`).
	 */
	const changedAgainstSnapshot = (snap: RunSnapshot, event: WriteEventRecord, fallbackStart?: number): boolean => {
		const key = memberKey(event.file);
		if (isNewlyCreatedAfterSnapshot(snap, event.file)) { return true; }
		const prevTime = snap.timesAtStart.get(key);
		if (prevTime === undefined) { return false; }
		const prevKind = snap.entryKindsAtStart.get(key);
		if (prevKind !== undefined && event.entryKind !== undefined && prevKind !== event.entryKind) { return true; }
		if (event.time !== prevTime) { return true; }
		const prevSize = snap.sizesAtStart.get(key);
		if (prevSize !== undefined && event.size !== undefined && event.size !== prevSize) { return true; }
		if (snap.unhashedFiles.has(key)) {
			return fallbackStart !== undefined ? event.time > fallbackStart : false;
		}
		if (event.version !== undefined) {
			const baseVer = snap.versionsAtStart.get(key);
			if (baseVer !== undefined && baseVer !== event.version) { return true; }
		}
		return false;
	};
	/**
	 * Reconciles `event` against `snap` using `[completedSeq, endSeq]` vs `[capturedAtSeq, capturedEndSeq]`:
	 * - if `event` finished reading strictly before `snap` started reading the file, it is superseded -> `false`;
	 * - if the read intervals overlapped and `event` appears to differ from `snap`, re-reads the current settled file once
	 *   so an older watcher read finishing late after `prepare` never falsely invalidates diagnostics.
	 */
	const reconcileEventAgainstSnapshot = async (snap: RunSnapshot, event: WriteEventRecord, fallbackStart?: number): Promise<boolean> => {
		const key = memberKey(event.file);
		const snapStart = snap.capturedAtSeq.get(key);
		if (snapStart !== undefined && event.endSeq < snapStart) { return false; }
		if (!changedAgainstSnapshot(snap, event, fallbackStart)) { return false; }
		const snapEnd = snap.capturedEndSeq.get(key) ?? snapStart;
		if (snapEnd !== undefined && event.completedSeq <= snapEnd) {
			const settled = await observeFileAtomically(event.file);
			if (settled.kind === 'missing' || settled.kind === 'unstable' || settled.kind === 'error') { return true; }
			if (snap.nonRegularFiles.has(key) !== (settled.kind === 'nonRegular')) { return true; }
			const settledTime = stampedFileTime(settled.info, platform);
			const settledEv: WriteEventRecord = {
				file: event.file,
				time: settledTime,
				size: settled.kind === 'ok' ? settled.info.size : undefined,
				entryKind: settled.kind === 'ok' ? 'regular' : 'nonRegular',
				kind: event.kind,
				version: settled.kind === 'ok' ? settled.version : undefined,
				completedSeq: settled.seq,
				endSeq: settled.endSeq,
				detail: event.detail,
			};
			return changedAgainstSnapshot(snap, settledEv, fallbackStart);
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
	function deleted(uri: vscode.Uri) {
		const file = uri.fsPath;
		const normFile = paths.normalize(file);
		const deletedKey = memberKey(normFile);
		const lastDel = deletedAtSeq.get(deletedKey) ?? 0;
		const sawRecreateAfterDelete = (createdAtSeq.get(deletedKey) ?? 0) > lastDel;
		if (!sawRecreateAfterDelete && activeDeletedPaths.hasExact(deletedKey)) { return; }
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
		for (const [root, state] of roots) {
			if (inRoot(root, normFile, platform)) {
				const hadKnownForRoot = knownMembersByRoot.get(memberKey(root))?.hasUnder(normFile) ?? false;
				if (hadKnownForRoot || affectsPackage(root, normFile, isAllowedForRoot(root), platform)) {
					matchingInRoots.push(memberKey(root));
					if (state.shownSnapshot && isProvenAbsentFromSnapshot(state.shownSnapshot, normFile)) {
						continue;
					}
					state.changed = ++changes;
					state.changedBy = `delete:${file}`;
					clear(root, state, `delete-in-root file=${file} epoch=${state.changed}`);
				}
			} else if (relevantOutside) {
				if (state.external && state.shownSnapshot && isProvenAbsentFromSnapshot(state.shownSnapshot, normFile)) {
					continue;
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
		for (const rootIdx of knownMembersByRoot.values()) { rootIdx.removeUnder(normFile); }
		if (paths.basename(normFile).toLowerCase() === 'tsuzuri.toml') {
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
				written: -Infinity, writtenOutside: -Infinity,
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
				if (kind === 'create') {
					dirListingCache.delete(memberKey(paths.dirname(uri.fsPath)));
					confirmRecreatedIfTombstoned(uri.fsPath);
				}
				if (!projectFile(uri.fsPath)) { return; }
				const check = async () => {
					if (paths.basename(uri.fsPath).toLowerCase() === 'tsuzuri.toml') { await scheduleBackgroundRefresh(); }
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
		if (kind === 'create') { dirListingCache.delete(memberKey(paths.dirname(file))); }
		addKnownMember(key, file);
		const event: WriteEventRecord = { file, time, size, entryKind, kind, version, completedSeq: seq, endSeq: finishSeq, detail };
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
			if (pushEvent) { run.writeEvents.push(event); }
		}
		for (const [root, state] of roots) {
			if (inRoot(root, file, platform)) {
				if (!affectsPackage(root, file, isAllowedForRoot(root), platform)) { continue; }
				if (state.shownSnapshot && isCoveredBySnapshot(state.shownSnapshot, file)) {
					const snapAtCheck = state.shownSnapshot;
					const shownAtCheck = state.shown;
					void trackWatcher(reconcileEventAgainstSnapshot(snapAtCheck, event, shownAtCheck).then(changed => {
						if (changed && roots.get(root) === state && state.shownSnapshot === snapAtCheck && state.shown === shownAtCheck) {
							clear(root, state, `snapshot-write-in-root file=${file} time=${time} (${detail})`);
						}
					}));
					continue;
				}
				if (time >= state.written) { state.written = time; state.writtenBy = `${file} (${detail})`; }
				if (time > state.shown) { clear(root, state, `write-in-root file=${file} time=${time} (${detail}) shown=${state.shown}`); }
			} else {
				if (state.external && state.shownSnapshot && isCoveredBySnapshot(state.shownSnapshot, file)) {
					const snapAtCheck = state.shownSnapshot;
					const shownAtCheck = state.shown;
					void trackWatcher(reconcileEventAgainstSnapshot(snapAtCheck, event, shownAtCheck).then(changed => {
						if (changed && roots.get(root) === state && state.shownSnapshot === snapAtCheck && state.shown === shownAtCheck) {
							clear(root, state, `snapshot-write-outside file=${file} time=${time} (${detail})`);
						}
					}));
					continue;
				}
				if (time >= state.writtenOutside) { state.writtenOutside = time; state.writtenOutsideBy = `${file} (${detail})`; }
				if (state.external && ((platform === 'win32' && kind === 'create') || time > state.shown)) {
					clear(root, state, `write-outside file=${file} time=${time} (${detail}) shown=${state.shown}`);
				}
			}
		}
		if (processedWrites.size >= 4096) {
			const oldest = processedWrites.keys().next().value;
			if (oldest !== undefined) {
				processedWrites.delete(oldest);
				lastProcessedSizes.delete(oldest);
			}
		}
		processedWrites.set(key, (processedWrites.get(key) ?? 0) + 1);
		if (typeof size === 'number') { lastProcessedSizes.set(key, size); }
	}
	function endRun(run?: RunStart) {
		if (!run) { return; }
		const sym = runTokens.get(run);
		if (sym !== undefined) {
			inFlightRuns.delete(sym);
			runTokens.delete(run);
		}
	}
	/**
	 * Synchronously registers `initialRoots` and records the save-time change counter (`epoch`) right after `saveAll(false)`
	 * before any asynchronous root discovery (`refreshRoots`), then `prepare` snapshots the selected roots before compilation.
	 */
	function markStart(initialRoots: readonly string[] = []): RunStart {
		for (const root of initialRoots) { rootState(root, false); }
		const run: RunStart = { epoch: changes, started: clockNow(), writeEvents: [], deleteEvents: [] };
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
	async function prepare(selectedRoots: readonly string[], mark: RunStart = markStart(selectedRoots), signal?: AbortSignal): Promise<RunStart> {
		for (const root of selectedRoots) { rootState(root, false); }
		if (signal?.aborted) { return mark; }
		const { allForSeeds, depsByRoot, perRootAllowed, rootsWithRemoteDeps } = await refreshAllowedPackages(selectedRoots);
		if (signal?.aborted) { return mark; }
		const hashBudget = { bytesUsed: 0, maxBytes: maxPrepareFingerprintBytes };
		const rootSnapshot = await scanTrees(allForSeeds, undefined, undefined, signal);
		if (signal?.aborted) { return mark; }
		// Prioritize project inputs (`rootSnapshot`) before spending fingerprinting budget on sibling workspace folders.
		await recordSnapshotStamps(rootSnapshot, signal, hashBudget);
		if (signal?.aborted) { return mark; }
		const hasExternalDeps = selectedRoots.some(root =>
			rootsWithRemoteDeps.has(memberKey(root))
			|| (depsByRoot.get(memberKey(root)) ?? []).some(dep => !inRoot(root, dep, platform)));
		const wsFolders = (vscode.workspace.workspaceFolders ?? []).map(folder => folder.uri.fsPath);
		const fullSnapshot = hasExternalDeps && wsFolders.length
			? await scanTrees(wsFolders, rootSnapshot, { maxDirs: 2048, maxFiles: 4096 }, signal)
			: rootSnapshot;
		if (signal?.aborted) { return mark; }
		if (fullSnapshot !== rootSnapshot) {
			await recordSnapshotStamps(fullSnapshot, signal, hashBudget);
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
			const latestByFile = new Map<string, WriteEventRecord>();
			for (const ev of pending) {
				const k = memberKey(ev.file);
				const capturedSeq = fullSnapshot.capturedAtSeq.get(k);
				if (capturedSeq !== undefined && ev.endSeq < capturedSeq) { continue; }
				const prev = latestByFile.get(k);
				if (!prev || ev.completedSeq >= prev.completedSeq) { latestByFile.set(k, ev); }
			}
			const kept: WriteEventRecord[] = [];
			for (const ev of latestByFile.values()) {
				const changed = isCoveredBySnapshot(fullSnapshot, ev.file)
					? await reconcileEventAgainstSnapshot(fullSnapshot, ev, mark.started)
					: (platform === 'win32' && ev.kind === 'create' && !selectedRoots.every(r => inRoot(r, ev.file, platform)))
						? true
						: ev.time > mark.started;
				if (changed) { kept.push(ev); }
			}
			const arrivedDuringReconcile = mark.writeEvents ?? [];
			mark.writeEvents = [...kept, ...arrivedDuringReconcile];
		}
		recordTrace(`begin roots=[${selectedRoots.join(', ')}] epoch=${mark.epoch} started=${mark.started} wall=${Date.now()}`);
		return mark;
	}
	function begin(startedRoots: readonly string[], signal?: AbortSignal): Promise<RunStart> {
		return prepare(startedRoots, markStart(startedRoots), signal);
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
	const needsContentDigestForWatcher = (file: string, info: { mtimeMs: number; ctimeMs: number }, seq: number): boolean => {
		for (const [tokenKey, ref] of [...inFlightRuns]) {
			if (ref.deref()) { return true; }
			inFlightRuns.delete(tokenKey);
		}
		const key = memberKey(file);
		const time = stampedFileTime(info, platform);
		for (const state of roots.values()) {
			const snap = state.shownSnapshot;
			if (!snap) { continue; }
			if (snap.timesAtStart.get(key) === time) { return true; }
			const end = snap.capturedEndSeq.get(key);
			if (end !== undefined && seq <= end) { return true; }
		}
		return false;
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
					const outcome = await observeFileAtomically(filePath, undefined, (info, seq) => needsContentDigestForWatcher(filePath, info, seq));
					if (outcome.kind === 'missing') {
						recordTrace(`stat-missing file=${filePath} code=missing`);
						processedWrites.set(key, (processedWrites.get(key) ?? 0) + 1);
					} else if (outcome.kind === 'unstable') {
						recordTrace(`stat-error file=${filePath} code=concurrent-write`);
						unclassifiedWrite(filePath, 'stat-error=concurrent-write');
						processedWrites.set(key, (processedWrites.get(key) ?? 0) + 1);
					} else if (outcome.kind === 'error') {
						const code = (outcome.error as NodeJS.ErrnoException)?.code ?? String(outcome.error);
						recordTrace(`stat-error file=${filePath} code=${code}`);
						unclassifiedWrite(filePath, `stat-error=${code}`);
						processedWrites.set(key, (processedWrites.get(key) ?? 0) + 1);
					} else if (latestDeleteSeqFor(filePath) > outcome.seq) {
						recordTrace(`stat-missing file=${filePath} code=deleted-during-read`);
						processedWrites.set(key, (processedWrites.get(key) ?? 0) + 1);
					} else {
						const time = stampedFileTime(outcome.info, platform);
						if (outcome.kind === 'nonRegular') {
							written(filePath, time, `nonRegular mtimeMs=${outcome.info.mtimeMs} ctimeMs=${outcome.info.ctimeMs}`, runKind, undefined, undefined, outcome.seq, outcome.endSeq, 'nonRegular');
						} else {
							written(filePath, time, `mtimeMs=${outcome.info.mtimeMs} ctimeMs=${outcome.info.ctimeMs}`, runKind, outcome.version, outcome.info.size, outcome.seq, outcome.endSeq, 'regular');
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
		if (kind === 'create') {
			dirListingCache.delete(memberKey(paths.dirname(uri.fsPath)));
			recordCreatedSeq(uri.fsPath);
		}
		const check = async () => {
			if (paths.basename(uri.fsPath).toLowerCase() === 'tsuzuri.toml') { await scheduleBackgroundRefresh(); }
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
			confirmRecreatedIfTombstoned(uri.fsPath);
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
		const external = [...grouped.keys()].some(file => !inRoot(root, file, platform));
		const rootKey = memberKey(root);
		const rootAllowed = isAllowedForRoot(root, start.allowedByRoot);
		let inRootWriteChange: WriteEventRecord | undefined;
		let outsideWriteChange: WriteEventRecord | undefined;
		const liveEvents = start.writeEvents ?? [];
		// Single live-indexed pass over `start.writeEvents` so a root-local write arriving while an outside-root
		// `reconcileEventAgainstSnapshot` read is suspended is still visited before `dropReason` is evaluated.
		for (let idx = 0; idx < liveEvents.length; idx++) {
			const ev = liveEvents[idx];
			if (inRoot(root, ev.file, platform)) {
				if (inRootWriteChange || !affectsPackage(root, ev.file, rootAllowed, platform)) { continue; }
				const changed = rootSnapshot && isCoveredBySnapshot(rootSnapshot, ev.file)
					? await reconcileEventAgainstSnapshot(rootSnapshot, ev, start.started)
					: ev.time > start.started;
				if (changed) { inRootWriteChange = ev; }
			} else if (external && !outsideWriteChange) {
				const changed = fullSnapshot && isCoveredBySnapshot(fullSnapshot, ev.file)
					? await reconcileEventAgainstSnapshot(fullSnapshot, ev, start.started)
					: (platform === 'win32' && ev.kind === 'create') ? true : ev.time > start.started;
				if (changed) { outsideWriteChange = ev; }
			}
			if (inRootWriteChange && (!external || outsideWriteChange)) { break; }
		}
		let inRootDeleteChange: string | undefined;
		let outsideDeleteChange: string | undefined;
		if (start.deleteEvents) {
			for (const delEv of start.deleteEvents) {
				if (inRoot(root, delEv.file, platform)) {
					if (inRootDeleteChange || (!delEv.affectedRoots.has(rootKey) && !affectsPackage(root, delEv.file, rootAllowed, platform))) {
						continue;
					}
					const absentAt = provenAbsentAtSeq(rootSnapshot, delEv.file);
					if (absentAt === undefined || delEv.seq <= absentAt) { inRootDeleteChange = delEv.file; }
				} else if (external && !outsideDeleteChange && delEv.relevantOutside) {
					const absentAt = provenAbsentAtSeq(fullSnapshot, delEv.file);
					if (absentAt === undefined || delEv.seq <= absentAt) { outsideDeleteChange = delEv.file; }
				}
			}
		}
		const fallbackUncoveredRoot = !start.writeEvents;
		const fallbackUncoveredOutside = external && !start.writeEvents;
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
										: fallbackUncoveredRoot && state.written > start.started ? `written(${state.written}>${start.started} by ${state.writtenBy ?? '?'})`
											: (external && start.outsideWriteOverflow) ? 'outside-write-overflow'
												: (external && start.outsideDeleteOverflow) ? 'outside-delete-overflow'
													: nonDeleteOutsideChanged ? `outside(${state.nonDeleteOutside}>${start.epoch} by ${state.nonDeleteOutsideBy ?? state.outsideBy ?? '?'})`
														: outsideDeleteChange ? `outside(delete:${outsideDeleteChange})`
															: outsideWriteChange ? `write-outside(${outsideWriteChange.file} ${outsideWriteChange.detail})`
																: fallbackUncoveredOutside && state.writtenOutside > start.started ? `writtenOutside(${state.writtenOutside}>${start.started} by ${state.writtenOutsideBy ?? '?'})`
																	: undefined;
		if (!state || dropReason) {
			recordTrace(`drop root=${root} files=${grouped.size} external=${external} epoch=${start.epoch} started=${start.started} reason=${dropReason}`);
			return;
		}
		clear(root, state);
		state.shown = start.started;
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
				const mark = markStart([root]);
				activeRun = mark;
				const start = await prepare([root], mark, controller.signal);
				activeRun = start;
				if (token.isCancellationRequested || controller.signal.aborted) { return undefined; }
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
			} finally {
				endRun(activeRun);
				cancellation.dispose();
			}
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
	const ready = async () => {
		while (pendingScans.size || pendingWatcherTasks.size) {
			await Promise.all([...pendingScans, ...pendingWatcherTasks]);
		}
	};
	const processedCount = (targetPath: string) => processedWrites.get(memberKey(targetPath)) ?? 0;
	const lastProcessedSize = (targetPath: string) => lastProcessedSizes.get(memberKey(targetPath));
	return { markStart, prepare, begin, endRun, track, publishDiagnostics, ensureDebugger, trace, ready, processedCount, lastProcessedSize };
}
