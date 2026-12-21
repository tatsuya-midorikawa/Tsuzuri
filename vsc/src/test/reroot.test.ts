import * as assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { mkdir, mkdtemp, realpath as fsRealpath, rm, writeFile } from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import { test } from 'node:test';
import { runInThisContext } from 'node:vm';
import * as core from '../core';

/**
 * Loads the compiled module `name` of the extension with `modules` in place of its imports other than `node:` ones and
 * `timers` in place of setTimeout and clearTimeout, so that it runs without VS Code.
 */
function load(name: string, modules: Record<string, unknown>, timers: { setTimeout: unknown; clearTimeout: unknown }) {
	const file = path.join(__dirname, '..', `${name}.js`);
	const run = runInThisContext(`(function (exports, require, module, __filename, __dirname, setTimeout, clearTimeout) {${readFileSync(file, 'utf8')}\n})`, { filename: file });
	const module = { exports: {} as Record<string, any> };
	run(module.exports, (id: string) => {
		if (id.startsWith('node:')) { return require(id); }
		if (id in modules) { return modules[id]; }
		throw new Error(`${name} imports ${id}, which the test does not provide.`);
	}, module, file, path.dirname(file), timers.setTimeout, timers.clearTimeout);
	return module.exports;
}

interface Uri { fsPath: string; scheme: string }
interface Document { languageId: string; uri: Uri }
interface Item { id: string; children: Items }

class Items {
	readonly items = new Map<string, Item>();
	get size() { return this.items.size; }
	add(item: Item) { this.items.set(item.id, item); }
	delete(id: string) { this.items.delete(id); }
	get(id: string) { return this.items.get(id); }
	replace(items: Item[]) { this.items.clear(); items.forEach(item => this.add(item)); }
	forEach(callback: (item: Item) => void) { this.items.forEach(item => callback(item)); }
}

function deferred<T = void>() {
	let resolve!: (value: T) => void;
	return { promise: new Promise<T>(done => { resolve = done; }), resolve };
}

/** Lets the callbacks and promises that the extension has queued run. */
async function settle() {
	for (let turn = 0; turn < 20; turn++) { await new Promise(resolve => setImmediate(resolve)); }
}

/**
 * Waits until `condition` holds, letting the extension's callbacks, promises and file-system calls run. A fixed number
 * of turns is not enough when a step waits for the file system (`documentHasProject`) on a loaded machine.
 */
async function until(condition: () => boolean, what: string) {
	const end = Date.now() + 10_000;
	while (!condition()) {
		if (Date.now() > end) { assert.fail(`timed out: ${what}`); }
		await new Promise(resolve => setTimeout(resolve, 1));
	}
}

const passed: core.ProcessResult = { code: 0, signal: null, stdout: '', stderr: '' };
/** A discovery of top/a that lists the test `adds` of top/a/X.tz. */
const listed: core.ProcessResult = {
	code: 0,
	signal: null,
	stdout: `${JSON.stringify({ type: 'test', index: 0, name: 'adds', module: 'X', path: 'X.tz', range: { start: { line: 0, character: 0 }, end: { line: 0, character: 4 } } })}\n`,
	stderr: '',
};

/** The names of the tests below the root `project`. */
function testNames(project: Item) {
	const names: string[] = [];
	project.children.forEach(file => file.children.forEach(item => names.push((item as Item & { label: string }).label)));
	return names;
}

/**
 * The extension's modules with a stubbed vscode API, in a temporary folder `top` whose files decide the roots: while the
 * package `top/b` exists, each folder below `top` is a root (`top/a` for `top/a/X.tz`, which is open); once the package
 * is deleted (`deletePackage`), or the folder `top/a` (`deleteFolder`), `top` is the root of every file. A lookup of a
 * root reads the files when it starts and can be paused before it returns (`pauseLookup`), as a slow scan is.
 */
async function host() {
	const top = await mkdtemp(path.join(os.tmpdir(), 'tsuzuri-reroot-'));
	const app = path.join(top, 'a');
	const file = path.join(app, 'X.tz');
	const pkg = path.join(top, 'b');
	await mkdir(app);
	await mkdir(pkg);
	const uri = (fsPath: string): Uri => ({ fsPath, scheme: 'file' });
	const document = (fsPath: string): Document => ({ languageId: 'tsuzuri', uri: uri(fsPath) });
	const files: { package: boolean; configured?: string } = { package: true };
	const documents = [document(file)];
	const projectRoots = new core.ProjectRoots();
	let pause: { reached: () => void; resume: Promise<void> } | undefined;
	async function projectRootFor(resource: Uri = documents[0].uri, directory = false) {
		const folder = directory ? resource.fsPath : path.dirname(resource.fsPath);
		const root = files.package ? path.join(top, path.relative(top, folder).split(path.sep)[0]) : top;
		const paused = pause;
		if (paused) {
			pause = undefined;
			paused.reached();
			await paused.resume;
		}
		return files.configured ? { root: files.configured, remaining: false, configured: true } : { root, remaining: false, configured: false };
	}
	const output: string[] = [];
	const disposable = { dispose() {} };
	const opened: ((document: Document) => unknown)[] = [];
	const watchers: { pattern: unknown; changed: ((uri: Uri) => unknown)[]; deleted: ((uri: Uri) => unknown)[] }[] = [];
	const commands = new Map<string, (...args: unknown[]) => any>();
	const token = () => ({ isCancellationRequested: false, onCancellationRequested: () => disposable });
	const controller = {
		items: new Items(),
		createTestItem: (id: string, label: string, itemUri: Uri) => ({ id, label, uri: itemUri, children: new Items(), busy: false }),
		createRunProfile() {},
		createTestRun: () => ({ appendOutput() {}, end() {} }),
		dispose() {},
		resolveHandler: undefined as unknown as (item?: Item) => Promise<void>,
	};
	const vscode = {
		Uri: { file: uri },
		Range: class { constructor(readonly startLine: number, readonly startCharacter: number, readonly endLine: number, readonly endCharacter: number) {} },
		Disposable: class { constructor(readonly dispose: () => void) {} },
		TestRunRequest: class { constructor(readonly include?: Item[], readonly exclude?: Item[]) {} },
		CancellationTokenSource: class { token = token(); dispose() {} },
		TestRunProfileKind: { Run: 1, Debug: 2 },
		RelativePattern: class { constructor(readonly base: unknown, readonly pattern: string) {} },
		StatusBarAlignment: { Left: 1 },
		tests: { createTestController: () => controller },
		workspace: {
			isTrusted: true,
			textDocuments: documents,
			getConfiguration: () => ({ get: () => undefined }),
			findFiles: async () => [],
			saveAll: async () => true,
			// `top` is the workspace folder of the files in it; `workspaceFolders` stays unset, so it gives no root itself.
			getWorkspaceFolder: (resource: Uri) => core.inRoot(top, resource.fsPath) ? { uri: uri(top) } : undefined,
			createFileSystemWatcher(pattern: unknown) {
				const watcher = { pattern, changed: [] as ((uri: Uri) => unknown)[], deleted: [] as ((uri: Uri) => unknown)[] };
				watchers.push(watcher);
				const listen = (listeners: ((uri: Uri) => unknown)[]) => (listener: (uri: Uri) => unknown) => { listeners.push(listener); return disposable; };
				return { onDidCreate: () => disposable, onDidChange: listen(watcher.changed), onDidDelete: listen(watcher.deleted), dispose() {} };
			},
			onDidOpenTextDocument: (listener: (document: Document) => unknown) => { opened.push(listener); return disposable; },
			onDidChangeWorkspaceFolders: () => disposable,
			onDidChangeConfiguration: () => disposable,
		},
		window: {
			activeTextEditor: { document: documents[0] },
			createOutputChannel: () => ({ appendLine: (line: string) => output.push(line), dispose() {} }),
			createStatusBarItem: () => ({ show() {}, hide() {}, dispose() {} }),
			onDidChangeActiveTextEditor: () => disposable,
		},
		commands: {
			registerCommand: (name: string, callback: (...args: unknown[]) => unknown) => { commands.set(name, callback); return disposable; },
			executeCommand: async () => undefined,
		},
	};
	/** The arguments of each compiler run; the first run after `holdCompiler` returns only when it is resolved. */
	const compiled: string[][] = [];
	let held: ReturnType<typeof deferred<core.ProcessResult>> | undefined;
	const timers: (() => void)[] = [];
	/** The language clients that the extension made; the first `stop` after `holdStop` returns only when it is resolved. */
	const languageClients: { root: string; stopped: boolean }[] = [];
	let stopHeld: ReturnType<typeof deferred<void>> | undefined;
	class LanguageClient {
		readonly root: string;
		stopped = false;
		constructor(_id: string, _name: string, _server: unknown, options: { workspaceFolder: { uri: Uri } }) {
			this.root = options.workspaceFolder.uri.fsPath;
			languageClients.push(this);
		}
		async start() {}
		async stop() {
			this.stopped = true;
			const held = stopHeld;
			stopHeld = undefined;
			await held?.promise;
		}
	}
	const fakeTimers = {
		setTimeout: (callback: () => void) => timers.push(callback),
		clearTimeout: (handle?: number) => { if (handle) { timers[handle - 1] = () => undefined; } },
	};
	const toolchain = {
		async toolchain() { return { compiler: 'tsuzuri', env: {} }; },
		runCompiler(_context: unknown, _root: string, args: string[]) {
			compiled.push(args);
			const result = held;
			held = undefined;
			return result ? result.promise : Promise.resolve(passed);
		},
	};
	// Whether a document has a project, and the error that names its missing folder, read the disk as the extension does.
	const { documentHasProject, documentProjectError, missingProject } = load('workflow', { vscode, './core': core, './toolchain': toolchain }, fakeTimers);
	const modules = {
		vscode,
		'vscode-languageclient/node': { LanguageClient },
		'./core': core,
		'./editor': { registerEditor() {} },
		'./toolchain': toolchain,
		'./workflow': {
			projectRoots, projectRootFor, documentHasProject, documentProjectError, missingProject,
			async projectFor(resource?: Uri) { return (await projectRootFor(resource)).root; },
			directoryRoot: (directory: string) => projectRootFor(uri(directory), true),
			formatters: () => '',
			reportError: (error: unknown) => { output.push(String(error)); },
		},
	};
	const context = { subscriptions: [] as unknown[] };
	const workflow = { begin: () => ({ epoch: 0, started: 0 }), track() {}, async publishDiagnostics() {}, async ensureDebugger() {} };
	return {
		top, app, file, files, documents, document, projectRoots, controller, commands, compiled, timers, languageClients, output, vscode, token,
		/** Registers the Test Explorer support and waits for its first roots. */
		async testing() {
			const testing = load('testing', modules, fakeTimers).registerTesting(context, vscode.window.createOutputChannel(), workflow);
			await controller.resolveHandler();
			return testing;
		},
		/** Activates the extension with `modules['./testing']` in place of the Test Explorer support. */
		async activate(testing: unknown) {
			return load('extension', { ...modules, './testing': { registerTesting: () => testing }, './workflow': { ...modules['./workflow'], registerWorkflow: () => ({}) } }, fakeTimers).activate(context);
		},
		/** Makes the next language client's `stop` wait until the returned deferred is resolved. */
		holdStop() { return stopHeld = deferred(); },
		/** Makes the next compiler run wait until the returned deferred is resolved. */
		holdCompiler() { return held = deferred<core.ProcessResult>(); },
		/** Pauses the next lookup of a root after it read the files; it continues at `resume`. */
		pauseLookup() {
			const reached = deferred(), resume = deferred();
			pause = { reached: reached.resolve, resume: resume.promise };
			return { reached: reached.promise, resume: resume.resolve };
		},
		/** Saves `changed` in an editor: the Test Explorer support's watcher reports it. */
		save(changed: string) {
			for (const watcher of watchers) { if (watcher.pattern === '**/*.{tz,tt,tc,toml,tzlib}') { watcher.changed.forEach(listener => listener(uri(changed))); } }
		},
		open(added: Document) {
			documents.push(added);
			opened.forEach(listener => listener(added));
		},
		/**
		 * Deletes `removed` (a file, or a folder with what is left in it) and reports it as VS Code does: to the watcher of
		 * every creation and deletion (`extension.ts`), and to the Test Explorer support's watcher when it is a source.
		 */
		async remove(removed: string) {
			await rm(removed, { recursive: true });
			for (const watcher of watchers) {
				if (watcher.pattern === '**' || (watcher.pattern === '**/*.{tz,tt,tc,toml,tzlib}' && /\.(?:tz|tt|tc|toml|tzlib)$/i.test(removed))) {
					watcher.deleted.forEach(listener => listener(uri(removed)));
				}
			}
		},
		/** Runs the timers that are waiting, each once: the pause after the last change of the files has passed. */
		runTimers() {
			for (let index = 0; index < timers.length; index++) {
				const run = timers[index];
				timers[index] = () => undefined;
				run();
			}
		},
		/**
		 * Deletes the package and re-roots the Test Explorer support as the extension does (`reroot` in `extension.ts`):
		 * the creation or deletion clears the cache of roots, and then the test roots are rebuilt.
		 */
		async deletePackage(testing: { reroot: () => Promise<void> }) {
			await rm(pkg, { recursive: true, force: true });
			files.package = false;
			projectRoots.clear();
			await testing.reroot();
		},
		/** Creates the package top/b again and re-roots as `deletePackage` does: each folder below top is a root again. */
		async createPackage(testing: { reroot: () => Promise<void> }) {
			await mkdir(pkg);
			files.package = true;
			projectRoots.clear();
			await testing.reroot();
		},
		/**
		 * Deletes the folder top/a with the open file X.tz in it, as a package's folder is deleted: the walk up from a file
		 * left open there ends at top, which remains. The Test Explorer support is re-rooted as for `deletePackage`.
		 */
		async deleteFolder(testing: { reroot: () => Promise<void> }) {
			await rm(app, { recursive: true, force: true });
			files.package = false;
			projectRoots.clear();
			await testing.reroot();
		},
		dispose: () => rm(top, { recursive: true, force: true }),
	};
}

test('a discovery that waits for an earlier one does not bring back a root that a re-rooting removed meanwhile', async () => {
	const stubbed = await host();
	const { app, top, controller, compiled, timers } = stubbed;
	try {
		const testing = await stubbed.testing();
		assert.deepEqual([...testing.roots.keys()], [app]);
		// A discovery of top/a runs, and a save in top/a schedules another one, which waits for the first after 300 ms.
		const earlier = stubbed.holdCompiler();
		const discovery = testing.discover(app);
		stubbed.save(stubbed.file);
		await settle();
		assert.equal(timers.length, 1);
		timers[0]();
		await settle();
		// The package is deleted meanwhile: the files of top/a now belong to top, and the re-rooting removes top/a.
		await stubbed.deletePackage(testing);
		assert.deepEqual([...testing.roots.keys()], [top]);
		earlier.resolve(passed);
		await discovery;
		await settle();
		assert.deepEqual([...testing.roots.keys()], [top]);
		assert.equal(controller.items.get(app), undefined);
		assert.deepEqual(compiled.map(args => args[1]), [app]);
		assert.deepEqual(stubbed.output, []);
	} finally { await stubbed.dispose(); }
});

test('an explicit run that waits for an earlier discovery does not bring back a root that a re-rooting removed meanwhile', async () => {
	const stubbed = await host();
	const { app, top, compiled } = stubbed;
	try {
		const testing = await stubbed.testing();
		const earlier = stubbed.holdCompiler();
		const discovery = testing.discover(app);
		const run = testing.run(new stubbed.vscode.TestRunRequest([testing.roots.get(app)]), stubbed.token(), 0);
		await settle();
		await stubbed.deletePackage(testing);
		assert.deepEqual([...testing.roots.keys()], [top]);
		earlier.resolve(passed);
		await discovery;
		// The run has nothing to run in a root that stopped being one.
		assert.deepEqual(await run, { passed: 0, failed: 0, errored: 0, skipped: 0 });
		assert.deepEqual([...testing.roots.keys()], [top]);
		assert.deepEqual(compiled.map(args => args[1]), [app]);
		assert.deepEqual(stubbed.output, []);
	} finally { await stubbed.dispose(); }
});

test('a discovery that a re-rooting outlasts gives its tests to the root that was added back meanwhile', async () => {
	const stubbed = await host();
	const { app, top, compiled } = stubbed;
	try {
		const testing = await stubbed.testing();
		const removed = testing.roots.get(app)!;
		const earlier = stubbed.holdCompiler();
		const discovery = testing.discover(app);
		await settle();
		// The package is deleted, which removes top/a, and created again, which adds it back, while the compiler runs.
		await stubbed.deletePackage(testing);
		assert.deepEqual([...testing.roots.keys()], [top]);
		await stubbed.createPackage(testing);
		const current = testing.roots.get(app)!;
		assert.notEqual(current, removed);
		// A discovery of the root that was added back waits for the one that runs.
		const again = testing.discover(app);
		earlier.resolve(listed);
		await Promise.all([discovery, again]);
		assert.deepEqual(testNames(current), ['adds']);
		assert.equal(current.error, undefined);
		assert.equal(current.busy, false);
		assert.deepEqual(testNames(removed), []);
		assert.equal(removed.busy, false);
		assert.deepEqual([...testing.cases.values()], [{ root: app, index: 0 }]);
		assert.deepEqual(compiled.map(args => args[1]), [app]);
		assert.deepEqual(stubbed.output, []);
	} finally { await stubbed.dispose(); }
});

test('a discovery whose root a re-rooting removed meanwhile records no tests for it', async () => {
	const stubbed = await host();
	const { app, top } = stubbed;
	try {
		const testing = await stubbed.testing();
		const removed = testing.roots.get(app)!;
		const earlier = stubbed.holdCompiler();
		const discovery = testing.discover(app);
		await settle();
		await stubbed.deletePackage(testing);
		assert.deepEqual([...testing.roots.keys()], [top]);
		earlier.resolve(listed);
		await discovery;
		assert.deepEqual([...testing.cases.keys()], []);
		assert.deepEqual(testNames(removed), []);
		assert.equal(removed.busy, false);
		assert.deepEqual([...testing.roots.keys()], [top]);
		assert.deepEqual(stubbed.output, []);
	} finally { await stubbed.dispose(); }
});

test('a discovery failure without stderr reports the project root and exit code or terminating signal', async () => {
	const stubbed = await host();
	const { app } = stubbed;
	try {
		const testing = await stubbed.testing();
		const project = testing.roots.get(app)!;

		const byCode = stubbed.holdCompiler();
		const codeRun = testing.discover(app);
		byCode.resolve({ code: 3221225477, signal: null, stdout: '', stderr: '' });
		await assert.rejects(codeRun, (error: unknown) => {
			assert.ok(error instanceof Error);
			assert.equal(error.name, 'DiscoveryError');
			assert.equal(error.message, `Test discovery failed for ${app}: the compiler exited with code 3221225477 and no output.`);
			assert.equal((error as { root?: string }).root, app);
			assert.equal((error as { code?: number | null }).code, 3221225477);
			assert.equal((error as { signal?: NodeJS.Signals | null }).signal, null);
			return true;
		});
		assert.equal(project.error, `DiscoveryError: Test discovery failed for ${app}: the compiler exited with code 3221225477 and no output.`);

		const bySignal = stubbed.holdCompiler();
		const signalRun = testing.discover(app);
		bySignal.resolve({ code: 1, signal: 'SIGABRT', stdout: '', stderr: '' });
		await assert.rejects(signalRun, (error: unknown) => {
			assert.ok(error instanceof Error);
			assert.equal(error.name, 'DiscoveryError');
			assert.equal(error.message, `Test discovery failed for ${app}: the compiler exited with signal SIGABRT and no output.`);
			assert.equal((error as { root?: string }).root, app);
			assert.equal((error as { code?: number | null }).code, null);
			assert.equal((error as { signal?: NodeJS.Signals | null }).signal, 'SIGABRT');
			return true;
		});

		const withStdout = stubbed.holdCompiler();
		const stdoutRun = testing.discover(app);
		withStdout.resolve({ code: 2, signal: null, stdout: 'partial\n', stderr: ' \r\n' });
		await assert.rejects(stdoutRun, {
			name: 'DiscoveryError',
			message: `Test discovery failed for ${app}: the compiler exited with code 2 and no stderr (8 bytes on stdout).`,
		});

		const withStderr = stubbed.holdCompiler();
		const stderrRun = testing.discover(app);
		const diagnostic = 'X.tz:1:1: error[E1003]: type mismatch';
		withStderr.resolve({ code: 1, signal: null, stdout: '', stderr: diagnostic });
		await assert.rejects(stderrRun, (error: unknown) => {
			assert.ok(error instanceof Error);
			assert.equal(error.name, 'DiscoveryError');
			assert.equal(error.message, diagnostic);
			assert.equal((error as { root?: string }).root, app);
			assert.equal((error as { code?: number | null }).code, 1);
			assert.equal((error as { signal?: NodeJS.Signals | null }).signal, null);
			return true;
		});
	} finally { await stubbed.dispose(); }
});

test('a root that was read before a change cleared the cache is not added to the Test Explorer after the re-rooting', async t => {
	// The three places that add the root of a lookup: a refresh of the roots, an opened document, and Test Project.
	for (const entry of ['refresh', 'open', 'command'] as const) {
		await t.test(entry, async () => {
			const stubbed = await host();
			const { app, top, controller, commands } = stubbed;
			try {
				const testing = await stubbed.testing();
				assert.deepEqual([...testing.roots.keys()], [app]);
				// The lookup reads the root top/a of top/a/X.tz while the package exists; the package is deleted, and the
				// re-rooting removes top/a, before the lookup returns.
				const lookup = stubbed.pauseLookup();
				const done = entry === 'refresh' ? controller.resolveHandler()
					: entry === 'open' ? stubbed.open(stubbed.document(path.join(app, 'Y.tz')))
					: commands.get('tsuzuri.test')!();
				await lookup.reached;
				await stubbed.deletePackage(testing);
				assert.deepEqual([...testing.roots.keys()], [top]);
				lookup.resume();
				await done;
				await settle();
				assert.deepEqual([...testing.roots.keys()], [top]);
				assert.deepEqual(stubbed.output, []);
			} finally { await stubbed.dispose(); }
		});
	}
});

test('Test Project reports that the folder of the active file does not exist, and adds no root above it', async () => {
	const stubbed = await host();
	const { app, compiled, commands } = stubbed;
	try {
		const testing = await stubbed.testing();
		assert.deepEqual([...testing.roots.keys()], [app]);
		// top/a is deleted while X.tz stays open and active: the walk up from it ends at top, which holds other files.
		await stubbed.deleteFolder(testing);
		assert.deepEqual([...testing.roots.keys()], []);
		const summary = await commands.get('tsuzuri.test')!();
		assert.deepEqual([...testing.roots.keys()], []);
		assert.deepEqual(compiled, []);
		assert.deepEqual(stubbed.output, [`Error: The folder of X.tz does not exist: ${app}`]);
		assert.equal(summary, undefined);
	} finally { await stubbed.dispose(); }
});

test('Test Project reports that the folder of tsuzuri.projectPath does not exist, as opening a document does', async () => {
	const stubbed = await host();
	const { top, compiled, commands, files } = stubbed;
	try {
		const testing = await stubbed.testing();
		const configured = path.join(top, 'gone');
		files.configured = configured;
		const summary = await commands.get('tsuzuri.test')!();
		assert.equal(testing.roots.has(configured), false);
		assert.deepEqual(compiled, []);
		assert.deepEqual(stubbed.output, [`Error: The project folder of tsuzuri.projectPath does not exist: ${configured}`]);
		assert.equal(summary, undefined);
	} finally { await stubbed.dispose(); }
});

test('a document whose folder is deleted while its root is read adds no root above it when the lookup ends', async () => {
	const stubbed = await host();
	const { app } = stubbed;
	try {
		const testing = await stubbed.testing();
		// The lookup for top/a/Y.tz reads the root top/a; top/a is deleted, and the re-rooting removes it, before the lookup
		// returns. The lookup is read again, and the walk up from Y.tz now ends at top.
		const lookup = stubbed.pauseLookup();
		stubbed.open(stubbed.document(path.join(app, 'Y.tz')));
		await lookup.reached;
		await stubbed.deleteFolder(testing);
		assert.deepEqual([...testing.roots.keys()], []);
		lookup.resume();
		await settle();
		assert.deepEqual([...testing.roots.keys()], []);
		assert.deepEqual(stubbed.output, []);
	} finally { await stubbed.dispose(); }
});

test('a client that starts while Restart Language Server stops the others stays tracked, so no server runs without one', async () => {
	const stubbed = await host();
	const { app, top, commands, languageClients } = stubbed;
	try {
		const api = await stubbed.activate({ async reroot() {} });
		assert.deepEqual([...api.clients.keys()], [app]);
		// The restart waits while the server of top/a stops, and a document of the package top/b is opened meanwhile.
		const stopping = stubbed.holdStop();
		const restart = commands.get('tsuzuri.restartLanguageServer')!();
		await until(() => languageClients[0].stopped, 'the restart stops the server of top/a');
		const other = path.join(top, 'b');
		stubbed.open(stubbed.document(path.join(other, 'Main.tz')));
		await until(() => languageClients.length === 2, 'the document of top/b starts a client');
		assert.deepEqual(languageClients.map(client => client.root), [app, other]);
		stopping.resolve();
		await restart;
		// The restart reopens the documents without waiting for them: wait until each running server has its client in
		// the map (never true with the old deactivate(), whose untracked server keeps running), then let anything late run.
		const tracked = () => languageClients.filter(client => !client.stopped);
		await until(() => tracked().length >= 2 && tracked().every(client => api.clients.get(client.root) === client), 'each running server is tracked');
		await settle();
		// Each server that runs has its client in the map, one for each root.
		const running = languageClients.filter(client => !client.stopped);
		assert.deepEqual(running.map(client => client.root).sort(), [app, other].sort());
		for (const client of running) { assert.equal(api.clients.get(client.root), client); }
		assert.deepEqual(stubbed.output, []);
	} finally { await stubbed.dispose(); }
});

test('a clean saved document whose file is unlinked before its folder is removed starts no client or test root above it', async () => {
	const stubbed = await host();
	const { app, commands, compiled, documents, file, files } = stubbed;
	try {
		Object.assign(documents[0], { isDirty: false, isUntitled: false });
		// Simulate recursive deletion mid-flight: the marker/source file in `top/a` was already unlinked (so the walk up
		// reaches `top`), while `top/a` itself has not been rmdir'd yet.
		files.package = false;
		const testing = await stubbed.testing();
		assert.deepEqual([...testing.roots.keys()], []);
		const unlinkedOther = Object.assign(stubbed.document(path.join(app, 'Z.tz')), { isDirty: false, isUntitled: false });
		stubbed.open(unlinkedOther);
		await settle();
		assert.deepEqual([...testing.roots.keys()], []);
		const summary = await commands.get('tsuzuri.test')!();
		assert.deepEqual([...testing.roots.keys()], []);
		assert.deepEqual(compiled, []);
		assert.deepEqual(stubbed.output, [`Error: The file does not exist: ${file}`]);
		assert.equal(summary, undefined);
		const api = await stubbed.activate(testing);
		assert.deepEqual([...api.clients.keys()], []);
	} finally { await stubbed.dispose(); }
});

test('a folder deleted from its contents up, with a clean saved document open in it, gets no client or test root above it at any step (G43)', async () => {
	const stubbed = await host();
	const { app, documents, file, files } = stubbed;
	try {
		await writeFile(file, 'def x :: i64 = 1\n');
		Object.assign(documents[0], { isDirty: false, isUntitled: false });
		const testing = await stubbed.testing();
		let rerooted = 0;
		const api = await stubbed.activate({ ...testing, async reroot() { await testing.reroot(); rerooted++; } });
		assert.deepEqual([...testing.roots.keys()], [app]);
		assert.deepEqual([...api.clients.keys()], [app]);
		// `rm -r top/a` unlinks X.tz first. Until the folder goes too, the walk up from the open document ends at top, and
		// the roots are decided again 300 ms after the deletion: top/a is no root any more, and top does not become one.
		files.package = false;
		await stubbed.remove(file);
		stubbed.runTimers();
		await until(() => rerooted === 1, 'the roots are decided again after the file was unlinked');
		assert.deepEqual([...testing.roots.keys()], []);
		assert.deepEqual([...api.clients.keys()], []);
		// Then the folder goes: nothing comes back.
		await stubbed.remove(app);
		stubbed.runTimers();
		await until(() => rerooted === 2, 'the roots are decided again after the folder was removed');
		assert.deepEqual([...testing.roots.keys()], []);
		assert.deepEqual([...api.clients.keys()], []);
		assert.deepEqual(stubbed.languageClients.map(client => [client.root, client.stopped]), [[app, true]]);
		assert.deepEqual(stubbed.output, []);
	} finally { await stubbed.dispose(); }
});

test('the test root of a project whose document was closed stays when an unrelated file is deleted (G40 specification 5)', async () => {
	const stubbed = await host();
	const { app, top, documents, file } = stubbed;
	try {
		await writeFile(file, 'def x :: i64 = 1\n');
		const unrelated = path.join(top, 'b', 'notes.txt');
		await writeFile(unrelated, 'Not a source.\n');
		const testing = await stubbed.testing();
		let rerooted = 0;
		await stubbed.activate({ ...testing, async reroot() { await testing.reroot(); rerooted++; } });
		assert.deepEqual([...testing.roots.keys()], [app]);
		// The document is closed, so nothing gives the root top/a any more; it still holds a source and is still the root of
		// the files directly in it.
		documents.length = 0;
		await stubbed.remove(unrelated);
		stubbed.runTimers();
		await until(() => rerooted === 1, 'the roots are decided again after the unrelated file was deleted');
		assert.deepEqual([...testing.roots.keys()], [app]);
		assert.deepEqual(stubbed.output, []);
	} finally { await stubbed.dispose(); }
});

test('workflow run results survive Windows NTFS ChangeTime, missing-file late events, and ignored paths, while clearing on real changes', async () => {
	interface WatcherStub {
		pattern: unknown;
		created: ((uri: Uri) => void)[];
		changed: ((uri: Uri) => void)[];
		deleted: ((uri: Uri) => void)[];
		dispose: () => void;
	}
	const runScenario = async (platform: 'win32' | 'linux') => {
		const sep = platform === 'win32' ? '\\' : '/';
		const workspace = platform === 'win32' ? 'c:\\w\\packages' : '/w/packages';
		const app = `${workspace}${sep}app`;
		const libCalc = `${workspace}${sep}lib${sep}Calc.tz`;
		const otherMain = `${workspace}${sep}other${sep}Main.tz`;
		const appMain = `${app}${sep}Main.tz`;
		const appMoved = `${app}${sep}Moved.tz`;
		const explicitSiblingDep = `${workspace}${sep}.deps${sep}lib`;
		const explicitSiblingCalc = `${explicitSiblingDep}${sep}Calc.tz`;
		const explicitNestedDep = `${app}${sep}.deps${sep}nested`;
		const explicitNestedCalc = `${explicitNestedDep}${sep}Calc.tz`;
		const hiddenToml = `${workspace}${sep}.tsuzuri${sep}cache.toml`;
		const subscriptions: { dispose: () => void }[] = [];
		const watchers: WatcherStub[] = [];
		const docListeners: ((ev: { document: { uri: Uri }; contentChanges: unknown[] }) => void)[] = [];
		const outputLines: string[] = [];
		const diagnostics = new Map<string, unknown[]>();
		let now = 1015; // Already aligned to filesystem clock (+15 ms ahead of a hypothetical 1000 ms wall clock).
		let customClocksByDev: Map<number, number> | undefined;
		let pauseManifestFor: string | undefined;
		let pauseManifestWait: Promise<void> | undefined;
		let pauseManifestReached: (() => void) | undefined;
		let rejectManifestOnce: Error | undefined;
		const manifestReadPaths: string[] = [];
		let manifestReadCount = 0;
		const appToml = `${app}${sep}Tsuzuri.toml`;
		const peerToml = `${workspace}${sep}peer${sep}Tsuzuri.toml`;
		const libToml = `${workspace}${sep}lib${sep}Tsuzuri.toml`;
		const stats = new Map<string, { mtimeMs: number; ctimeMs: number; size?: number; dev?: number } | Error>([
			[appToml, { mtimeMs: 1000, ctimeMs: 1000 }],
			[peerToml, { mtimeMs: 1000, ctimeMs: 1000 }],
			[libToml, { mtimeMs: 1000, ctimeMs: 1000 }],
			[appMain, { mtimeMs: 1015.8, ctimeMs: 1015.8 }],
			[otherMain, { mtimeMs: 1015.2, ctimeMs: 1015.2 }],
			[`${explicitSiblingDep}${sep}Tsuzuri.toml`, { mtimeMs: 1000, ctimeMs: 1000 }],
			[explicitSiblingCalc, { mtimeMs: 1000, ctimeMs: 1000 }],
			[`${explicitNestedDep}${sep}Tsuzuri.toml`, { mtimeMs: 1000, ctimeMs: 1000 }],
			[explicitNestedCalc, { mtimeMs: 1000, ctimeMs: 1000 }],
		]);
		const manifests = new Map<string, string>([
			[appToml.toLowerCase(), '[package]\nname = "app"\nversion = "0.1.0"\n\n[dependencies]\nlib = { path = "../.deps/lib" }\nnested = { path = ".deps/nested" }\n'],
			[peerToml.toLowerCase(), '[package]\nname = "peer"\nversion = "0.1.0"\n\n[dependencies]\nlib = { path = "../lib" }\n'],
		]);
		const vscodeStub = {
			Uri: { file: (fsPath: string): Uri => ({ fsPath, scheme: 'file' }), joinPath: (base: Uri, ...parts: string[]): Uri => ({ fsPath: [base.fsPath, ...parts].join(sep), scheme: 'file' }) },
			RelativePattern: class { constructor(public base: string, public pattern: string) {} },
			Range: class {
				start: { line: number; character: number };
				end: { line: number; character: number };
				constructor(sl: number, sc: number, el: number, ec: number) { this.start = { line: sl, character: sc }; this.end = { line: el, character: ec }; }
			},
			Diagnostic: class {
				source?: string;
				code?: string;
				constructor(public range: unknown, public message: string, public severity: number) {}
			},
			DiagnosticSeverity: { Error: 0, Warning: 1 },
			TaskScope: { Workspace: 1 },
			TaskGroup: { Test: 1, Build: 2 },
			TaskRevealKind: { Always: 1 },
			TaskPanelKind: { Dedicated: 1 },
			DebugConfigurationProviderTriggerKind: { Dynamic: 2 },
			Disposable: class { constructor(private fn: () => void) {} dispose() { this.fn(); } },
			languages: {
				createDiagnosticCollection: () => ({
					set: (target: Uri, entries: unknown[]) => { diagnostics.set(target.fsPath, entries); },
					delete: (target: Uri) => { diagnostics.delete(target.fsPath); },
					dispose: () => {},
				}),
				getDiagnostics: () => [],
			},
			workspace: {
				workspaceFolders: [{ uri: { fsPath: workspace, scheme: 'file' }, name: 'packages', index: 0 }],
				getWorkspaceFolder: (target: Uri) => core.inRoot(workspace, target.fsPath, platform) ? { uri: { fsPath: workspace, scheme: 'file' } } : undefined,
				getConfiguration: () => ({ get: (_k: string, fallback: unknown) => fallback }),
				createFileSystemWatcher: (pattern: unknown) => {
					const watcher: WatcherStub = { pattern, created: [], changed: [], deleted: [], dispose() {} };
					watchers.push(watcher);
					return {
						onDidCreate: (fn: (uri: Uri) => void) => { watcher.created.push(fn); return { dispose() {} }; },
						onDidChange: (fn: (uri: Uri) => void) => { watcher.changed.push(fn); return { dispose() {} }; },
						onDidDelete: (fn: (uri: Uri) => void) => { watcher.deleted.push(fn); return { dispose() {} }; },
						dispose: () => {},
					};
				},
				onDidChangeWorkspaceFolders: () => ({ dispose() {} }),
				onDidChangeTextDocument: (fn: (ev: { document: { uri: Uri }; contentChanges: unknown[] }) => void) => {
					docListeners.push(fn);
					return { dispose() {} };
				},
			},
			tasks: { registerTaskProvider: () => ({ dispose() {} }) },
			commands: { registerCommand: () => ({ dispose() {} }), executeCommand: async () => undefined },
			debug: { registerDebugConfigurationProvider: () => ({ dispose() {} }) },
			window: { showErrorMessage: async () => undefined },
			extensions: { getExtension: () => undefined, onDidChange: () => ({ dispose() {} }) },
		};
		const loaded = load('workflow', {
			vscode: vscodeStub,
			'./core': core,
			'./toolchain': { runCompiler: async () => passed, toolchain: async () => ({ compiler: 'tsuzuri', root: '.', env: {} }) },
		}, { setTimeout, clearTimeout });
		let scanComplete = true;
		let customScannedDirs: string[] | undefined;
		let customChildDirs: Record<string, string[]> | undefined;
		let pauseListFor: string | undefined;
		let pausedListReached: (() => void) | undefined;
		let pausedListResume: Promise<void> | undefined;
		const listedBases: string[] = [];
		let extraListedFiles: string[] = [];
		const versions = new Map<string, string>([
			[appMain.toLowerCase(), 'v1'],
			[otherMain.toLowerCase(), 'v1'],
			[explicitSiblingCalc.toLowerCase(), 'v1'],
			[explicitNestedCalc.toLowerCase(), 'v1'],
		]);
		const allowedForTest = () => new Set([
			app, `${workspace}${sep}lib`, `${workspace}${sep}other`, `${workspace}${sep}peer`, explicitSiblingDep,
			`${app}${sep}.deps${sep}peeronly`,
			...(stats.has(`${explicitNestedDep}${sep}Tsuzuri.toml`) && (manifests.get(appToml.toLowerCase()) ?? '').includes('.deps/nested') ? [explicitNestedDep] : []),
		].map(d => d.toLowerCase()));
		const workflow = loaded.registerWorkflow(
			{ subscriptions, extensionUri: { fsPath: workspace, scheme: 'file' }, asAbsolutePath: (p: string) => p },
			{ appendLine: (line: string) => outputLines.push(line), append() {}, show() {} },
			{
				platform,
				now: () => now,
				clocksByDev: () => customClocksByDev ?? new Map<number, number>(),
				statFile: async (target: string) => {
					const entry = stats.get(target);
					if (entry instanceof Error) { throw entry; }
					if (!entry) { throw Object.assign(new Error('missing'), { code: 'ENOENT' }); }
					return entry;
				},
				fileVersion: (target: string) => versions.get(target.toLowerCase()) ?? 'v1',
				readManifest: async (manifestPath: string) => {
					manifestReadCount++;
					manifestReadPaths.push(manifestPath.toLowerCase());
					if (rejectManifestOnce) {
						const err = rejectManifestOnce;
						rejectManifestOnce = undefined;
						throw err;
					}
					if (pauseManifestWait && manifestPath.toLowerCase() === pauseManifestFor?.toLowerCase()) {
						const w = pauseManifestWait;
						pauseManifestFor = undefined;
						pauseManifestWait = undefined;
						pauseManifestReached?.();
						await w;
					}
					return manifests.get(manifestPath.toLowerCase());
				},
				listFiles: async (base: string) => {
					listedBases.push(base);
					if (pauseListFor && base.toLowerCase() === pauseListFor.toLowerCase()) {
						pauseListFor = undefined;
						pausedListReached?.();
						await pausedListResume;
					}
					const allowed = allowedForTest();
					return {
						files: scanComplete
							? [
								...[...stats.entries()]
									.filter(([file, value]) => !(value instanceof Error) && core.inRoot(base, file, platform) && core.projectFile(file) && core.affectsPackage(base, file, dir => allowed.has(dir.toLowerCase()), platform))
									.map(([file]) => file),
								...extraListedFiles.filter(file => core.inRoot(base, file, platform)),
							]
							: [],
						complete: scanComplete,
						scannedDirs: customScannedDirs,
						childDirs: customChildDirs,
					};
				},
				trace: true,
			},
		);
		const peerApp = `${workspace}${sep}peer`;
		await workflow.ready();
		const sourceWatcher = watchers.find(w => typeof w.pattern === 'string' && w.pattern.includes('{*.tz'))!;
		const removalsWatcher = watchers.find(w => w.pattern === '**')!;
		const emitSourceCreate = async (target: string) => {
			sourceWatcher.created.forEach(fn => fn({ fsPath: target, scheme: 'file' }));
			await settle();
		};
		const emitSourceChange = async (target: string) => {
			sourceWatcher.changed.forEach(fn => fn({ fsPath: target, scheme: 'file' }));
			await settle();
		};
		const emitRootWrite = async (target: string, kind: 'created' | 'changed' = 'changed') => {
			const rootWatcher = watchers.find(w => typeof w.pattern === 'object' && w.pattern !== null && (w.pattern as { base?: string }).base === app)!;
			rootWatcher[kind].forEach(fn => fn({ fsPath: target, scheme: 'file' }));
			await settle();
		};
		const externalDiag = `${JSON.stringify({ severity: 'warning', code: 'W1001', message: 'unused', path: libCalc, span: { start: 0, end: 1 } })}\n`;
		const rootDiag = `${JSON.stringify({ severity: 'error', code: 'E2006', message: 'failed', path: appMain, span: { start: 0, end: 1 } })}\n`;

		try {
			// 1. Pre-run save (mtimeMs == 1015 == started, including delayed `onDidCreate` on macOS/Windows), plus NTFS
			//    ChangeTime advancing to 3500 ms without content edit: on Windows (`win32`) the diagnostic stays; on POSIX
			//    (`linux`) `ctimeMs` counts as a move and drops/clears it.
			const start1 = await workflow.begin([app]);
			stats.set(appMain, { mtimeMs: 1015.8, ctimeMs: 1015.8 });
			await emitSourceCreate(appMain);
			await emitSourceChange(appMain);
			await workflow.publishDiagnostics(app, rootDiag, start1);
			assert.equal(diagnostics.get(appMain)?.length, 1);

			// 1a. Undeclared markers under excluded directories (`app/.scratch/example/Main.tz` and `.tsuzuri/scratch/Main.tz`)
			//     do NOT reset exclusions or clear/drop valid diagnostics, even if a delayed `onDidCreate` arrives after deletion.
			const scratchMain = `${app}${sep}.scratch${sep}example${sep}Main.tz`;
			const tsuzuriScratch = `${workspace}${sep}.tsuzuri${sep}scratch${sep}Main.tz`;
			stats.set(scratchMain, { mtimeMs: 9999, ctimeMs: 9999 });
			stats.set(tsuzuriScratch, { mtimeMs: 9999, ctimeMs: 9999 });
			await emitRootWrite(scratchMain, 'created');
			await emitSourceCreate(scratchMain);
			await emitSourceCreate(tsuzuriScratch);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			stats.delete(scratchMain);
			stats.delete(tsuzuriScratch);

			// 1b. Cross-root move into `app` (both direct file and a known-absent nested folder `MovedDir/Sub/Helper.tz`) with
			//     unchanged older `mtimeMs` (500 < started): clears a shown root-local diagnostic AND rejects an in-flight run,
			//     while an unreadable existing folder (`LockedDir` present in `childDirs[app]` yet omitted from `scannedDirs`)
			//     is NOT treated as newly created.
			const appMovedNested = `${app}${sep}MovedDir${sep}Sub${sep}Helper.tz`;
			stats.set(appMovedNested, { mtimeMs: 500, ctimeMs: 1200 });
			await emitSourceCreate(appMovedNested);
			assert.equal(diagnostics.get(appMain), undefined);
			stats.delete(appMovedNested);
			watchers.find(w => typeof w.pattern === 'object' && w.pattern !== null && (w.pattern as { base?: string }).base === app)!
				.deleted.forEach(fn => fn({ fsPath: `${app}${sep}MovedDir`, scheme: 'file' }));
			await settle();
			const lockedDir = `${app}${sep}LockedDir`;
			const lockedFile = `${lockedDir}${sep}Existing.tz`;
			customScannedDirs = [app];
			customChildDirs = { [app]: [lockedDir] };
			const startLocked = await workflow.begin([app]);
			stats.set(lockedFile, { mtimeMs: 500, ctimeMs: 1000 });
			await emitSourceCreate(lockedFile);
			await workflow.publishDiagnostics(app, rootDiag, startLocked);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			stats.delete(lockedFile);
			customScannedDirs = undefined;
			customChildDirs = undefined;
			const startMoveInFlight = await workflow.begin([app]);
			stats.set(appMoved, { mtimeMs: 500, ctimeMs: 1300 });
			await emitSourceCreate(appMoved);
			await workflow.publishDiagnostics(app, rootDiag, startMoveInFlight);
			assert.equal(diagnostics.get(appMain), undefined);

			// 1b-tie. Same-timestamp tie-break (`time === started`): an edit in the same clock tick with a changed version (`v2`)
			//         rejects an in-flight run AND clears a shown run, whereas a delayed pre-run save with version `v1` survives.
			const markTie = workflow.markStart();
			const startTie = await workflow.prepare([app], markTie);
			versions.set(appMain.toLowerCase(), 'v2');
			stats.set(appMain, { mtimeMs: 1015.9, ctimeMs: 1015.9 });
			await emitSourceChange(appMain);
			await workflow.publishDiagnostics(app, rootDiag, startTie);
			assert.equal(diagnostics.get(appMain), undefined);
			const startTieShown = await workflow.begin([app]);
			await workflow.publishDiagnostics(app, rootDiag, startTieShown);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			await emitSourceChange(appMain); // still v2 -> matches snapshot -> survives!
			assert.equal(diagnostics.get(appMain)?.length, 1);
			versions.set(appMain.toLowerCase(), 'v3');
			await emitSourceChange(appMain); // same tick 1015, changed content v3 -> clears!
			assert.equal(diagnostics.get(appMain), undefined);

			// 1b-move-up. File with older timestamp (`900 < boundary 1015`) edited up to `1015`, AND in-place restore resetting
			//             timestamp to an OLDER value (`900 -> 400`), AND `%TEMP%` clock lagging workspace timestamps (`now = 10`
			//             while file mtime is `9000`): all evaluated accurately against the per-file snapshot!
			stats.set(appMain, { mtimeMs: 900, ctimeMs: 900 });
			const startOldStamp = await workflow.begin([app]);
			await workflow.publishDiagnostics(app, rootDiag, startOldStamp);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			stats.set(appMain, { mtimeMs: 1015.4, ctimeMs: 1015.4 });
			const startNewerInFlight = await workflow.begin([app]); // newer run already captures mtime 1015!
			await emitSourceChange(appMain); // clears `startOldStamp`'s displayed result, must NOT suppress `startNewerInFlight`!
			assert.equal(diagnostics.get(appMain), undefined);
			await workflow.publishDiagnostics(app, rootDiag, startNewerInFlight);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			// In-place restore to older mtime (400 < 1015) clears displayed diagnostics AND rejects in-flight runs:
			stats.set(appMain, { mtimeMs: 400, ctimeMs: 400 });
			await emitSourceChange(appMain);
			assert.equal(diagnostics.get(appMain), undefined);
			stats.set(appMain, { mtimeMs: 9000, ctimeMs: 9000 });
			now = 10; // simulate `%TEMP%` probe lagging workspace volume by 8,990 ms
			const startLaggingTemp = await workflow.begin([app]);
			await emitSourceChange(appMain); // unchanged pre-run save on workspace volume (mtime 9000, same version)
			await workflow.publishDiagnostics(app, rootDiag, startLaggingTemp);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			// Per-volume baseline clocks (`clocksByDev`) on an uncovered path (`scanComplete = false`):
			// primary clock is `1300` (`dev: 1`), while `dev: 2` has clock `2500`; an uncovered change on `dev: 2` with
			// `mtime = 2400 <= 2500` preserves diagnostics (even though `2400 > 1300`), whereas `mtime = 2501 > 2500` drops!
			now = 1300;
			customClocksByDev = new Map<number, number>([[1, 1300], [2, 2500]]);
			scanComplete = false;
			const volUncovered = `${app}${sep}UncoveredVol2.tz`;
			const startVolClock = await workflow.begin([app]);
			stats.set(volUncovered, { mtimeMs: 2400, ctimeMs: 2400, dev: 2 });
			await emitSourceChange(volUncovered);
			await workflow.publishDiagnostics(app, rootDiag, startVolClock);
			assert.equal(diagnostics.get(appMain)?.length, 1, 'uncovered file on dev=2 with mtime 2400 <= devClock 2500 must preserve');
			stats.set(volUncovered, { mtimeMs: 2501, ctimeMs: 2501, dev: 2 });
			await emitSourceChange(volUncovered);
			assert.equal(diagnostics.get(appMain), undefined, 'uncovered file on dev=2 with mtime 2501 > devClock 2500 must clear');
			stats.delete(volUncovered);
			scanComplete = true;
			customClocksByDev = undefined;
			// Excluded `.scratch/example/Tsuzuri.toml` save/create/delete must NOT trigger background manifest refreshes:
			await settle();
			const beforeManifestReads = manifestReadCount;
			const excludedManifest = `${workspace}${sep}.scratch${sep}example${sep}Tsuzuri.toml`;
			stats.set(excludedManifest, { mtimeMs: 1300, ctimeMs: 1300 });
			await emitSourceCreate(excludedManifest);
			await emitSourceChange(excludedManifest);
			removalsWatcher.deleted.forEach(fn => fn({ fsPath: excludedManifest, scheme: 'file' }));
			await settle();
			assert.equal(manifestReadCount, beforeManifestReads, 'excluded .scratch/example/Tsuzuri.toml must not re-read tracked manifests');
			stats.delete(excludedManifest);
			// Selected-only manifest refresh on the run path: running `[app]` alone must NOT re-read `peerToml`:
			manifestReadPaths.length = 0;
			const singleAppRun = await workflow.begin([app]);
			workflow.endRun(singleAppRun);
			assert.equal(manifestReadPaths.includes(peerToml.toLowerCase()), false, 'running [app] must not re-read unrelated peerToml');
			// Post-start rewrite of a previously indexed file outside a new scan's coverage (`scanComplete = false`) keeping
			// an older mtime (`800 < 1300`) still invalidates via verified boundary version:
			now = 1300;
			stats.set(appMain, { mtimeMs: 800, ctimeMs: 800, size: 10 });
			versions.set(appMain.toLowerCase(), 'v-cov-before');
			const covSeed = await workflow.begin([app]);
			workflow.endRun(covSeed);
			scanComplete = false;
			const uncoveredRewriteRun = await workflow.begin([app]); // `appMain` is NOT in `rootSnapshot`, only in `saveBoundary`!
			versions.set(appMain.toLowerCase(), 'v-cov-after'); // same mtime `800 <= 1300`, changed content!
			await emitSourceChange(appMain);
			await workflow.publishDiagnostics(app, rootDiag, uncoveredRewriteRun);
			workflow.endRun(uncoveredRewriteRun);
			assert.equal(diagnostics.get(appMain), undefined, 'rewrite of indexed file outside snapshot coverage must drop diagnostics');
			scanComplete = true;
			// Windows same-size rewrite restoring `mtimeMs` while advancing `ctimeMs`:
			// (i) before `markStart`: `ctimeMs` change triggers digest re-read at `markStart`, preserving valid diagnostics;
			// (ii) after `markStart`: digest differs from `confirmedStartVersions`, dropping stale diagnostics:
			stats.set(appMain, { mtimeMs: 800, ctimeMs: 800, size: 10 });
			versions.set(appMain.toLowerCase(), 'v-win-base');
			const winBaseSeed = await workflow.begin([app]);
			workflow.endRun(winBaseSeed);
			stats.set(appMain, { mtimeMs: 800, ctimeMs: 1250, size: 10 }); // restored `mtimeMs = 800`, updated `ctimeMs = 1250 <= 1300`
			versions.set(appMain.toLowerCase(), 'v-win-premark');
			const winPreMark = workflow.markStart([app]);
			const winPrePrep = await workflow.prepare([app], winPreMark);
			await emitSourceChange(appMain); // delayed notification for pre-`markStart` restored-mtime rewrite
			await workflow.publishDiagnostics(app, rootDiag, winPrePrep);
			workflow.endRun(winPrePrep);
			assert.equal(diagnostics.get(appMain)?.length, 1, 'pre-markStart restored-mtime rewrite with newer ctimeMs must preserve diagnostics');
			diagnostics.delete(appMain);
			const winPostReach = deferred();
			const winPostResume = deferred();
			pauseListFor = app;
			pausedListReached = winPostReach.resolve;
			pausedListResume = winPostResume.promise;
			const winPostMark = workflow.markStart([app]);
			const winPostPrep = workflow.prepare([app], winPostMark);
			await winPostReach.promise;
			stats.set(appMain, { mtimeMs: 800, ctimeMs: 1300, size: 10 });
			versions.set(appMain.toLowerCase(), 'v-win-postmark');
			await emitSourceChange(appMain);
			winPostResume.resolve();
			const winPostStart = await winPostPrep;
			await workflow.publishDiagnostics(app, rootDiag, winPostStart);
			workflow.endRun(winPostStart);
			assert.equal(diagnostics.get(appMain), undefined, 'post-markStart restored-mtime rewrite must drop diagnostics');
			// Idle same-size restored-`mtime` rewrite advancing `ctimeMs` on a fresh workflow (no active run, no shown snapshot)
			// must NOT call `fileVersion` during the idle event AND must NOT pair the stale digest with the new `ctimeMs`:
			{
				const idleWatchers: WatcherStub[] = [];
				const idleDiags = new Map<string, unknown[]>();
				let idleFileVersionCalls = 0;
				const loadedIdle = load('workflow', {
					vscode: {
						...vscodeStub,
						languages: {
							createDiagnosticCollection: () => ({
								set: (uri: Uri, items: unknown[]) => idleDiags.set(uri.fsPath, items),
								delete: (uri: Uri) => idleDiags.delete(uri.fsPath),
								clear: () => idleDiags.clear(),
								dispose: () => {},
							}),
							getDiagnostics: () => [],
						},
						workspace: {
							...vscodeStub.workspace,
							createFileSystemWatcher: (pattern: unknown) => {
								const w: WatcherStub = { pattern, created: [], changed: [], deleted: [], dispose() {} };
								idleWatchers.push(w);
								return {
									onDidCreate: (fn: (uri: Uri) => void) => { w.created.push(fn); return { dispose() {} }; },
									onDidChange: (fn: (uri: Uri) => void) => { w.changed.push(fn); return { dispose() {} }; },
									onDidDelete: (fn: (uri: Uri) => void) => { w.deleted.push(fn); return { dispose() {} }; },
									dispose: () => {},
								};
							},
						},
					},
					'./core': core,
					'./toolchain': { runCompiler: async () => passed, toolchain: async () => ({ compiler: 'tsuzuri', root: '.', env: {} }) },
				}, { setTimeout, clearTimeout });
				const idleWf = loadedIdle.registerWorkflow(
					{ subscriptions, extensionUri: { fsPath: workspace, scheme: 'file' }, asAbsolutePath: (p: string) => p },
					{ appendLine() {}, append() {}, show() {} },
					{
						platform,
						now: () => now,
						statFile: async (target: string) => {
							const entry = stats.get(target);
							if (entry instanceof Error) { throw entry; }
							if (!entry) { throw Object.assign(new Error('missing'), { code: 'ENOENT' }); }
							return entry;
						},
						fileVersion: (target: string) => {
							idleFileVersionCalls++;
							return versions.get(target.toLowerCase()) ?? 'v1';
						},
						readManifest: (manifestPath: string) => manifests.get(manifestPath.toLowerCase()),
						listFiles: async (base: string) => ({
							files: [...stats.entries()]
								.filter(([file, value]) => !(value instanceof Error) && core.inRoot(base, file, platform) && core.projectFile(file))
								.map(([file]) => file),
							complete: true,
						}),
					},
				);
				await idleWf.ready();
				const idleSources = idleWatchers.find(w => typeof w.pattern === 'string' && w.pattern.includes('{*.tz'))!;
				stats.set(appMain, { mtimeMs: 800, ctimeMs: 800, size: 10 });
				versions.set(appMain.toLowerCase(), 'v-idle-old');
				const idleSeed = await idleWf.begin([app]);
				idleWf.endRun(idleSeed);
				idleFileVersionCalls = 0;
				stats.set(appMain, { mtimeMs: 800, ctimeMs: 1290, size: 10 });
				versions.set(appMain.toLowerCase(), 'v-idle-new');
				idleSources.changed.forEach(fn => fn({ fsPath: appMain, scheme: 'file' }));
				await idleWf.ready();
				assert.equal(idleFileVersionCalls, 0, 'idle watcher notification must skip fileVersion hashing');
				const afterIdleMark = idleWf.markStart([app]);
				const afterIdleStart = await idleWf.prepare([app], afterIdleMark);
				idleSources.changed.forEach(fn => fn({ fsPath: appMain, scheme: 'file' }));
				await idleWf.ready();
				await idleWf.publishDiagnostics(app, rootDiag, afterIdleStart);
				idleWf.endRun(afterIdleStart);
				assert.equal(idleDiags.get(appMain)?.length, 1, 'idle restored-mtime rewrite must not cache stale digest with new ctimeMs');
			}
			// Stalled manifest read during `prepare` resolves immediately when `AbortSignal` aborts:
			const stallManReach = deferred();
			const stallManNever = deferred();
			pauseManifestFor = appToml;
			pauseManifestReached = stallManReach.resolve;
			pauseManifestWait = stallManNever.promise;
			const manAbort = new AbortController();
			const stalledManPrep = workflow.begin([app], manAbort.signal);
			await stallManReach.promise;
			manAbort.abort();
			const abortedManStart = await stalledManPrep;
			workflow.endRun(abortedManStart);
			stallManNever.resolve();
			await settle();
			// Rejected operation inside `waitForValueWithSignal` propagates the rejection directly to `prepare`:
			rejectManifestOnce = new Error('manifest-io-boom');
			await assert.rejects(workflow.begin([app], new AbortController().signal), /manifest-io-boom/);
			await settle();
			// `pruneRoots` untracks a confirmed-stale root (`app/.scratch/example`) while preserving active Testing roots AND
			// valid Debug Project roots that still contain sources:
			const retiredScratchRoot = `${app}${sep}.scratch${sep}example`;
			const retiredScratchSrc = `${retiredScratchRoot}${sep}Main.tz`;
			const debugOnlyNestedRoot = `${workspace}${sep}debug-only-nested`;
			const debugOnlyMain = `${debugOnlyNestedRoot}${sep}Main.tz`;
			stats.set(retiredScratchSrc, { mtimeMs: 1000, ctimeMs: 1000 });
			stats.set(debugOnlyMain, { mtimeMs: 1000, ctimeMs: 1000 });
			const retiredRun = await workflow.begin([retiredScratchRoot]);
			workflow.endRun(retiredRun);
			const debugOnlyRun = await workflow.begin([debugOnlyNestedRoot]);
			const debugOnlyDiag = `${JSON.stringify({ severity: 'error', code: 'E2006', message: 'failed', path: debugOnlyMain, span: { start: 0, end: 1 } })}\n`;
			await workflow.publishDiagnostics(debugOnlyNestedRoot, debugOnlyDiag, debugOnlyRun);
			workflow.endRun(debugOnlyRun);
			assert.equal(diagnostics.get(debugOnlyMain)?.length, 1);
			stats.delete(retiredScratchSrc);
			await workflow.pruneRoots([retiredScratchRoot], new Set([app, peerApp]));
			assert.equal(diagnostics.get(debugOnlyMain)?.length, 1, 'valid Debug Project root must remain tracked across pruneRoots');
			const extAfterPrune = await workflow.begin([app]);
			await workflow.publishDiagnostics(app, externalDiag, extAfterPrune);
			workflow.endRun(extAfterPrune);
			assert.equal(diagnostics.get(libCalc)?.length, 1);
			stats.set(retiredScratchSrc, { mtimeMs: 2000, ctimeMs: 2000 });
			await emitSourceChange(retiredScratchSrc);
			assert.equal(diagnostics.get(libCalc)?.length, 1, 'retired scratch root must not clear external diagnostics after pruneRoots');
			stats.delete(retiredScratchSrc);
			stats.delete(debugOnlyMain);
			diagnostics.delete(debugOnlyMain);
			diagnostics.delete(libCalc);
			now = 1015;
			diagnostics.delete(appMain);

			// 1b-per-root-excl. If `peerApp` depends on `../app/.deps/peeronly` while `app` does NOT, writes under
			//                   `app/.deps/peeronly` do NOT clear or drop `app`'s local diagnostics, yet DO clear `peerApp`'s
			//                   external diagnostics. Also verify a root opened at a path containing `.tsuzuri` above the root!
			const peerOnlyDep = `${app}${sep}.deps${sep}peeronly`;
			const peerOnlyCalc = `${peerOnlyDep}${sep}Calc.tz`;
			manifests.set(peerToml.toLowerCase(), '[package]\nname = "peer"\nversion = "0.1.0"\n\n[dependencies]\nlib = { path = "../lib" }\npeeronly = { path = "../app/.deps/peeronly" }\n');
			stats.set(peerOnlyCalc, { mtimeMs: 1000, ctimeMs: 1000 });
			const startAppAndPeer = await workflow.begin([app, peerApp]);
			await workflow.publishDiagnostics(app, rootDiag, startAppAndPeer);
			await workflow.publishDiagnostics(peerApp, externalDiag, startAppAndPeer);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			assert.equal(diagnostics.get(libCalc)?.length, 1);
			stats.set(peerOnlyCalc, { mtimeMs: 1200, ctimeMs: 1200 });
			await emitSourceChange(peerOnlyCalc);
			assert.equal(diagnostics.get(appMain)?.length, 1); // `app` ignores `.deps/peeronly`!
			assert.equal(diagnostics.get(libCalc), undefined); // `peerApp`'s external result IS cleared!
			// Also verify `EACCES` stat error AND deletion under `app/.deps/peeronly` leave `app`'s local diagnostics intact:
			stats.set(peerOnlyCalc, Object.assign(new Error('denied'), { code: 'EACCES' }));
			await emitSourceChange(peerOnlyCalc);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			stats.delete(peerOnlyCalc);
			const appWatcherPeerOnly = watchers.find(w => typeof w.pattern === 'object' && w.pattern !== null && (w.pattern as { base?: string }).base === app)!;
			appWatcherPeerOnly.deleted.forEach(fn => fn({ fsPath: peerOnlyCalc, scheme: 'file' }));
			removalsWatcher.deleted.forEach(fn => fn({ fsPath: peerOnlyCalc, scheme: 'file' }));
			await settle();
			assert.equal(diagnostics.get(appMain)?.length, 1);
			// Verify `onDidChange` (not only `onDidCreate`) on a file absent from the snapshot clears diagnostics, and
			// duplicate deletion notifications across watchers do NOT drop a new run started between the two callbacks!
			const appChangedAbsent = `${app}${sep}AbsentReportedAsChange.tz`;
			stats.set(appChangedAbsent, { mtimeMs: 500, ctimeMs: 1250 });
			await emitSourceChange(appChangedAbsent);
			assert.equal(diagnostics.get(appMain), undefined);
			stats.delete(appChangedAbsent);
			appWatcherPeerOnly.deleted.forEach(fn => fn({ fsPath: appChangedAbsent, scheme: 'file' }));
			await settle();
			const startBetweenDeletes = await workflow.begin([app]);
			removalsWatcher.deleted.forEach(fn => fn({ fsPath: appChangedAbsent, scheme: 'file' }));
			await settle();
			await workflow.publishDiagnostics(app, rootDiag, startBetweenDeletes);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			diagnostics.delete(appMain);
			manifests.set(peerToml.toLowerCase(), '[package]\nname = "peer"\nversion = "0.1.0"\n\n[dependencies]\nlib = { path = "../lib" }\n');
			const rootUnderTsuzuriDir = platform === 'win32' ? 'c:\\work\\.tsuzuri\\proj' : '/work/.tsuzuri/proj';
			const rootUnderTsuzuriMain = `${rootUnderTsuzuriDir}${sep}Main.tz`;
			const rootUnderTsuzuriMoved = `${rootUnderTsuzuriDir}${sep}Moved.tz`;
			stats.set(rootUnderTsuzuriMain, { mtimeMs: 1000, ctimeMs: 1000 });
			const startUnderTsuzuri = await workflow.begin([rootUnderTsuzuriDir]);
			const underDiag = `${JSON.stringify({ severity: 'error', code: 'E2006', message: 'failed', path: rootUnderTsuzuriMain, span: { start: 0, end: 1 } })}\n`;
			await workflow.publishDiagnostics(rootUnderTsuzuriDir, underDiag, startUnderTsuzuri);
			assert.equal(diagnostics.get(rootUnderTsuzuriMain)?.length, 1);
			stats.set(rootUnderTsuzuriMoved, { mtimeMs: 500, ctimeMs: 1200 });
			const underWatcher = watchers.find(w => typeof w.pattern === 'object' && w.pattern !== null && (w.pattern as { base?: string }).base === rootUnderTsuzuriDir)!;
			underWatcher.created.forEach(fn => fn({ fsPath: rootUnderTsuzuriMoved, scheme: 'file' }));
			await settle();
			assert.equal(diagnostics.get(rootUnderTsuzuriMain), undefined);

			// 1c. Starting `begin([app])` after an old-mtime source moves into `app` (before `onDidCreate` arrives) must NOT
			//     hide the move from `peerApp`'s existing external diagnostics when the delayed `onDidCreate` arrives; and
			//     pausing `begin`'s directory read establishes membership before the compiler starts while still clearing
			//     earlier shown diagnostics during the pause.
			const appMovedCross = `${app}${sep}MovedCross.tz`;
			const startPeer = await workflow.begin([peerApp]);
			await workflow.publishDiagnostics(peerApp, externalDiag, startPeer);
			assert.equal(diagnostics.get(libCalc)?.length, 1);
			const reached = deferred();
			const resume = deferred();
			pauseListFor = app;
			pausedListReached = reached.resolve;
			pausedListResume = resume.promise;
			const pendingBegin = workflow.begin([app]);
			await reached.promise;
			stats.set(appMovedCross, { mtimeMs: 500, ctimeMs: 1350 });
			await emitSourceCreate(appMovedCross);
			assert.equal(diagnostics.get(libCalc), undefined);
			resume.resolve();
			await pendingBegin;

			// 1d. Delayed pre-run creation AFTER initial activation: both a new in-root file and a new sibling file saved on
			//     disk BEFORE `begin([app])` (`mtimeMs <= started`) survive delayed `onDidCreate` during AND after publish;
			//     a root without external dependencies (`lib`) skips scanning `workspace`; sibling `Tsuzuri.toml` / `Tsuzuri.lock`
			//     baselines survive delayed pre-run saves; AND a post-start sibling write advancing mtime from an older value
			//     up to `boundaryTime` (`900 -> 1400`) clears/drops external diagnostics while a pre-run save already at `1400` survives!
			listedBases.length = 0;
			await workflow.begin([`${workspace}${sep}lib`]);
			assert.ok(!listedBases.some(b => b.toLowerCase() === workspace.toLowerCase()), 'root without external deps must not scan workspace');
			const peerLock = `${workspace}${sep}peer${sep}Tsuzuri.lock`;
			const siblingSameTick = `${workspace}${sep}other${sep}SameTickSibling.tz`;
			stats.set(peerLock, { mtimeMs: 1000, ctimeMs: 1000 });
			stats.set(siblingSameTick, { mtimeMs: 900, ctimeMs: 900 });
			now = 1400;
			const preRootCreated = `${app}${sep}PreCreated.tz`;
			const preSiblingCreated = `${workspace}${sep}other${sep}PreSibling.tz`;
			stats.set(preRootCreated, { mtimeMs: 1400.625, ctimeMs: 1400.625 });
			stats.set(preSiblingCreated, { mtimeMs: 1400.625, ctimeMs: 1400.625 });
			const startPreCreated = await workflow.begin([app]);
			await emitSourceCreate(preRootCreated);
			await emitSourceCreate(preSiblingCreated);
			await emitSourceChange(peerToml);
			await emitSourceChange(peerLock);
			await workflow.publishDiagnostics(app, externalDiag, startPreCreated);
			assert.equal(diagnostics.get(libCalc)?.length, 1);
			await emitSourceCreate(preRootCreated);
			await emitSourceCreate(preSiblingCreated);
			await emitSourceChange(peerToml);
			await emitSourceChange(peerLock);
			assert.equal(diagnostics.get(libCalc)?.length, 1);
			// Post-start sibling write advancing mtime from 900 -> 1400 (`=== boundaryTime`) clears shown external diagnostic:
			versions.set(siblingSameTick.toLowerCase(), 'v2');
			stats.set(siblingSameTick, { mtimeMs: 1400.4, ctimeMs: 1400.4 });
			await emitSourceChange(siblingSameTick);
			assert.equal(diagnostics.get(libCalc), undefined);
			// Also verify that a delayed missing-path `onDidChange` does NOT clear `activeDeletedPaths` and that if a file is
			// unlinked right after `listFiles` lists it (`statFile` throws `ENOENT`), a second watcher's duplicate delete is ignored:
			const unlinkedMidScan = `${app}${sep}UnlinkedMidScan.tz`;
			const appRootW = watchers.find(w => typeof w.pattern === 'object' && w.pattern !== null && (w.pattern as { base?: string }).base === app)!;
			appRootW.deleted.forEach(fn => fn({ fsPath: unlinkedMidScan, scheme: 'file' }));
			await settle();
			await emitSourceChange(unlinkedMidScan); // missing-path change must NOT clear deletion marker!
			extraListedFiles = [unlinkedMidScan]; // listed by `readdir`, yet `statFile` throws `ENOENT`
			const startAfterMidScanDelete = await workflow.begin([app]);
			extraListedFiles = [];
			removalsWatcher.deleted.forEach(fn => fn({ fsPath: unlinkedMidScan, scheme: 'file' }));
			await settle();
			await workflow.publishDiagnostics(app, rootDiag, startAfterMidScanDelete);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			diagnostics.delete(appMain);

			// 1e. Per-directory scan coverage: even if an unrelated sibling subtree is omitted from `scannedDirs`, create
			//     detection in completed `app` still catches an old-mtime move into `app`.
			customScannedDirs = [app];
			const startPerDir = await workflow.begin([app]);
			const appMovedPartial = `${app}${sep}MovedPartial.tz`;
			stats.set(appMovedPartial, { mtimeMs: 500, ctimeMs: 1450 });
			await emitSourceCreate(appMovedPartial);
			await workflow.publishDiagnostics(app, rootDiag, startPerDir);
			assert.equal(diagnostics.get(appMain), undefined);
			customScannedDirs = undefined;

			const start2 = await workflow.begin([app]);
			stats.set(otherMain, { mtimeMs: 1015.2, ctimeMs: 3500.9 });
			await emitSourceChange(otherMain);
			await workflow.publishDiagnostics(app, externalDiag, start2);
			if (platform === 'win32') {
				assert.equal(diagnostics.get(libCalc)?.length, 1);
			} else {
				assert.equal(diagnostics.get(libCalc), undefined);
			}

			// 2. Delayed watcher event for an already-deleted file (`ENOENT`) and for an ignored `.tsuzuri/` file:
			//    neither fabricates `now` to drop or clear an external result.
			now = 4000;
			const start3 = await workflow.begin([app]);
			await emitSourceChange(`${workspace}${sep}deleted${sep}Gone.tz`);
			stats.set(hiddenToml, { mtimeMs: 9999, ctimeMs: 9999 });
			await emitSourceChange(hiddenToml);
			await workflow.publishDiagnostics(app, externalDiag, start3);
			assert.equal(diagnostics.get(libCalc)?.length, 1);
			assert.ok(workflow.trace.some((line: string) => line.includes('stat-missing') && line.includes('Gone.tz')));

			// 3. Explicit dependencies under dot-prefixed folders (`ws/.deps/lib` and nested `app/.deps/nested`) are NOT
			//    excluded: disk edits to either clear shown diagnostics properly.
			stats.set(explicitSiblingCalc, { mtimeMs: 4050, ctimeMs: 4050 });
			await emitSourceChange(explicitSiblingCalc);
			assert.equal(diagnostics.get(libCalc), undefined);
			assert.ok(workflow.trace.some((line: string) => line.includes('clear') && line.includes('write-outside') && line.includes('Calc.tz')));

			now = 4100;
			const startNested = await workflow.begin([app]);
			await workflow.publishDiagnostics(app, rootDiag, startNested);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			stats.set(explicitNestedCalc, { mtimeMs: 4150, ctimeMs: 4150 });
			await emitRootWrite(explicitNestedCalc, 'changed');
			assert.equal(diagnostics.get(appMain), undefined);

			// 3b. Deleting `app/.deps/nested` clears BOTH `app`'s root-local diagnostics AND `peerApp`'s external diagnostics
			//     regardless of whether `removals` or `app`'s root watcher fires first (even after `Tsuzuri.toml` is gone).
			for (const rootFirst of [true, false]) {
				now += 100;
				stats.set(`${explicitNestedDep}${sep}Tsuzuri.toml`, { mtimeMs: now, ctimeMs: now });
				stats.set(explicitNestedCalc, { mtimeMs: now, ctimeMs: now });
				await emitRootWrite(explicitNestedCalc, 'created');
				now += 10;
				const startBoth = await workflow.begin([app, peerApp]);
				await workflow.publishDiagnostics(app, rootDiag, startBoth);
				await workflow.publishDiagnostics(peerApp, externalDiag, startBoth);
				assert.equal(diagnostics.get(appMain)?.length, 1);
				assert.equal(diagnostics.get(libCalc)?.length, 1);
				stats.delete(`${explicitNestedDep}${sep}Tsuzuri.toml`);
				stats.delete(explicitNestedCalc);
				const rootWatcher = watchers.find(w => typeof w.pattern === 'object' && w.pattern !== null && (w.pattern as { base?: string }).base === app)!;
				const first = rootFirst ? rootWatcher.deleted : removalsWatcher.deleted;
				const second = rootFirst ? removalsWatcher.deleted : rootWatcher.deleted;
				first.forEach(fn => fn({ fsPath: explicitNestedDep, scheme: 'file' }));
				second.forEach(fn => fn({ fsPath: explicitNestedDep, scheme: 'file' }));
				await settle();
				assert.equal(diagnostics.get(appMain), undefined, `rootFirst=${rootFirst}`);
				assert.equal(diagnostics.get(libCalc), undefined, `rootFirst=${rootFirst}`);
			}

			// 3c. When an external root's membership scan is incomplete (`complete === false`), a delayed pre-run `onDidCreate`
			//     on an unvisited existing source (`mtimeMs <= started`) is NOT misclassified as a newly created file.
			now = 4600;
			scanComplete = false;
			const externalIncompleteRoot = platform === 'win32' ? 'c:\\ext\\app' : '/ext/app';
			const externalIncompleteMain = `${externalIncompleteRoot}${sep}Main.tz`;
			stats.set(externalIncompleteMain, { mtimeMs: 4600, ctimeMs: 4600 });
			const startIncomplete = await workflow.begin([externalIncompleteRoot]);
			const extWatcher = watchers.find(w => typeof w.pattern === 'object' && w.pattern !== null && (w.pattern as { base?: string }).base === externalIncompleteRoot)!;
			extWatcher.created.forEach(fn => fn({ fsPath: externalIncompleteMain, scheme: 'file' }));
			await settle();
			const extDiag = `${JSON.stringify({ severity: 'error', code: 'E2006', message: 'failed', path: externalIncompleteMain, span: { start: 0, end: 1 } })}\n`;
			await workflow.publishDiagnostics(externalIncompleteRoot, extDiag, startIncomplete);
			assert.equal(diagnostics.get(externalIncompleteMain)?.length, 1);
			// Also verify on Windows (`win32`): when workspace snapshot hit scan limits (`scanComplete = false`), a delayed
			// outside-root `onDidCreate` with `mtimeMs <= started` does NOT suppress valid external diagnostics, whereas a
			// `create` at a previously-deleted path (`wasTombstonedBeforeCreate`) DOES count as a change:
			const startIncompleteExt = await workflow.begin([app]);
			const uncoveredOldSibling = `${workspace}${sep}other${sep}UncoveredOld.tz`;
			stats.set(uncoveredOldSibling, { mtimeMs: 4600, ctimeMs: 4600 });
			await emitSourceCreate(uncoveredOldSibling);
			await workflow.publishDiagnostics(app, externalDiag, startIncompleteExt);
			assert.equal(diagnostics.get(libCalc)?.length, 1, 'delayed pre-run create beyond scan limit must preserve external diagnostic');
			await emitSourceCreate(uncoveredOldSibling);
			assert.equal(diagnostics.get(libCalc)?.length, 1);
			const recreatedAfterDel = `${workspace}${sep}other${sep}RecreatedOld.tz`;
			removalsWatcher.deleted.forEach(fn => fn({ fsPath: recreatedAfterDel, scheme: 'file' }));
			await settle();
			const startBeforeRecreate = await workflow.begin([app]);
			await workflow.publishDiagnostics(app, externalDiag, startBeforeRecreate);
			assert.equal(diagnostics.get(libCalc)?.length, 1);
			stats.set(recreatedAfterDel, { mtimeMs: 4500, ctimeMs: 4500 });
			// Fire `removalsWatcher.created` first (resolving `confirmCreatedPath`) before `sourceWatcher.created`:
			removalsWatcher.created.forEach(fn => fn({ fsPath: recreatedAfterDel, scheme: 'file' }));
			await settle();
			await emitSourceCreate(recreatedAfterDel);
			assert.equal(diagnostics.get(libCalc), undefined, 'old-mtime create at tombstoned path must clear external diagnostic even after removals.onDidCreate');
			scanComplete = true;

			// 3c-budget. Concurrent 8-way fingerprinting reserves bytes upfront so total bytes read never exceeds 64 MiB;
			//            recently-saved files (`>= started`) are prioritized ahead of cold files so pre-run saves receive full
			//            SHA-256 hashes and preserve valid diagnostics, while budget-skipped (`unhashedFiles`) entries invalidate
			//            conservatively rather than trusting partial matches!
			now = 4620;
			let concurrentBytesCharged = 0;
			const bigFiles: string[] = [];
			const tenMiB = 10 * 1024 * 1024;
			for (let idx = 0; idx < 8; idx++) {
				const bf = `${app}${sep}Big${idx}.tz`;
				bigFiles.push(bf);
				stats.set(bf, { mtimeMs: 1000, ctimeMs: 1000, size: tenMiB });
			}
			const recentSaved = `${app}${sep}RecentSaved.tz`;
			stats.set(recentSaved, { mtimeMs: 4620.25, ctimeMs: 4620.25, size: 1024 });
			const startBudget = await workflow.begin([app]);
			for (const bf of bigFiles) {
				const bKey = platform === 'win32' ? bf.toLowerCase() : bf;
				if (!startBudget.rootSnapshot?.unhashedFiles.has(bKey)) {
					concurrentBytesCharged += tenMiB;
				}
			}
			assert.ok(concurrentBytesCharged <= 64 * 1024 * 1024, `expected <= 64 MiB charged, got ${concurrentBytesCharged}`);
			assert.ok(!startBudget.rootSnapshot?.unhashedFiles.has(platform === 'win32' ? recentSaved.toLowerCase() : recentSaved), 'boundary-tick saved file must be prioritized before cold files');
			const skippedFile = bigFiles.find(bf => startBudget.rootSnapshot?.unhashedFiles.has(platform === 'win32' ? bf.toLowerCase() : bf))!;
			assert.ok(skippedFile, 'at least two 10 MiB cold files must be skipped by the 64 MiB budget');
			await emitSourceChange(recentSaved); // prioritized full hash matches -> preserves valid diagnostics!
			await workflow.publishDiagnostics(app, rootDiag, startBudget);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			// Notification on budget-skipped (`unhashedFiles`) file conservatively clears diagnostics:
			await emitSourceChange(skippedFile);
			assert.equal(diagnostics.get(appMain), undefined);
			stats.delete(recentSaved);
			for (const bf of bigFiles) { stats.delete(bf); }

			// 3c-concurrent-runs & same-tick paused-prepare reconciliation:
			// (1) `prepare` on run A must not mutate a `WriteEventRecord` shared with concurrent run B (where a pre-`markStart`
			//     disk write preceded `markRunB` in tick `4635` while `baseVer.time < 4635`, preserving Run B's valid diagnostics);
			// (2) when `saveBoundary` already holds a version in the same tick (`baseVer.time === started === 4640`) and no editor
			//     edit occurred, a same-tick disk rewrite (`'v-pre4640' -> 'v-post4640'`) observed during paused `prepare` drops
			//     stale diagnostics, whereas a delayed pre-run save with matching digest preserves them!
			now = 4630;
			const markRunA = workflow.markStart([app]);
			now = 4635;
			stats.set(appMain, { mtimeMs: 4635, ctimeMs: 4635 });
			versions.set(appMain.toLowerCase(), 'v-run-b');
			const markRunB = workflow.markStart([app]); // started AFTER the 4635 write!
			await emitSourceChange(appMain); // notification arrives while BOTH Run A and Run B are in-flight before `prepare`
			const prepRunA = await workflow.prepare([app], markRunA);
			const prepRunB = await workflow.prepare([app], markRunB);
			await workflow.publishDiagnostics(app, rootDiag, prepRunA);
			assert.equal(diagnostics.get(appMain), undefined, 'Run A started before 4635 save and must drop');
			await workflow.publishDiagnostics(app, rootDiag, prepRunB);
			assert.equal(diagnostics.get(appMain)?.length, 1, 'Run B started at 4635 save and must preserve diagnostics');
			workflow.endRun(prepRunA);
			workflow.endRun(prepRunB);
			diagnostics.delete(appMain);

			// Paused-prepare same-tick test:
			// (a) delayed pre-run save at `4640 === started` (already saved before `markStart`) preserves diagnostics;
			// (b) same-tick disk rewrite after `markStart` during paused `prepare` (`4640 === started`, version changed from `saveBoundary`) drops!
			now = 4640;
			stats.set(appMain, { mtimeMs: 4640, ctimeMs: 4640 });
			versions.set(appMain.toLowerCase(), 'v-pre4640');
			await emitSourceChange(appMain); // `liveVersions` records `'v-pre4640'` at `4640`
			const preSaveReach = deferred();
			const preSaveResume = deferred();
			pauseListFor = app;
			pausedListReached = preSaveReach.resolve;
			pausedListResume = preSaveResume.promise;
			const preSaveMark = workflow.markStart([app]);
			const preSavePrep = workflow.prepare([app], preSaveMark);
			await preSaveReach.promise;
			await emitSourceChange(appMain); // delayed duplicate notification for unchanged `'v-pre4640'` during paused `prepare`
			preSaveResume.resolve();
			const preSaveStart = await preSavePrep;
			await workflow.publishDiagnostics(app, rootDiag, preSaveStart);
			workflow.endRun(preSaveStart);
			assert.equal(diagnostics.get(appMain)?.length, 1, 'delayed pre-run save during paused prepare must preserve diagnostics');
			diagnostics.delete(appMain);

			const sameTickReach = deferred();
			const sameTickResume = deferred();
			pauseListFor = app;
			pausedListReached = sameTickReach.resolve;
			pausedListResume = sameTickResume.promise;
			const sameTickMark = workflow.markStart([app]); // `saveBoundary` has `'v-pre4640'` at `4640`
			const sameTickPrep = workflow.prepare([app], sameTickMark);
			await sameTickReach.promise;
			// Same-tick disk rewrite (`mtimeMs === 4640 === started`, digest changed to `'v-post4640'`) before fingerprinting:
			versions.set(appMain.toLowerCase(), 'v-post4640');
			await emitSourceChange(appMain);
			sameTickResume.resolve();
			const sameTickStart = await sameTickPrep;
			await workflow.publishDiagnostics(app, rootDiag, sameTickStart);
			workflow.endRun(sameTickStart);
			assert.equal(diagnostics.get(appMain), undefined, 'same-tick disk rewrite during paused prepare must drop stale diagnostics');
			// Editor edit (`editedKeys`) followed by pre-`markStart` `saveAll` in the same tick `4640` preserves diagnostics:
			docListeners.forEach(fn => fn({ document: { uri: { fsPath: appMain, scheme: 'file' } }, contentChanges: [{}] }));
			versions.set(appMain.toLowerCase(), 'v-editorsave4640');
			const editorSaveMark = workflow.markStart([app]);
			await emitSourceChange(appMain);
			const editorSaveStart = await workflow.prepare([app], editorSaveMark);
			await workflow.publishDiagnostics(app, rootDiag, editorSaveStart);
			workflow.endRun(editorSaveStart);
			assert.equal(diagnostics.get(appMain)?.length, 1, 'pre-run editor saveAll in same tick must preserve diagnostics');
			diagnostics.delete(appMain);

			// 3c-unverified-create. An unverified `onDidCreate` for a missing path must NOT clear tombstone deduplication, so a
			//                       duplicate `onDidDelete` from the other watcher does not clear a newer run's diagnostics.
			const ghostDup = `${app}${sep}GhostDup.tz`;
			const appWatcherForGhost = watchers.find(w => typeof w.pattern === 'object' && w.pattern !== null && (w.pattern as { base?: string }).base === app)!;
			appWatcherForGhost.deleted.forEach(fn => fn({ fsPath: ghostDup, scheme: 'file' }));
			await settle();
			const startGhost = await workflow.begin([app]);
			await workflow.publishDiagnostics(app, rootDiag, startGhost);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			// Stale `onDidCreate` arrives while `ghostDup` still does NOT exist (`statFile` throws `ENOENT`):
			await emitSourceCreate(ghostDup);
			// Subsequent duplicate `onDidDelete` from `removalsWatcher` must stay deduplicated and keep diagnostics:
			removalsWatcher.deleted.forEach(fn => fn({ fsPath: ghostDup, scheme: 'file' }));
			await settle();
			assert.equal(diagnostics.get(appMain)?.length, 1);
			diagnostics.delete(appMain);

			// 3d. Deleting an ignored `.scratch` file inside an off-workspace external root does NOT clear another root's
			//     external diagnostics; Run All (`[peerApp, lib]`) still checks external deps per root; and removing a
			//     dependency from `Tsuzuri.toml` prunes `knownMembers` so later deletion under the dropped `.deps` folder
			//     does NOT clear a fresh run's diagnostics.
			const libRoot = `${workspace}${sep}lib`;
			const startRunAll = await workflow.begin([peerApp, libRoot]);
			await workflow.publishDiagnostics(peerApp, externalDiag, startRunAll);
			assert.equal(diagnostics.get(libCalc)?.length, 1);
			const extScratch = `${externalIncompleteRoot}${sep}.scratch${sep}ignored.txt`;
			extWatcher.deleted.forEach(fn => fn({ fsPath: extScratch, scheme: 'file' }));
			removalsWatcher.deleted.forEach(fn => fn({ fsPath: extScratch, scheme: 'file' }));
			await settle();
			assert.equal(diagnostics.get(libCalc)?.length, 1);
			const unselectedMove = `${workspace}${sep}other${sep}MovedRunAll.tz`;
			stats.set(unselectedMove, { mtimeMs: 500, ctimeMs: 4650 });
			await emitSourceCreate(unselectedMove);
			assert.equal(diagnostics.get(libCalc), undefined);

			now = 4700;
			stats.set(`${explicitNestedDep}${sep}Tsuzuri.toml`, { mtimeMs: 4700, ctimeMs: 4700 });
			stats.set(explicitNestedCalc, { mtimeMs: 4700, ctimeMs: 4700 });
			const startWithDep = await workflow.begin([app]);
			await workflow.publishDiagnostics(app, rootDiag, startWithDep);
			// Now `app` removes `nested` from its `Tsuzuri.toml`, and a fresh run publishes:
			manifests.set(appToml.toLowerCase(), '[package]\nname = "app"\nversion = "0.1.0"\n\n[dependencies]\nlib = { path = "../.deps/lib" }\n');
			const startWithoutDep = await workflow.begin([app]);
			await workflow.publishDiagnostics(app, rootDiag, startWithoutDep);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			stats.delete(`${explicitNestedDep}${sep}Tsuzuri.toml`);
			stats.delete(explicitNestedCalc);
			const appRootWatcher = watchers.find(w => typeof w.pattern === 'object' && w.pattern !== null && (w.pattern as { base?: string }).base === app)!;
			appRootWatcher.deleted.forEach(fn => fn({ fsPath: explicitNestedCalc, scheme: 'file' }));
			await settle();
			assert.equal(diagnostics.get(appMain)?.length, 1);
			manifests.set(appToml.toLowerCase(), '[package]\nname = "app"\nversion = "0.1.0"\n\n[dependencies]\nlib = { path = "../.deps/lib" }\nnested = { path = ".deps/nested" }\n');

			// 4. Non-missing stat error (`EACCES`) conservatively drops an in-flight run via epoch increment (`changed(...)`),
			//    while a subsequent run started in the SAME clock tick (`now = 5000`) publishes cleanly without waiting.
			now = 5000;
			const start4 = await workflow.begin([app]);
			stats.set(appMain, Object.assign(new Error('denied'), { code: 'EACCES' }));
			await emitSourceChange(appMain);
			await workflow.publishDiagnostics(app, rootDiag, start4);
			assert.equal(diagnostics.get(appMain), undefined);
			assert.ok(workflow.trace.some((line: string) => line.includes('stat-error') && line.includes('EACCES')));
			assert.ok(workflow.trace.some((line: string) => line.includes('drop') && line.includes('changed(')));
			stats.set(appMain, { mtimeMs: 5000, ctimeMs: 5000 });
			const start4After = await workflow.begin([app]);
			await workflow.publishDiagnostics(app, rootDiag, start4After);
			assert.equal(diagnostics.get(appMain)?.length, 1);
			assert.equal(outputLines.length, workflow.trace.length);
		} finally {
			subscriptions.forEach(item => item.dispose());
		}
	};
	await runScenario('win32');
	await runScenario('linux');

	// Verify the real async scanner (`scanProjectFilesAsync`) + real OS file-system clock probe (`clockNow` without `env.now`):
	// explicit dependencies under `.cache/lib` and sources under `node_modules` are included in the snapshot (and pruned
	// `.tsuzuri/` paths are treated as unknown rather than absent), so delayed pre-run `onDidCreate` events do NOT drop/clear.
	const tempDir = await mkdtemp(path.join(os.tmpdir(), 'tsuzuri-clock-test-'));
	const subscriptions: { dispose: () => void }[] = [];
	try {
		const { writeFile: fsWrite, stat: fsStat, lstat: fsLstat, readdir: fsReaddir, readFile: fsRead, unlink: fsUnlink, symlink: fsSymlink } = await import('node:fs/promises');
		const cacheDep = path.join(tempDir, '.cache', 'lib');
		const nodeMod = path.join(tempDir, 'node_modules', 'pkg');
		const prunedDir = path.join(tempDir, '.tsuzuri');
		const venvDir = path.join(tempDir, '.venv', 'lib');
		await mkdir(cacheDep, { recursive: true });
		await mkdir(nodeMod, { recursive: true });
		await mkdir(prunedDir, { recursive: true });
		await mkdir(venvDir, { recursive: true });
		await fsWrite(path.join(venvDir, 'Ignored.tz'), 'def ig :: i64 = 0\n');
		const probeTarget = path.join(tempDir, 'Main.tz');
		const cacheManifest = path.join(cacheDep, 'Tsuzuri.toml');
		const cacheCalc = path.join(cacheDep, 'Calc.tz');
		const nodeSource = path.join(nodeMod, 'Mod.tz');
		const prunedToml = path.join(prunedDir, 'state.toml');
		const rootManifest = path.join(tempDir, 'Tsuzuri.toml');
		await fsWrite(rootManifest, '[package]\nname = "root"\nversion = "0.1.0"\n\n[dependencies]\ncachelib = { path = ".cache/lib" }\n');
		await fsWrite(probeTarget, 'def x :: i64 = 1\n');
		await fsWrite(cacheManifest, '[package]\nname = "lib"\nversion = "0.1.0"\n');
		await fsWrite(cacheCalc, 'export def c :: i64 = 1\n');
		await fsWrite(nodeSource, 'def m :: i64 = 2\n');
		await fsWrite(prunedToml, 'cached = true\n');
		const realDiagnostics = new Map<string, unknown[]>();
		const realWatchers: WatcherStub[] = [];
		const vscodeReal = {
			Uri: { file: (fsPath: string): Uri => ({ fsPath, scheme: 'file' }), joinPath: (base: Uri, ...parts: string[]): Uri => ({ fsPath: path.join(base.fsPath, ...parts), scheme: 'file' }) },
			RelativePattern: class { constructor(public base: string, public pattern: string) {} },
			Range: class {
				start: { line: number; character: number };
				end: { line: number; character: number };
				constructor(sl: number, sc: number, el: number, ec: number) { this.start = { line: sl, character: sc }; this.end = { line: el, character: ec }; }
			},
			Diagnostic: class { constructor(public range: unknown, public message: string, public severity: number) {} },
			DiagnosticSeverity: { Error: 0, Warning: 1 },
			TaskScope: { Workspace: 1 }, TaskGroup: { Test: 1, Build: 2 }, TaskRevealKind: { Always: 1 }, TaskPanelKind: { Dedicated: 1 },
			DebugConfigurationProviderTriggerKind: { Dynamic: 2 },
			Disposable: class { constructor(private fn: () => void) {} dispose() { this.fn(); } },
			languages: {
				createDiagnosticCollection: () => ({
					set: (target: Uri, entries: unknown[]) => { realDiagnostics.set(target.fsPath, entries); },
					delete: (target: Uri) => { realDiagnostics.delete(target.fsPath); },
					dispose() {},
				}),
				getDiagnostics: () => [],
			},
			workspace: {
				workspaceFolders: [{ uri: { fsPath: tempDir, scheme: 'file' }, name: 'ws', index: 0 }],
				getWorkspaceFolder: (target: Uri) => core.inRoot(tempDir, target.fsPath) ? { uri: { fsPath: tempDir, scheme: 'file' } } : undefined,
				getConfiguration: () => ({ get: (_k: string, fallback: unknown) => fallback }),
				createFileSystemWatcher: (pattern: unknown) => {
					const watcher: WatcherStub = { pattern, created: [], changed: [], deleted: [], dispose() {} };
					realWatchers.push(watcher);
					return {
						onDidCreate: (fn: (uri: Uri) => void) => { watcher.created.push(fn); return { dispose() {} }; },
						onDidChange: (fn: (uri: Uri) => void) => { watcher.changed.push(fn); return { dispose() {} }; },
						onDidDelete: (fn: (uri: Uri) => void) => { watcher.deleted.push(fn); return { dispose() {} }; },
						dispose() {},
					};
				},
				onDidChangeWorkspaceFolders: () => ({ dispose() {} }),
				onDidChangeTextDocument: () => ({ dispose() {} }),
			},
			tasks: { registerTaskProvider: () => ({ dispose() {} }) },
			commands: { registerCommand: () => ({ dispose() {} }), executeCommand: async () => undefined },
			debug: { registerDebugConfigurationProvider: () => ({ dispose() {} }) },
			window: { showErrorMessage: async () => undefined },
			extensions: { getExtension: () => undefined, onDidChange: () => ({ dispose() {} }) },
		};
		const loaded = load('workflow', {
			vscode: vscodeReal,
			'./core': core,
			'./toolchain': { runCompiler: async () => passed, toolchain: async () => ({ compiler: 'tsuzuri', root: '.', env: {} }) },
		}, { setTimeout, clearTimeout });
		const workflow = loaded.registerWorkflow(
			{ subscriptions, extensionUri: { fsPath: tempDir, scheme: 'file' }, asAbsolutePath: (p: string) => p },
			{ appendLine() {}, append() {}, show() {} },
		);
		await workflow.ready();
		for (let sample = 0; sample < 3; sample++) {
			await fsWrite(probeTarget, `def x :: i64 = ${sample}\n`);
			const fileStamped = core.stampedFileTime(await fsStat(probeTarget));
			const sampledStart = await workflow.begin([tempDir]);
			assert.ok(sampledStart.started >= fileStamped, `sample ${sample}: expected started (${sampledStart.started}) >= fileStamped (${fileStamped})`);
		}
		const runStart = await workflow.begin([tempDir]);
		const realSources = realWatchers.find(w => typeof w.pattern === 'string' && w.pattern.includes('{*.tz'))!;
		for (const existingFile of [cacheCalc, nodeSource, prunedToml]) {
			realSources.created.forEach(fn => fn({ fsPath: existingFile, scheme: 'file' }));
		}
		await workflow.ready();
		const realDiag = `${JSON.stringify({ severity: 'error', code: 'E2006', message: 'failed', path: probeTarget, span: { start: 0, end: 1 } })}\n`;
		await workflow.publishDiagnostics(tempDir, realDiag, runStart);
		assert.equal(realDiagnostics.get(probeTarget)?.length, 1);
		// Clean runs (no diagnostics) clear shown state without retaining snapshots.
		const cleanStart = await workflow.begin([tempDir]);
		await workflow.publishDiagnostics(tempDir, '', cleanStart);
		assert.equal(realDiagnostics.get(probeTarget), undefined);
		const restoreStart = await workflow.begin([tempDir]);
		await workflow.publishDiagnostics(tempDir, realDiag, restoreStart);
		assert.equal(realDiagnostics.get(probeTarget)?.length, 1);
		// A post-run write to `.cache/lib/Calc.tz` (strictly newer real mtime/ctime) clears the diagnostic.
		await new Promise(resolve => setTimeout(resolve, 25));
		await fsWrite(cacheCalc, 'export def c :: i64 = 2\n');
		realSources.changed.forEach(fn => fn({ fsPath: cacheCalc, scheme: 'file' }));
		await until(() => realDiagnostics.get(probeTarget) === undefined, 'post-run edit in .cache/lib clears diagnostic');

		// Creating a brand-new explicit package `.newdeps/pkg/Tsuzuri.toml` and referencing it in `Tsuzuri.toml` AFTER the
		// initial scan refreshes allowed packages, so subsequent edits to `.newdeps/pkg/Dep.tz` clear shown diagnostics.
		const newDepDir = path.join(tempDir, '.newdeps', 'pkg');
		await mkdir(newDepDir, { recursive: true });
		const newDepToml = path.join(newDepDir, 'Tsuzuri.toml');
		const newDepSource = path.join(newDepDir, 'Dep.tz');
		await fsWrite(newDepToml, '[package]\nname = "pkg"\nversion = "0.1.0"\n');
		await fsWrite(newDepSource, 'export def d :: i64 = 1\n');
		await fsWrite(rootManifest, '[package]\nname = "root"\nversion = "0.1.0"\n\n[dependencies]\ncachelib = { path = ".cache/lib" }\npkg = { path = ".newdeps/pkg" }\n');
		realSources.created.forEach(fn => fn({ fsPath: newDepToml, scheme: 'file' }));
		realSources.created.forEach(fn => fn({ fsPath: newDepSource, scheme: 'file' }));
		realSources.changed.forEach(fn => fn({ fsPath: rootManifest, scheme: 'file' }));
		await workflow.ready();
		const runAfterNewDep = await workflow.begin([tempDir]);
		await workflow.ready();
		await workflow.publishDiagnostics(tempDir, realDiag, runAfterNewDep);
		assert.equal(realDiagnostics.get(probeTarget)?.length, 1);
		await new Promise(resolve => setTimeout(resolve, 25));
		await fsWrite(newDepSource, 'export def d :: i64 = 2\n');
		realSources.changed.forEach(fn => fn({ fsPath: newDepSource, scheme: 'file' }));
		await until(() => realDiagnostics.get(probeTarget) === undefined, 'post-run edit in newly created .newdeps/pkg clears diagnostic');

		// Same-size rewrite with restored old mtime (> 5s older than clock probe) without `fileVersion` override:
		// real `readFileVersion` content baseline in `versionsAtStart` catches the rewrite and clears the stale diagnostic.
		const { utimes } = await import('node:fs/promises');
		const oldMtimeWorkflow = loaded.registerWorkflow(
			{ subscriptions, extensionUri: { fsPath: tempDir, scheme: 'file' }, asAbsolutePath: (p: string) => p },
			{ appendLine() {}, append() {}, show() {} },
			{
				statFile: async (f: string) => {
					const s = await fsStat(f);
					return { mtimeMs: s.mtimeMs, ctimeMs: s.mtimeMs, size: s.size };
				},
			},
		);
		await oldMtimeWorkflow.ready();
		const oldTimeSec = Math.floor((Date.now() - 60_000) / 1000);
		await fsWrite(probeTarget, 'def x :: i64 = 1\n');
		await utimes(probeTarget, oldTimeSec, oldTimeSec);
		const winStart = await oldMtimeWorkflow.begin([tempDir]);
		await oldMtimeWorkflow.publishDiagnostics(tempDir, realDiag, winStart);
		assert.equal(realDiagnostics.get(probeTarget)?.length, 1);
		await fsWrite(probeTarget, 'def x :: i64 = 9\n'); // identical byte length, restored 60s-old mtime
		await utimes(probeTarget, oldTimeSec, oldTimeSec);
		const winSources = realWatchers.filter(w => typeof w.pattern === 'string' && w.pattern.includes('{*.tz')).at(-1)!;
		winSources.changed.forEach(fn => fn({ fsPath: probeTarget, scheme: 'file' }));
		await until(() => realDiagnostics.get(probeTarget) === undefined, 'same-size rewrite with restored 60s-old mtime clears diagnostic');

		// Verify: (a) activation performs zero scans (`fileVersion` count == 0 until first run), (b) repeat unchanged run
		// reuses `fileDigestCache` (`fileVersion` count == 0 on second run), (c) symlinked `.symdeps/linked` dependency is
		// NOT allowlisted, and (d) an existing symlinked `Tsuzuri.toml` in a sibling directory does NOT look newly created!
		let versionReads = 0;
		const cacheCheckWorkflow = loaded.registerWorkflow(
			{ subscriptions, extensionUri: { fsPath: tempDir, scheme: 'file' }, asAbsolutePath: (p: string) => p },
			{ appendLine() {}, append() {}, show() {} },
			{
				statFile: async (f: string) => fsStat(f),
				fileVersion: async (f: string) => { versionReads++; return `ver:${(await fsStat(f)).size}`; },
				lstatFile: process.platform !== 'win32' ? undefined : async (f: string) => {
					if (f.includes('.symdeps')) {
						return { mtimeMs: 1000, ctimeMs: 1000, size: 0, isSymbolicLink: () => true, isFile: () => false, isDirectory: () => false };
					}
					return fsStat(f);
				},
			},
		);
		await cacheCheckWorkflow.ready();
		assert.equal(versionReads, 0, 'activation must not scan or hash workspace files');
		await new Promise(resolve => setTimeout(resolve, 25)); // ensure file timestamps precede `safeClockFloor`
		await cacheCheckWorkflow.begin([tempDir]);
		const firstRunReads = versionReads;
		assert.ok(firstRunReads > 0);
		versionReads = 0;
		await cacheCheckWorkflow.begin([tempDir]);
		assert.equal(versionReads, 0, 'repeat unchanged run must reuse cached file digests without rereading');
		if (process.platform !== 'win32') {
			const { symlink } = await import('node:fs/promises');
			const symTarget = path.join(tempDir, 'sym-target');
			const symDepParent = path.join(tempDir, '.symdeps');
			const symLinkDir = path.join(symDepParent, 'linked');
			await mkdir(symTarget, { recursive: true });
			await mkdir(symDepParent, { recursive: true });
			await fsWrite(path.join(symTarget, 'Tsuzuri.toml'), '[package]\nname = "linked"\nversion = "0.1.0"\n');
			const symSource = path.join(symLinkDir, 'Sym.tz');
			await fsWrite(path.join(symTarget, 'Sym.tz'), 'export def s :: i64 = 1\n');
			await symlink(symTarget, symLinkDir, 'dir');
			const sibSymDir = path.join(tempDir, 'sib-sym');
			await mkdir(sibSymDir, { recursive: true });
			const sibSymManifest = path.join(sibSymDir, 'Tsuzuri.toml');
			await symlink(path.join(symTarget, 'Tsuzuri.toml'), sibSymManifest, 'file');
			await fsWrite(rootManifest, '[package]\nname = "root"\nversion = "0.1.0"\n\n[dependencies]\ncachelib = { path = ".cache/lib" }\nlinked = { path = ".symdeps/linked" }\n');
			const symRun = await workflow.begin([tempDir]);
			// Delayed notification for existing symlinked `sib-sym/Tsuzuri.toml` does NOT drop valid diagnostic:
			realSources.created.forEach(fn => fn({ fsPath: sibSymManifest, scheme: 'file' }));
			await workflow.ready();
			await workflow.publishDiagnostics(tempDir, realDiag, symRun);
			assert.equal(realDiagnostics.get(probeTarget)?.length, 1);
			// Edit inside symlinked `.symdeps/linked/Sym.tz` is ignored because symlinked dep was not allowlisted:
			await new Promise(resolve => setTimeout(resolve, 25));
			await fsWrite(path.join(symTarget, 'Sym.tz'), 'export def s :: i64 = 2\n');
			realSources.changed.forEach(fn => fn({ fsPath: symSource, scheme: 'file' }));
			await workflow.ready();
			assert.equal(realDiagnostics.get(probeTarget)?.length, 1);
		}

		// Verify: (a) `path = "missing/../.scratch/lib"` stops at `missing` without allowlisting `.scratch/lib`,
		// (b) probing a missing sibling dep `../missing-dep` keeps workspace sibling files in `scannedDirs`,
		// (c) `git` dependency triggers workspace snapshot, and (d) aborted `AbortSignal` short-circuits `prepare`.
		const scratchHiddenLib = path.join(tempDir, '.scratch', 'lib');
		await mkdir(scratchHiddenLib, { recursive: true });
		const scratchHiddenCalc = path.join(scratchHiddenLib, 'Calc.tz');
		await fsWrite(path.join(scratchHiddenLib, 'Tsuzuri.toml'), '[package]\nname = "lib"\nversion = "0.1.0"\n');
		await fsWrite(scratchHiddenCalc, 'export def h :: i64 = 1\n');
		const subAppDir = path.join(tempDir, 'subapp');
		await mkdir(subAppDir, { recursive: true });
		const subAppMain = path.join(subAppDir, 'Main.tz');
		await fsWrite(subAppMain, 'def m :: i64 = 1\n');
		await fsWrite(
			path.join(subAppDir, 'Tsuzuri.toml'),
			'[package]\nname = "subapp"\nversion = "0.1.0"\n\n[dependencies]\nmissingdep = { path = "../missing-dep" }\nscratch = { path = "missing/../.scratch/lib" }\nremote = { git = "https://example.com/r.git", rev = "0123456789abcdef0123456789abcdef01234567" }\n',
		);
		const subAppDiag = `${JSON.stringify({ severity: 'error', code: 'E2007', message: 'lock', path: path.join(tempDir, 'Ext.tz'), span: { start: 0, end: 1 } })}\n`;
		const subRun = await workflow.begin([subAppDir]);
		assert.ok(subRun.fullSnapshot?.scannedDirs.has(process.platform === 'win32' ? tempDir.toLowerCase() : tempDir));
		// Delayed pre-run save on existing workspace `probeTarget` (`Main.tz`) is recognized as unchanged, not newly created:
		realSources.created.forEach(fn => fn({ fsPath: probeTarget, scheme: 'file' }));
		await workflow.ready();
		await workflow.publishDiagnostics(subAppDir, subAppDiag, subRun);
		assert.equal(realDiagnostics.get(path.join(tempDir, 'Ext.tz'))?.length, 1);
		// Edit under `subapp/.scratch/lib` (behind `missing/..`) does NOT clear local diagnostics of `subapp`:
		const subLocalDiag = `${JSON.stringify({ severity: 'error', code: 'E1032', message: 'missing', path: subAppMain, span: { start: 0, end: 1 } })}\n`;
		const subLocalRun = await workflow.begin([subAppDir]);
		await workflow.publishDiagnostics(subAppDir, subLocalDiag, subLocalRun);
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1);
		const subHidden = path.join(subAppDir, '.scratch', 'lib');
		await mkdir(subHidden, { recursive: true });
		const subHiddenCalc = path.join(subHidden, 'Calc.tz');
		await fsWrite(subHiddenCalc, 'export def h :: i64 = 2\n');
		realSources.changed.forEach(fn => fn({ fsPath: subHiddenCalc, scheme: 'file' }));
		await workflow.ready();
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1);
		const preAborted = new AbortController();
		preAborted.abort();
		const abortedMark = workflow.markStart([subAppDir]);
		const abortedStart = await workflow.prepare([subAppDir], abortedMark, preAborted.signal);
		assert.equal(abortedStart.rootSnapshot, undefined);

		// Verify: (a) late delete notification targeting a path already absent from snapshot preserves valid diagnostics,
		// (b) idle watcher events (no active run, no displayed diagnostics) do not read/hash file contents, and
		// (c) a root-local write arriving while `publishDiagnostics` awaits an outside-root read drops stale diagnostics!
		const realRemovals = realWatchers.find(w => w.pattern === '**')!;
		realRemovals.deleted.forEach(fn => fn({ fsPath: path.join(subAppDir, 'NeverExisted.tz'), scheme: 'file' }));
		await workflow.ready();
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1);

		let pauseOutsideRead: Promise<void> | undefined;
		let pauseLstatFor: string | undefined;
		let pauseLstatWait: Promise<void> | undefined;
		let pauseLstatReached: (() => void) | undefined;
		let outsideReadReached: (() => void) | undefined;
		let pauseBeforeListing: Promise<void> | undefined;
		let beforeListingReached: (() => void) | undefined;
		let onListedDirHook: ((dir: string, mapped: { name: string; kind: 'file' | 'directory' | 'symlink' | 'other' }[]) => Promise<void>) | undefined;
		let lazyVersionCalls = 0;
		const pausedWorkflow = loaded.registerWorkflow(
			{ subscriptions, extensionUri: { fsPath: tempDir, scheme: 'file' }, asAbsolutePath: (p: string) => p },
			{ appendLine() {}, append() {}, show() {} },
			{
				lstatFile: async (f: string) => {
					if (pauseLstatWait && f === pauseLstatFor) {
						const w = pauseLstatWait;
						pauseLstatFor = undefined;
						pauseLstatWait = undefined;
						pauseLstatReached?.();
						await w;
					}
					return fsLstat(f);
				},
				statFile: async (f: string) => fsStat(f),
				readDirectory: async (dir: string) => {
					if (pauseBeforeListing) {
						const wait = pauseBeforeListing;
						pauseBeforeListing = undefined;
						beforeListingReached?.();
						await wait;
					}
					const entries = await fsReaddir(dir, { withFileTypes: true });
					const mapped = entries.map(entry => ({
						name: entry.name,
						kind: (entry.isSymbolicLink() ? 'symlink' : entry.isDirectory() ? 'directory' : entry.isFile() ? 'file' : 'other') as 'file' | 'directory' | 'symlink' | 'other',
					}));
					if (onListedDirHook) { await onListedDirHook(dir, mapped); }
					return mapped;
				},
				fileVersion: async (f: string) => {
					lazyVersionCalls++;
					if (pauseOutsideRead && f === probeTarget) {
						outsideReadReached?.();
						await pauseOutsideRead;
					}
					const text = await fsRead(f, 'utf8');
					return `text:${text}`;
				},
			},
		);
		const pausedSources = realWatchers.filter(w => typeof w.pattern === 'string' && w.pattern.includes('{*.tz')).at(-1)!;
		const pausedRemovals = realWatchers.filter(w => w.pattern === '**').at(-1)!;
		assert.notEqual(pausedRemovals, realRemovals);
		// Idle watcher event (no in-flight run, no displayed snapshot) must NOT call `fileVersion`:
		lazyVersionCalls = 0;
		pausedSources.changed.forEach(fn => fn({ fsPath: probeTarget, scheme: 'file' }));
		await pausedWorkflow.ready();
		assert.equal(lazyVersionCalls, 0, 'idle watcher event must skip content hashing');

		// Start run on `subAppDir` (has git dep -> external baseline), inject overlapping outside event on `probeTarget`,
		// and while `publishDiagnostics` awaits `reconcileEventAgainstSnapshot` on `probeTarget`, emit a real root-local
		// write on `subAppMain` — `publishDiagnostics` must see that root-local write in its live pass and drop!
		const livePassRun = await pausedWorkflow.begin([subAppDir]);
		const probeKey = process.platform === 'win32' ? probeTarget.toLowerCase() : probeTarget;
		const snapStartSeq = livePassRun.fullSnapshot!.capturedAtSeq.get(probeKey)!;
		const snapEndSeq = livePassRun.fullSnapshot!.capturedEndSeq.get(probeKey)!;
		livePassRun.writeEvents!.push({
			file: probeTarget,
			time: livePassRun.fullSnapshot!.timesAtStart.get(probeKey)!,
			size: 999999, // differs from snapshot so `reconcileEventAgainstSnapshot` re-reads `probeTarget`
			entryKind: 'regular',
			kind: 'change',
			version: 'stale-overlap',
			completedSeq: snapStartSeq,
			endSeq: snapEndSeq,
			detail: 'overlap',
		});
		const reachedOutside = deferred();
		const resumeOutside = deferred();
		outsideReadReached = reachedOutside.resolve;
		pauseOutsideRead = resumeOutside.promise;
		realDiagnostics.delete(path.join(tempDir, 'Ext.tz'));
		realDiagnostics.delete(subAppMain);
		const combinedDiag = `${subAppDiag}${subLocalDiag}`;
		const pubPromise = pausedWorkflow.publishDiagnostics(subAppDir, combinedDiag, livePassRun);
		await reachedOutside.promise;
		// While outside check is paused, write a real change to `subAppMain` (root-local) and await watcher tasks (`ready()`):
		await new Promise(resolve => setTimeout(resolve, 25));
		await fsWrite(subAppMain, 'def m :: i64 = 99\n');
		pausedSources.changed.forEach(fn => fn({ fsPath: subAppMain, scheme: 'file' }));
		await pausedWorkflow.ready();
		pauseOutsideRead = undefined;
		resumeOutside.resolve();
		await pubPromise;
		pausedWorkflow.endRun(livePassRun);
		assert.equal(realDiagnostics.get(subAppMain), undefined);
		assert.equal(realDiagnostics.get(path.join(tempDir, 'Ext.tz')), undefined);

		// Verify on `pausedWorkflow`'s own removal watcher (`pausedRemovals`):
		// (1) delayed pre-run deletions arriving BEFORE the first async directory listing (both in-root and outside-root) preserve diagnostics;
		// (2) real post-start deletions arriving BEFORE the first async directory listing (both in-root and outside-root) suppress diagnostics;
		// (3) delayed pre-run deletions arriving AFTER directory listing yet BEFORE fingerprinting finishes preserve diagnostics;
		// (4) a disk write after `markStart` whose watcher read finishes BEFORE `prepare` fingerprints the file suppresses diagnostics;
		// (5) a listed symlink replaced by a regular file before snapshot stamping preserves valid diagnostics on delayed notification.
		const preRunGoneLocal = path.join(subAppDir, 'PreRunGoneBeforeList.tz');
		const preRunGoneExt = path.join(tempDir, 'PreRunExtGoneBeforeList.tz');
		const preListReached1 = deferred();
		const preListResume1 = deferred();
		beforeListingReached = preListReached1.resolve;
		pauseBeforeListing = preListResume1.promise;
		const preDelMark = pausedWorkflow.markStart([subAppDir]);
		const preDelPrep = pausedWorkflow.prepare([subAppDir], preDelMark);
		await preListReached1.promise;
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: preRunGoneLocal, scheme: 'file' }));
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: preRunGoneExt, scheme: 'file' }));
		preListResume1.resolve();
		const preDelStart = await preDelPrep;
		await pausedWorkflow.publishDiagnostics(subAppDir, combinedDiag, preDelStart);
		pausedWorkflow.endRun(preDelStart);
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1);
		assert.equal(realDiagnostics.get(path.join(tempDir, 'Ext.tz'))?.length, 1);
		realDiagnostics.delete(subAppMain);
		realDiagnostics.delete(path.join(tempDir, 'Ext.tz'));

		// Real post-start in-root deletion BEFORE first async listing suppresses diagnostics:
		const realPostStartLocal = path.join(subAppDir, 'RealPostStartLocal.tz');
		await fsWrite(realPostStartLocal, 'def gone :: i64 = 1\n');
		pausedSources.created.forEach(fn => fn({ fsPath: realPostStartLocal, scheme: 'file' }));
		await pausedWorkflow.ready();
		const preListReached2 = deferred();
		const preListResume2 = deferred();
		beforeListingReached = preListReached2.resolve;
		pauseBeforeListing = preListResume2.promise;
		const postDelMark = pausedWorkflow.markStart([subAppDir]);
		const postDelPrep = pausedWorkflow.prepare([subAppDir], postDelMark);
		await preListReached2.promise;
		await fsUnlink(realPostStartLocal);
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: realPostStartLocal, scheme: 'file' }));
		preListResume2.resolve();
		const postDelStart = await postDelPrep;
		await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, postDelStart);
		pausedWorkflow.endRun(postDelStart);
		assert.equal(realDiagnostics.get(subAppMain), undefined);

		// Real post-start outside-root deletion BEFORE first async listing suppresses external diagnostics:
		const realPostStartExt = path.join(tempDir, 'RealPostStartExt.tz');
		await fsWrite(realPostStartExt, 'def extgone :: i64 = 1\n');
		pausedSources.created.forEach(fn => fn({ fsPath: realPostStartExt, scheme: 'file' }));
		await pausedWorkflow.ready();
		const preListReached3 = deferred();
		const preListResume3 = deferred();
		beforeListingReached = preListReached3.resolve;
		pauseBeforeListing = preListResume3.promise;
		const postExtDelMark = pausedWorkflow.markStart([subAppDir]);
		const postExtDelPrep = pausedWorkflow.prepare([subAppDir], postExtDelMark);
		await preListReached3.promise;
		await fsUnlink(realPostStartExt);
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: realPostStartExt, scheme: 'file' }));
		preListResume3.resolve();
		const postExtDelStart = await postExtDelPrep;
		await pausedWorkflow.publishDiagnostics(subAppDir, subAppDiag, postExtDelStart);
		pausedWorkflow.endRun(postExtDelStart);
		assert.equal(realDiagnostics.get(path.join(tempDir, 'Ext.tz')), undefined);

		// Post-start deletion inside a directory that was NOT yet observed at `markStart` (even when `onDidDelete` arrives
		// AFTER `prepare` lists the parent directory!) must suppress diagnostics rather than mistaking `delSeq > absentAt`
		// for pre-run absence:
		const unobservedDir = path.join(subAppDir, 'unobserved-sub');
		await mkdir(unobservedDir, { recursive: true });
		const unobservedFile = path.join(unobservedDir, 'Unobs.tz');
		await fsWrite(unobservedFile, 'def u :: i64 = 1\n');
		const unobsReached = deferred();
		const unobsResume = deferred();
		beforeListingReached = unobsReached.resolve;
		pauseBeforeListing = unobsResume.promise;
		const unobsMark = pausedWorkflow.markStart([subAppDir]); // `unobservedDir` was NOT in `liveScannedDirs` at `markStart`!
		const unobsPrep = pausedWorkflow.prepare([subAppDir], unobsMark);
		await unobsReached.promise;
		await fsUnlink(unobservedFile); // deleted BEFORE `prepare` lists `unobservedDir`
		unobsResume.resolve();
		const unobsStart = await unobsPrep; // `prepare` listed `unobservedDir` after deletion (`absentAt` recorded)
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: unobservedFile, scheme: 'file' })); // arrives AFTER `absentAt`!
		await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, unobsStart);
		pausedWorkflow.endRun(unobsStart);
		assert.equal(realDiagnostics.get(subAppMain), undefined, 'unobserved post-start deletion must suppress diagnostics');

		// Delayed pre-run deletion arriving AFTER directory listing yet BEFORE fingerprinting finishes:
		await fsWrite(probeTarget, 'def x :: i64 = 2\n');
		const reachedMidPrep = deferred();
		const resumeMidPrep = deferred();
		outsideReadReached = reachedMidPrep.resolve;
		pauseOutsideRead = resumeMidPrep.promise;
		const midPrepBegin = pausedWorkflow.begin([subAppDir]);
		await reachedMidPrep.promise;
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: path.join(subAppDir, 'GoneAfterListing.tz'), scheme: 'file' }));
		pauseOutsideRead = undefined;
		resumeMidPrep.resolve();
		const midPrepStart = await midPrepBegin;
		await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, midPrepStart);
		pausedWorkflow.endRun(midPrepStart);
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1);
		realDiagnostics.delete(subAppMain);

		// Disk write after `markStart` whose watcher read finishes BEFORE `prepare` fingerprints the file suppresses diagnostics,
		// whereas (a) a previously-deleted path recreated BEFORE `markStart` and (b) an existing file with a future `mtime`
		// (`+60s`) whose delayed notification arrives before `prepare` both preserve valid diagnostics:
		const restoredBeforeMark = path.join(subAppDir, 'RestoredBeforeMark.tz');
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: restoredBeforeMark, scheme: 'file' }));
		await pausedWorkflow.ready();
		await fsWrite(restoredBeforeMark, 'def r :: i64 = 1\n');
		pausedRemovals.created.forEach(fn => fn({ fsPath: restoredBeforeMark, scheme: 'file' }));
		await pausedWorkflow.ready();
		const restoredMark = pausedWorkflow.markStart([subAppDir]);
		pausedSources.created.forEach(fn => fn({ fsPath: restoredBeforeMark, scheme: 'file' }));
		await pausedWorkflow.ready();
		const restoredStart = await pausedWorkflow.prepare([subAppDir], restoredMark);
		await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, restoredStart);
		pausedWorkflow.endRun(restoredStart);
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1);
		realDiagnostics.delete(subAppMain);

		const futureFile = path.join(subAppDir, 'FutureStamp.tz');
		const futureSec = Math.floor((Date.now() + 60_000) / 1000);
		await fsWrite(futureFile, 'def fut :: i64 = 1\n');
		await utimes(futureFile, futureSec, futureSec);
		pausedSources.created.forEach(fn => fn({ fsPath: futureFile, scheme: 'file' }));
		await pausedWorkflow.ready();
		const futureMark = pausedWorkflow.markStart([subAppDir]);
		pausedSources.changed.forEach(fn => fn({ fsPath: futureFile, scheme: 'file' })); // delayed notification with future mtime > started!
		await pausedWorkflow.ready();
		const futureStart = await pausedWorkflow.prepare([subAppDir], futureMark);
		await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, futureStart);
		pausedWorkflow.endRun(futureStart);
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1, 'unchanged pre-existing future-mtime file must preserve diagnostics');
		realDiagnostics.delete(subAppMain);

		const writeGapMark = pausedWorkflow.markStart([subAppDir]);
		await new Promise(resolve => setTimeout(resolve, 25));
		await fsWrite(subAppMain, 'def m :: i64 = 123\n');
		pausedSources.changed.forEach(fn => fn({ fsPath: subAppMain, scheme: 'file' }));
		await pausedWorkflow.ready();
		const writeGapStart = await pausedWorkflow.prepare([subAppDir], writeGapMark);
		await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, writeGapStart);
		pausedWorkflow.endRun(writeGapStart);
		assert.equal(realDiagnostics.get(subAppMain), undefined);

		// (a) A file actually indexed by the previous scan, deleted BEFORE `markStart`, whose delayed `onDidDelete` arrives
		//     during `prepare` preserves valid diagnostics via directory-timestamp timing evidence;
		// (b) a new source created BEFORE `markStart` (after an earlier scan) whose delayed `onDidCreate` arrives DURING
		//     `prepare` reconciles against the fresh snapshot and preserves valid diagnostics;
		// (c) ignored `.git`/`target/tz/kg` creations do not queue `lstat`, and a wide 150,000-entry directory does not throw `RangeError`.
		const indexedThenPreDel = path.join(subAppDir, 'IndexedThenPreDel.tz');
		await fsWrite(indexedThenPreDel, 'def idel :: i64 = 1\n');
		const seedIndexedRun = await pausedWorkflow.begin([subAppDir]);
		pausedWorkflow.endRun(seedIndexedRun);
		assert.equal(seedIndexedRun.rootSnapshot?.files.has(process.platform === 'win32' ? indexedThenPreDel.toLowerCase() : indexedThenPreDel), true);
		await fsUnlink(indexedThenPreDel);
		const createdBeforeMark = path.join(subAppDir, 'CreatedBeforeMarkMidPrep.tz');
		await fsWrite(createdBeforeMark, 'def cbm :: i64 = 1\n');
		await new Promise(resolve => setTimeout(resolve, 25)); // advance clock past directory & file modification time
		const preIdxReached = deferred();
		const preIdxResume = deferred();
		beforeListingReached = preIdxReached.resolve;
		pauseBeforeListing = preIdxResume.promise;
		const preIdxMark = pausedWorkflow.markStart([subAppDir]);
		const preIdxPrep = pausedWorkflow.prepare([subAppDir], preIdxMark);
		await preIdxReached.promise;
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: indexedThenPreDel, scheme: 'file' }));
		pausedSources.created.forEach(fn => fn({ fsPath: createdBeforeMark, scheme: 'file' }));
		await until(() => pausedWorkflow.processedCount(createdBeforeMark) >= 1, 'watcher read during paused prepare');
		preIdxResume.resolve();
		const preIdxStart = await preIdxPrep;
		await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, preIdxStart);
		pausedWorkflow.endRun(preIdxStart);
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1, 'delayed pre-start delete of indexed file and pre-start create delivered during prepare must preserve diagnostics');
		realDiagnostics.delete(subAppMain);

		// Wide directory (`150,000` synthetic subdirectories) must be bounded by `maxDirs` without `RangeError`:
		let lstatCalls = 0;
		let wideYielded = 0;
		const wideDir = path.join(tempDir, 'wide-proj');
		await mkdir(wideDir, { recursive: true });
		await fsWrite(path.join(wideDir, 'Main.tz'), 'def w :: i64 = 1\n');
		const wideWorkflow = loaded.registerWorkflow(
			{ subscriptions, extensionUri: { fsPath: tempDir, scheme: 'file' }, asAbsolutePath: (p: string) => p },
			{ appendLine() {}, append() {}, show() {} },
			{
				lstatFile: async (f: string) => { lstatCalls++; return fsLstat(f); },
				statFile: async (f: string) => fsStat(f),
				readDirectory: (dir: string) => (async function* () {
					if (dir !== wideDir) { return; }
					wideYielded++;
					yield { name: 'Main.tz', kind: 'file' as const };
					for (let idx = 0; idx < 150_000; idx++) {
						wideYielded++;
						yield { name: `sub-${idx}`, kind: 'directory' as const };
					}
				})(),
			},
		);
		const wideRemovals = realWatchers.filter(w => w.pattern === '**').at(-1)!;
		lstatCalls = 0;
		wideRemovals.created.forEach(fn => fn({ fsPath: path.join(tempDir, '.git', 'objects', 'aa'), scheme: 'file' }));
		wideRemovals.created.forEach(fn => fn({ fsPath: path.join(tempDir, 'target', 'tz', 'kg', 'tmp'), scheme: 'file' }));
		await wideWorkflow.ready();
		assert.equal(lstatCalls, 0, 'ignored .git and target/tz/kg creations must not queue lstat');
		wideYielded = 0;
		const wideStart = await wideWorkflow.begin([wideDir]);
		wideWorkflow.endRun(wideStart);
		assert.ok(wideYielded <= 25000, `incremental directory reader must stop at scan budget (yielded=${wideYielded})`);
		assert.ok(wideStart.rootSnapshot?.scannedDirs.size && wideStart.rootSnapshot.scannedDirs.size <= 8192);
		assert.ok((wideStart.rootSnapshot?.skippedDirs.size ?? 0) <= 8192, 'skippedDirs must stay bounded on wide directories');
		const wideDirKey = process.platform === 'win32' ? wideDir.toLowerCase() : wideDir;
		assert.equal(wideStart.rootSnapshot?.partiallyIndexedDirs.has(wideDirKey), true);
		assert.ok((wideStart.rootSnapshot?.childDirs.get(wideDirKey)?.size ?? 0) <= 8192);

		// Delayed `onDidDelete` for a file that was ALREADY replaced before the run began (both in-flight and after publish)
		// must preserve valid diagnostics, whereas a subsequent real post-start deletion must clear/suppress them!
		const replacedFile = path.join(subAppDir, 'ReplacedBeforeRun.tz');
		await fsWrite(replacedFile, 'def rep :: i64 = 1\n');
		const seedRep = await pausedWorkflow.begin([subAppDir]);
		pausedWorkflow.endRun(seedRep);
		// Pre-run atomic replacement (`unlink` + new `writeFile`) before `repRun`:
		await fsUnlink(replacedFile);
		await fsWrite(replacedFile, 'def rep :: i64 = 2\n');
		const repRun = await pausedWorkflow.begin([subAppDir]);
		// Delayed `onDidDelete` from the pre-run `unlink` arrives while `repRun` is in-flight:
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: replacedFile, scheme: 'file' }));
		await pausedWorkflow.ready();
		await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, repRun);
		pausedWorkflow.endRun(repRun);
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1, 'delayed delete after pre-run replacement must not drop valid diagnostics');
		// Settled delayed `onDidDelete` after `publishDiagnostics` while `replacedFile` still matches `shownSnapshot` preserves diagnostics:
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: replacedFile, scheme: 'file' }));
		await pausedWorkflow.ready();
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1, 'delayed delete after pre-run replacement must not clear shown diagnostics');
		// Overlapping real `unlink` + `onDidDelete` arriving while another delayed delete reconciliation is suspended clears diagnostics:
		const overlapReach = deferred();
		const overlapResume = deferred();
		pauseLstatFor = replacedFile;
		pauseLstatReached = overlapReach.resolve;
		pauseLstatWait = overlapResume.promise;
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: replacedFile, scheme: 'file' }));
		await overlapReach.promise;
		await fsUnlink(replacedFile);
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: replacedFile, scheme: 'file' }));
		overlapResume.resolve();
		await pausedWorkflow.ready();
		assert.equal(realDiagnostics.get(subAppMain), undefined, 'overlapping real deletion during delete reconciliation must clear diagnostics');

		// Symlink replaced by regular file between directory listing and snapshot stamping preserves valid diagnostics:
		if (process.platform !== 'win32') {
			const swapSymPath = path.join(subAppDir, 'SwapSym.tz');
			const swapTarget = path.join(tempDir, 'SwapTarget.tz');
			await fsWrite(swapTarget, 'def sw :: i64 = 1\n');
			await fsSymlink(swapTarget, swapSymPath, 'file');
			let sawListedAsSymlink = false;
			onListedDirHook = async (dir: string, mapped) => {
				if (dir === subAppDir) {
					onListedDirHook = undefined;
					sawListedAsSymlink = mapped.some(e => e.name === 'SwapSym.tz' && e.kind === 'symlink');
					await fsUnlink(swapSymPath);
					await fsWrite(swapSymPath, 'def sw :: i64 = 2\n');
				}
			};
			const swapStart = await pausedWorkflow.begin([subAppDir]);
			onListedDirHook = undefined;
			assert.equal(sawListedAsSymlink, true, 'SwapSym.tz must be listed as symlink before replacement');
			assert.equal(swapStart.rootSnapshot?.entryKindsAtStart.get(swapSymPath), 'regular');
			pausedSources.created.forEach(fn => fn({ fsPath: swapSymPath, scheme: 'file' }));
			await pausedWorkflow.ready();
			await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, swapStart);
			pausedWorkflow.endRun(swapStart);
			assert.equal(realDiagnostics.get(subAppMain)?.length, 1);
			realDiagnostics.delete(subAppMain);
		}

		// Round 19 regression suite on real temp filesystem:
		// (A) Invalid UTF-8 bytes in `Tsuzuri.toml` comment line abort manifest decoding (matching compiler `read_to_string`)
		//     so `[dependencies]` declared after invalid UTF-8 are NOT added to `allowedPackages`:
		const badUtf8Root = path.join(tempDir, 'bad-utf8-proj');
		const badUtf8HiddenDep = path.join(badUtf8Root, '.baddep', 'pkg');
		await mkdir(badUtf8HiddenDep, { recursive: true });
		await fsWrite(path.join(badUtf8Root, 'Main.tz'), 'def b :: i64 = 1\n');
		await fsWrite(path.join(badUtf8HiddenDep, 'Tsuzuri.toml'), '[package]\nname = "pkg"\nversion = "0.1.0"\n');
		const badDepSrc = path.join(badUtf8HiddenDep, 'Dep.tz');
		await fsWrite(badDepSrc, 'export def d :: i64 = 1\n');
		const invalidTomlBytes = Buffer.concat([
			Buffer.from('# broken utf8: ', 'utf8'),
			Buffer.from([0xff, 0xfe]),
			Buffer.from('\n[package]\nname = "bad"\nversion = "0.1.0"\n\n[dependencies]\npkg = { path = ".baddep/pkg" }\n', 'utf8'),
		]);
		await fsWrite(path.join(badUtf8Root, 'Tsuzuri.toml'), invalidTomlBytes);
		const badUtf8Workflow = loaded.registerWorkflow(
			{ subscriptions, extensionUri: { fsPath: badUtf8Root, scheme: 'file' }, asAbsolutePath: (p: string) => p },
			{ appendLine() {}, append() {}, show() {} },
		);
		await badUtf8Workflow.ready();
		const badUtf8Sources = realWatchers.filter(w => typeof w.pattern === 'string' && w.pattern.includes('{*.tz')).at(-1)!;
		const badRun = await badUtf8Workflow.begin([badUtf8Root]);
		const badDiag = `${JSON.stringify({ severity: 'error', code: 'E2006', message: 'failed', path: path.join(badUtf8Root, 'Main.tz'), span: { start: 0, end: 1 } })}\n`;
		await badUtf8Workflow.publishDiagnostics(badUtf8Root, badDiag, badRun);
		badUtf8Workflow.endRun(badRun);
		assert.equal(realDiagnostics.get(path.join(badUtf8Root, 'Main.tz'))?.length, 1);
		await new Promise(resolve => setTimeout(resolve, 25));
		await fsWrite(badDepSrc, 'export def d :: i64 = 2\n');
		badUtf8Sources.changed.forEach(fn => fn({ fsPath: badDepSrc, scheme: 'file' }));
		await badUtf8Workflow.ready();
		assert.equal(realDiagnostics.get(path.join(badUtf8Root, 'Main.tz'))?.length, 1, 'invalid UTF-8 manifest must not activate hidden dependency');
		// Leading UTF-8 BOM (`0xEF 0xBB 0xBF`) before `[package]` is preserved (`ignoreBOM: true`) and rejected like the compiler:
		const bomTomlBytes = Buffer.concat([
			Buffer.from([0xef, 0xbb, 0xbf]),
			Buffer.from('[package]\nname = "bad"\nversion = "0.1.0"\n\n[dependencies]\npkg = { path = ".baddep/pkg" }\n', 'utf8'),
		]);
		await fsWrite(path.join(badUtf8Root, 'Tsuzuri.toml'), bomTomlBytes);
		badUtf8Sources.changed.forEach(fn => fn({ fsPath: path.join(badUtf8Root, 'Tsuzuri.toml'), scheme: 'file' }));
		await badUtf8Workflow.ready();
		const bomRun = await badUtf8Workflow.begin([badUtf8Root]);
		await badUtf8Workflow.publishDiagnostics(badUtf8Root, badDiag, bomRun);
		badUtf8Workflow.endRun(bomRun);
		assert.equal(realDiagnostics.get(path.join(badUtf8Root, 'Main.tz'))?.length, 1);
		await new Promise(resolve => setTimeout(resolve, 25));
		await fsWrite(badDepSrc, 'export def d :: i64 = 3\n');
		badUtf8Sources.changed.forEach(fn => fn({ fsPath: badDepSrc, scheme: 'file' }));
		await badUtf8Workflow.ready();
		assert.equal(realDiagnostics.get(path.join(badUtf8Root, 'Main.tz'))?.length, 1, 'BOM-prefixed manifest must not activate hidden dependency');
		realDiagnostics.delete(path.join(badUtf8Root, 'Main.tz'));

		// (B) Unindexed existing file with future `mtime` (`+60s`) on a fresh workflow's FIRST run whose delayed notification
		//     arrives DURING paused `prepare` preserves valid diagnostics:
		const unidxDir = path.join(tempDir, 'unindexed-future-proj');
		await mkdir(unidxDir, { recursive: true });
		const unidxMain = path.join(unidxDir, 'Main.tz');
		const unidxFut = path.join(unidxDir, 'UnindexedFuture.tz');
		await fsWrite(unidxMain, 'def um :: i64 = 1\n');
		await fsWrite(unidxFut, 'def uf :: i64 = 1\n');
		const fut2Sec = Math.floor((Date.now() + 60_000) / 1000);
		await utimes(unidxFut, fut2Sec, fut2Sec);
		let pauseUnidxList: Promise<void> | undefined;
		let unidxListReached: (() => void) | undefined;
		const unidxWorkflow = loaded.registerWorkflow(
			{ subscriptions, extensionUri: { fsPath: tempDir, scheme: 'file' }, asAbsolutePath: (p: string) => p },
			{ appendLine() {}, append() {}, show() {} },
			{
				readDirectory: async (dir: string) => {
					if (pauseUnidxList && dir === unidxDir) {
						const w = pauseUnidxList;
						pauseUnidxList = undefined;
						unidxListReached?.();
						await w;
					}
					const entries = await fsReaddir(dir, { withFileTypes: true });
					return entries.map(entry => ({
						name: entry.name,
						kind: (entry.isSymbolicLink() ? 'symlink' : entry.isDirectory() ? 'directory' : entry.isFile() ? 'file' : 'other') as 'file' | 'directory' | 'symlink' | 'other',
					}));
				},
			},
		);
		const unidxSources = realWatchers.filter(w => typeof w.pattern === 'string' && w.pattern.includes('{*.tz')).at(-1)!;
		const unidxReach = deferred();
		const unidxResume = deferred();
		unidxListReached = unidxReach.resolve;
		pauseUnidxList = unidxResume.promise;
		const unidxMark = unidxWorkflow.markStart([unidxDir]); // `unidxFut` is NOT in `liveEntries` yet!
		const unidxPrep = unidxWorkflow.prepare([unidxDir], unidxMark);
		await unidxReach.promise;
		unidxSources.changed.forEach(fn => fn({ fsPath: unidxFut, scheme: 'file' }));
		await until(() => unidxWorkflow.processedCount(unidxFut) >= 1, 'delayed future-mtime notification during first-run prepare');
		unidxResume.resolve();
		const unidxStart = await unidxPrep;
		const unidxDiag = `${JSON.stringify({ severity: 'error', code: 'E2006', message: 'failed', path: unidxMain, span: { start: 0, end: 1 } })}\n`;
		await unidxWorkflow.publishDiagnostics(unidxDir, unidxDiag, unidxStart);
		unidxWorkflow.endRun(unidxStart);
		assert.equal(realDiagnostics.get(unidxMain)?.length, 1, 'unindexed future-mtime file notified during first-run prepare must preserve diagnostics');
		realDiagnostics.delete(unidxMain);

		// (C) Same-tick (`fixedClock = 70000`) pre-`markStart` vs post-`markStart` deletion of an indexed file AND folder:
		const sameTickDelDir = path.join(tempDir, 'sametick-del-proj');
		const sameTickSubFolder = path.join(sameTickDelDir, 'SubFolder');
		await mkdir(sameTickSubFolder, { recursive: true });
		const sameTickMain = path.join(sameTickDelDir, 'Main.tz');
		const sameTickVictimFile = path.join(sameTickDelDir, 'Victim.tz');
		const sameTickFolderChild = path.join(sameTickSubFolder, 'Child.tz');
		await fsWrite(sameTickMain, 'def stm :: i64 = 1\n');
		await fsWrite(sameTickVictimFile, 'def stv :: i64 = 1\n');
		await fsWrite(sameTickFolderChild, 'def stc :: i64 = 1\n');
		let pauseStList: Promise<void> | undefined;
		let stListReached: (() => void) | undefined;
		let pauseVerifyPath: string | undefined;
		let pauseVerifyWait: Promise<void> | undefined;
		let pauseVerifyReached: (() => void) | undefined;
		const fixedTickSec = Math.ceil(Date.now() / 1000) + 4;
		const stWorkflow = loaded.registerWorkflow(
			{ subscriptions, extensionUri: { fsPath: sameTickDelDir, scheme: 'file' }, asAbsolutePath: (p: string) => p },
			{ appendLine() {}, append() {}, show() {} },
			{
				now: () => fixedTickSec * 1000,
				lstatFile: async (f: string) => {
					if (pauseVerifyWait && f === pauseVerifyPath) {
						const w = pauseVerifyWait;
						pauseVerifyPath = undefined;
						pauseVerifyWait = undefined;
						pauseVerifyReached?.();
						await w;
					}
					return fsLstat(f);
				},
				readDirectory: async (dir: string) => {
					if (pauseStList && dir === sameTickDelDir) {
						const w = pauseStList;
						pauseStList = undefined;
						stListReached?.();
						await w;
					}
					const entries = await fsReaddir(dir, { withFileTypes: true });
					return entries.map(entry => ({
						name: entry.name,
						kind: (entry.isSymbolicLink() ? 'symlink' : entry.isDirectory() ? 'directory' : entry.isFile() ? 'file' : 'other') as 'file' | 'directory' | 'symlink' | 'other',
					}));
				},
			},
		);
		await stWorkflow.ready();
		const stRemovals = realWatchers.filter(w => w.pattern === '**').at(-1)!;
		const stDiag = `${JSON.stringify({ severity: 'error', code: 'E2006', message: 'failed', path: sameTickMain, span: { start: 0, end: 1 } })}\n`;
		const stSeed = await stWorkflow.begin([sameTickDelDir]);
		stWorkflow.endRun(stSeed);
		// Pre-`markStart` deletion strictly before `started` (`dirStamp.time < started`):
		await fsUnlink(sameTickVictimFile);
		await rm(sameTickSubFolder, { recursive: true, force: true });
		await utimes(sameTickDelDir, fixedTickSec - 1, fixedTickSec - 1);
		const stPreMark = stWorkflow.markStart([sameTickDelDir]);
		const stPreStart = await stWorkflow.prepare([sameTickDelDir], stPreMark);
		stRemovals.deleted.forEach(fn => fn({ fsPath: sameTickVictimFile, scheme: 'file' }));
		stRemovals.deleted.forEach(fn => fn({ fsPath: sameTickSubFolder, scheme: 'file' }));
		await stWorkflow.ready();
		await stWorkflow.publishDiagnostics(sameTickDelDir, stDiag, stPreStart);
		stWorkflow.endRun(stPreStart);
		assert.equal(realDiagnostics.get(sameTickMain)?.length, 1, 'pre-markStart deletion strictly before started must preserve diagnostics');
		realDiagnostics.delete(sameTickMain);
		// Pause start verification ITSELF (`lstatFile` on `Victim.tz`), delete `Victim.tz` with equal parent timestamp
		// (`dirStamp.time === started`), and verify equal timestamp is treated as inconclusive so diagnostics are dropped:
		await mkdir(sameTickSubFolder, { recursive: true });
		await fsWrite(sameTickVictimFile, 'def stv :: i64 = 2\n');
		await fsWrite(sameTickFolderChild, 'def stc :: i64 = 2\n');
		const stReseed = await stWorkflow.begin([sameTickDelDir]);
		stWorkflow.endRun(stReseed);
		const verReach = deferred();
		const verResume = deferred();
		pauseVerifyPath = sameTickVictimFile;
		pauseVerifyReached = verReach.resolve;
		pauseVerifyWait = verResume.promise;
		const stVerMark = stWorkflow.markStart([sameTickDelDir]);
		await verReach.promise;
		await fsUnlink(sameTickVictimFile);
		await utimes(sameTickDelDir, fixedTickSec, fixedTickSec); // equal to `started`!
		verResume.resolve();
		const stVerStart = await stWorkflow.prepare([sameTickDelDir], stVerMark);
		stRemovals.deleted.forEach(fn => fn({ fsPath: sameTickVictimFile, scheme: 'file' }));
		await stWorkflow.ready();
		await stWorkflow.publishDiagnostics(sameTickDelDir, stDiag, stVerStart);
		stWorkflow.endRun(stVerStart);
		assert.equal(realDiagnostics.get(sameTickMain), undefined, 'deletion during paused start verification with equal parent timestamp must drop diagnostics');
		// Also verify `AbortSignal` interrupts stalled boundary verification immediately without hanging `prepare`:
		const cancelStallReach = deferred();
		const cancelStallNever = deferred();
		pauseVerifyPath = sameTickMain;
		pauseVerifyReached = cancelStallReach.resolve;
		pauseVerifyWait = cancelStallNever.promise;
		const cancelAbort = new AbortController();
		const stalledMark = stWorkflow.markStart([sameTickDelDir], cancelAbort.signal);
		await cancelStallReach.promise;
		const stalledPrep = stWorkflow.prepare([sameTickDelDir], stalledMark, cancelAbort.signal);
		cancelAbort.abort();
		const cancelledMarkResult = await stalledPrep; // must resolve immediately upon abort!
		stWorkflow.endRun(cancelledMarkResult);
		cancelStallNever.resolve();
		await stWorkflow.ready();

		// (D) Recreated folder before run with delayed old `onDidDelete` (in-flight and post-publish) preserves diagnostics,
		//     whereas real post-start folder deletion/replacement clears diagnostics:
		const recFolder = path.join(subAppDir, 'RecreatedFolder');
		await mkdir(recFolder, { recursive: true });
		await fsWrite(path.join(recFolder, 'Mod.tz'), 'def rf :: i64 = 1\n');
		const recSeed = await pausedWorkflow.begin([subAppDir]);
		pausedWorkflow.endRun(recSeed);
		await rm(recFolder, { recursive: true, force: true });
		await mkdir(recFolder, { recursive: true });
		await fsWrite(path.join(recFolder, 'Mod.tz'), 'def rf :: i64 = 2\n');
		const recRun = await pausedWorkflow.begin([subAppDir]);
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: recFolder, scheme: 'file' })); // delayed delete of old folder in-flight!
		await pausedWorkflow.ready();
		await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, recRun);
		pausedWorkflow.endRun(recRun);
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1, 'delayed delete of pre-run recreated folder must not drop diagnostics');
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: recFolder, scheme: 'file' })); // delayed delete of old folder on shownSnapshot!
		await pausedWorkflow.ready();
		assert.equal(realDiagnostics.get(subAppMain)?.length, 1, 'delayed delete of pre-run recreated folder must not clear shown diagnostics');
		await rm(recFolder, { recursive: true, force: true });
		pausedRemovals.deleted.forEach(fn => fn({ fsPath: recFolder, scheme: 'file' }));
		await pausedWorkflow.ready();
		assert.equal(realDiagnostics.get(subAppMain), undefined, 'real deletion of recreated folder must clear shown diagnostics');

		// (E) Post-`markStart` disk rewrite BEFORE `prepare` reads the file (preserving `mtime` and byte `size`!) drops stale
		//     diagnostics BOTH when the watcher notification arrives DURING `prepare` AND when it arrives AFTER `prepare`:
		const prePrepTarget = path.join(subAppDir, 'PrePrepRewrite.tz');
		const preservedSec = Math.floor((Date.now() - 10_000) / 1000);
		await fsWrite(prePrepTarget, 'def pp :: i64 = 1\n'); // 18 bytes
		await utimes(prePrepTarget, preservedSec, preservedSec);
		const ppSeed = await pausedWorkflow.begin([subAppDir]);
		pausedWorkflow.endRun(ppSeed);
		// (E1) Notification arrives DURING `prepare`:
		const ppReach1 = deferred();
		const ppResume1 = deferred();
		beforeListingReached = ppReach1.resolve;
		pauseBeforeListing = ppResume1.promise;
		const ppMark1 = pausedWorkflow.markStart([subAppDir]);
		const ppPrep1 = pausedWorkflow.prepare([subAppDir], ppMark1);
		await ppReach1.promise;
		await fsWrite(prePrepTarget, 'def pp :: i64 = 2\n'); // same 18 bytes!
		await utimes(prePrepTarget, preservedSec, preservedSec); // preserved mtime!
		const beforePpCount1 = pausedWorkflow.processedCount(prePrepTarget);
		pausedSources.changed.forEach(fn => fn({ fsPath: prePrepTarget, scheme: 'file' }));
		await until(() => pausedWorkflow.processedCount(prePrepTarget) > beforePpCount1, 'rewrite notification during prepare');
		ppResume1.resolve();
		const ppStart1 = await ppPrep1;
		await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, ppStart1);
		pausedWorkflow.endRun(ppStart1);
		assert.equal(realDiagnostics.get(subAppMain), undefined, 'preserved-mtime/size rewrite notified during prepare must drop diagnostics');
		// (E2) Notification arrives AFTER `prepare`:
		const ppSeed2 = await pausedWorkflow.begin([subAppDir]);
		pausedWorkflow.endRun(ppSeed2);
		const ppReach2 = deferred();
		const ppResume2 = deferred();
		beforeListingReached = ppReach2.resolve;
		pauseBeforeListing = ppResume2.promise;
		const ppMark2 = pausedWorkflow.markStart([subAppDir]);
		const ppPrep2 = pausedWorkflow.prepare([subAppDir], ppMark2);
		await ppReach2.promise;
		await fsWrite(prePrepTarget, 'def pp :: i64 = 3\n'); // same 18 bytes!
		await utimes(prePrepTarget, preservedSec, preservedSec); // preserved mtime!
		ppResume2.resolve();
		const ppStart2 = await ppPrep2; // `prepare` captured `'def pp :: i64 = 3\n'`, AFTER `markStart`!
		const beforePpCount2 = pausedWorkflow.processedCount(prePrepTarget);
		pausedSources.changed.forEach(fn => fn({ fsPath: prePrepTarget, scheme: 'file' })); // arrives AFTER `prepare`!
		await until(() => pausedWorkflow.processedCount(prePrepTarget) > beforePpCount2, 'rewrite notification after prepare');
		await pausedWorkflow.publishDiagnostics(subAppDir, subLocalDiag, ppStart2);
		pausedWorkflow.endRun(ppStart2);
		assert.equal(realDiagnostics.get(subAppMain), undefined, 'preserved-mtime/size rewrite notified after prepare must drop diagnostics');

		// (F) First-run unindexed source rewritten after `markStart` before `prepare` reads it drops diagnostics even when
		//     its watcher notification arrives AFTER `prepare`, AND excess `..` at filesystem root (`../../...`) continues
		//     dependency traversal like `src/driver/project.rs`:
		const unidxLateDir = path.join(tempDir, 'unidx-late-proj');
		await mkdir(unidxLateDir, { recursive: true });
		const unidxLateMain = path.join(unidxLateDir, 'Main.tz');
		await fsWrite(unidxLateMain, 'def ul :: i64 = 1\n');
		let pauseLateList: Promise<void> | undefined;
		let lateListReached: (() => void) | undefined;
		const unidxLateWf = loaded.registerWorkflow(
			{ subscriptions, extensionUri: { fsPath: unidxLateDir, scheme: 'file' }, asAbsolutePath: (p: string) => p },
			{ appendLine() {}, append() {}, show() {} },
			{
				readDirectory: async (dir: string) => {
					if (pauseLateList && dir === unidxLateDir) {
						const w = pauseLateList;
						pauseLateList = undefined;
						lateListReached?.();
						await w;
					}
					const entries = await fsReaddir(dir, { withFileTypes: true });
					return entries.map(entry => ({
						name: entry.name,
						kind: (entry.isSymbolicLink() ? 'symlink' : entry.isDirectory() ? 'directory' : entry.isFile() ? 'file' : 'other') as 'file' | 'directory' | 'symlink' | 'other',
					}));
				},
			},
		);
		const unidxLateSources = realWatchers.filter(w => typeof w.pattern === 'string' && w.pattern.includes('{*.tz')).at(-1)!;
		const ulReach = deferred();
		const ulResume = deferred();
		lateListReached = ulReach.resolve;
		pauseLateList = ulResume.promise;
		const ulMark = unidxLateWf.markStart([unidxLateDir]);
		const ulPrep = unidxLateWf.prepare([unidxLateDir], ulMark);
		await ulReach.promise;
		await new Promise(resolve => setTimeout(resolve, 25)); // advance clock past `ulMark.started`
		await fsWrite(unidxLateMain, 'def ul :: i64 = 2\n'); // rewritten after `markStart`, before `prepare` reads it!
		ulResume.resolve();
		const ulStart = await ulPrep;
		const beforeUlCount = unidxLateWf.processedCount(unidxLateMain);
		unidxLateSources.changed.forEach(fn => fn({ fsPath: unidxLateMain, scheme: 'file' })); // delivered AFTER `prepare`!
		await until(() => unidxLateWf.processedCount(unidxLateMain) > beforeUlCount, 'late notification on first-run rewrite');
		const ulDiag = `${JSON.stringify({ severity: 'error', code: 'E2006', message: 'failed', path: unidxLateMain, span: { start: 0, end: 1 } })}\n`;
		await unidxLateWf.publishDiagnostics(unidxLateDir, ulDiag, ulStart);
		unidxLateWf.endRun(ulStart);
		assert.equal(realDiagnostics.get(unidxLateMain), undefined, 'first-run post-markStart rewrite notified after prepare must drop diagnostics');

		// Excess `..` segments reaching filesystem root continue traversal to reach a dot-prefixed dependency:
		const realTempDir = await fsRealpath(tempDir);
		const rootClampApp = path.join(realTempDir, 'root-clamp-app');
		const rootClampDep = path.join(realTempDir, '.rootclamp', 'dep');
		await mkdir(rootClampApp, { recursive: true });
		await mkdir(rootClampDep, { recursive: true });
		const rootClampMain = path.join(rootClampApp, 'Main.tz');
		const rootClampCalc = path.join(rootClampDep, 'Calc.tz');
		await fsWrite(rootClampMain, 'def rc :: i64 = 1\n');
		await fsWrite(path.join(rootClampDep, 'Tsuzuri.toml'), '[package]\nname = "dep"\nversion = "0.1.0"\n');
		await fsWrite(rootClampCalc, 'export def c :: i64 = 1\n');
		const relFromRoot = path.relative(path.parse(rootClampDep).root, rootClampDep).split(path.sep).join('/');
		const excessUp = `${'../'.repeat(30)}${relFromRoot}`;
		await fsWrite(path.join(rootClampApp, 'Tsuzuri.toml'), `[package]\nname = "rc"\nversion = "0.1.0"\n\n[dependencies]\ndep = { path = "${excessUp}" }\n`);
		const loadedClamp = load('workflow', {
			vscode: {
				...vscodeReal,
				workspace: {
					...vscodeReal.workspace,
					workspaceFolders: [{ uri: { fsPath: realTempDir, scheme: 'file' }, name: 'real-root', index: 0 }],
					getWorkspaceFolder: (target: Uri) => core.inRoot(realTempDir, target.fsPath) ? { uri: { fsPath: realTempDir, scheme: 'file' } } : undefined,
				},
			},
			'./core': core,
			'./toolchain': { runCompiler: async () => passed, toolchain: async () => ({ compiler: 'tsuzuri', root: '.', env: {} }) },
		}, { setTimeout, clearTimeout });
		const rcWorkflow = loadedClamp.registerWorkflow(
			{ subscriptions, extensionUri: { fsPath: realTempDir, scheme: 'file' }, asAbsolutePath: (p: string) => p },
			{ appendLine() {}, append() {}, show() {} },
		);
		await rcWorkflow.ready();
		const rcSources = realWatchers.filter(w => typeof w.pattern === 'string' && w.pattern.includes('{*.tz')).at(-1)!;
		const rcRun = await rcWorkflow.begin([rootClampApp]);
		const rcDiag = `${JSON.stringify({ severity: 'error', code: 'E1003', message: 'err', path: rootClampCalc, span: { start: 0, end: 1 } })}\n`;
		await rcWorkflow.publishDiagnostics(rootClampApp, rcDiag, rcRun);
		rcWorkflow.endRun(rcRun);
		assert.equal(realDiagnostics.get(rootClampCalc)?.length, 1);
		await new Promise(resolve => setTimeout(resolve, 25));
		await fsWrite(rootClampCalc, 'export def c :: i64 = 2\n');
		rcSources.changed.forEach(fn => fn({ fsPath: rootClampCalc, scheme: 'file' }));
		await until(() => realDiagnostics.get(rootClampCalc) === undefined, 'excess .. at filesystem root must still track dot-prefixed dependency');
	} finally {
		subscriptions.forEach(item => item.dispose());
		await rm(tempDir, { recursive: true, force: true });
	}
});


