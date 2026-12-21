import * as assert from 'node:assert/strict';
import { chmod, mkdtemp, mkdir, readFile, writeFile, rm, symlink } from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';
import { affectsPackage, affectsRoot, assertSupportedHost, commandArguments, debugMapSupport, defaultNamespace, DirectoryEntry, directlyIn, directoryExists, endsInPath, inRoot, isMissingError, isNamespace, jsonLines, libraryModules, libraryQualifier, lldbLaunch, manifestPathDependencies, notifiesServer, parseManifestDependencies, plainPath, projectFile, ProjectRoot, projectRoot, ProjectRoots, reportedByServer, RootFileSystem, rootSpelling, reservedWords, runProcess, sourcePosition, sourceSelector, stampedFileTime, supportsDebug, supportsHost, testDebugArguments, testRunnerFiles, testRunnerPath } from '../core';

test('only the five supported hosts enable the IDE, with debugging disabled on Windows ARM64', () => {
	const supported = ['darwin-arm64', 'linux-arm64', 'linux-x64', 'win32-arm64', 'win32-x64'];
	for (const platform of ['darwin', 'linux', 'win32', 'freebsd', 'android', 'aix', 'openbsd', 'sunos', 'web']) {
		for (const architecture of ['x64', 'arm64', 'ia32', 'arm', 'riscv64', 'ppc64', 's390x']) {
			const host = `${platform}-${architecture}`;
			const expected = supported.includes(host);
			assert.equal(supportsHost(platform, architecture), expected, host);
			assert.equal(supportsDebug(platform, architecture), expected && host !== 'win32-arm64', host);
			if (expected) {
				assert.doesNotThrow(() => assertSupportedHost(platform, architecture), host);
			} else {
				assert.throws(() => assertSupportedHost(platform, architecture), {
					message: `Unsupported Tsuzuri extension host: ${host}. Supported hosts: ${supported.join(', ')}.`,
				});
			}
		}
	}
	assert.equal(supportsHost(), supported.includes(`${process.platform}-${process.arch}`));
	for (const action of ['check', 'build', 'run', 'test', 'wasm'] as const) {
		assert.ok(commandArguments(action, '/project').length);
	}
});

test('unsupported hosts fail activation and toolchain resolution before any IDE or compiler work', async () => {
	const sources = new Map(await Promise.all(['core', 'extension', 'toolchain'].map(async name =>
		[name, await readFile(path.join(__dirname, '..', `${name}.js`), 'utf8')] as const)));
	const modules = new Map<string, Record<string, unknown>>();
	const unexpected = () => { throw new Error('An unsupported host must not register IDE features or resolve a development compiler.'); };
	const vscode = {
		workspace: { isTrusted: true, getConfiguration: unexpected },
		window: { createOutputChannel: unexpected },
	};
	function load(name: string): Record<string, unknown> {
		const cached = modules.get(name);
		if (cached) { return cached; }
		const source = sources.get(name);
		assert.ok(source);
		const exports: Record<string, unknown> = {};
		modules.set(name, exports);
		runInNewContext(source, {
			exports,
			process: { platform: 'darwin', arch: 'x64' },
			require(id: string) {
				if (id === 'vscode') { return vscode; }
				if (id.startsWith('node:')) { return require(id); }
				if (sources.has(id.slice(2))) { return load(id.slice(2)); }
				return {};
			},
		});
		return exports;
	}
	for (const [module, name] of [['extension', 'activate'], ['toolchain', 'toolchain']]) {
		const invoke = load(module)[name];
		assert.ok(typeof invoke === 'function');
		await assert.rejects(async () => invoke({}), /Unsupported Tsuzuri extension host: darwin-x64\./);
	}
});

test('compiler arguments keep paths literal and debug builds unoptimized', () => {
	const root = path.join(os.tmpdir(), 'space & quote\' project');
	const args = commandArguments('debug', root, 3);
	assert.equal(args[1], root);
	assert.ok(args.includes('-O0'));
	assert.ok(args.includes('-g'));
	assert.ok(args.includes('--trap-info'));
	assert.ok(!args.includes('-O3'));
	assert.deepEqual(commandArguments('check', root, 0, true), ['check', root, '--deny-warnings']);
	assert.throws(() => commandArguments('build', root, 4));
});

test('debug launches load the LLDB formatters first and add macOS DWARF', () => {
	const launch = lldbLaunch('/p/.tsuzuri/debug/Main', '/ext/resources/lldb/tsuzuri_lldb.py', true, { initCommands: ['settings set a b'], preRunCommands: ['c'] }, 'darwin');
	assert.deepEqual(launch.initCommands, ['command script import "/ext/resources/lldb/tsuzuri_lldb.py"', 'settings set a b']);
	assert.deepEqual(launch.preRunCommands, ['c', 'target symbols add "/p/.tsuzuri/debug/Main.dwarf"']);
	assert.equal(launch.type, 'lldb');
	assert.equal(launch.terminal, 'integrated');
	// PB26: a `--debug-map` build has no `.dwarf`; LLDB reads the objects that its debug map names.
	assert.deepEqual(lldbLaunch('/p/Main', '/f.py', false, { preRunCommands: ['c'] }, 'darwin').preRunCommands, ['c']);
	const windows = lldbLaunch('C:\\p\\Main.exe', 'C:\\Program Files\\ext\\resources\\lldb\\tsuzuri_lldb.py', true, {}, 'win32');
	assert.deepEqual(windows.initCommands, ['command script import "C:/Program Files/ext/resources/lldb/tsuzuri_lldb.py"']);
	assert.deepEqual(windows.preRunCommands, []);
	assert.deepEqual(lldbLaunch('/p/Main', '/f.py', true, {}, 'linux').preRunCommands, []);
});

test('debug builds use --debug-map only with a compiler whose help lists it', () => {
	const before = '    -g, --debug-info        Emit source-level DWARF debug information\n    --deny-warnings        Fail\n';
	const after = `${before}    --debug-map            With -g for a macOS executable (build only): build from codegen units and\n                         leave the DWARF in their objects\n`;
	const none = { build: false, test: false };
	assert.deepEqual(debugMapSupport(''), none);
	assert.deepEqual(debugMapSupport(before), none);
	// PB23/PB26: a compiler whose option is for `build` only.
	assert.deepEqual(debugMapSupport(after), { build: true, test: false });
	assert.deepEqual(debugMapSupport(after.replaceAll('\n', '\r\n')), { build: true, test: false });
	// PB31: the first line of the option names the runner of a test.
	const runner = `${before}    --debug-map            With -g for a macOS executable (build) or test runner (test --index N -g -o):\n                         build from codegen units\n`;
	assert.deepEqual(debugMapSupport(runner), { build: true, test: true });
	assert.deepEqual(debugMapSupport(runner.replaceAll('\n', '\r\n')), { build: true, test: true });
	// A mention of the option in another option's text is not the option.
	assert.deepEqual(debugMapSupport('    --other                Unlike --debug-map, for tests\n'), none);
	// Another option that starts with the same words is not the option.
	assert.deepEqual(debugMapSupport('    --debug-map-format     Another option for test\n'), none);
});

test('debugging a test builds that test alone with debug information at a runner path of its own', () => {
	const root = path.join(os.tmpdir(), 'space & quote\' project');
	assert.deepEqual(testDebugArguments(root, 3, '42-1', false, 'linux'), ['test', root, '--index', '3', '-g', '-o', path.join(root, '.tsuzuri', 'test', 'runner-42-1'), '--json']);
	assert.equal(testDebugArguments(root, 0, '42-2', false, 'win32')[6], path.join(root, '.tsuzuri', 'test', 'runner-42-2.exe'));
	// PB31: with a compiler that takes it, a macOS runner keeps its DWARF in the objects of the build cache.
	assert.deepEqual(testDebugArguments(root, 3, '42-3', true, 'darwin'), ['test', root, '--index', '3', '-g', '--debug-map', '-o', path.join(root, '.tsuzuri', 'test', 'runner-42-3'), '--json']);
	// Concurrent debug runs never share a runner, and each run removes its runner and debug information.
	assert.notEqual(testRunnerPath(root, '42-1', 'linux'), testRunnerPath(root, '42-2', 'linux'));
	const linux = testRunnerPath(root, '42-1', 'linux');
	assert.deepEqual(testRunnerFiles(linux), [linux, `${linux}.dwarf`]);
	const windows = testRunnerPath(root, '42-2', 'win32');
	assert.deepEqual(testRunnerFiles(windows), [windows, `${windows}.dwarf`, path.join(root, '.tsuzuri', 'test', 'runner-42-2.pdb')]);
});

test('new projects suggest a PascalCase namespace and accept identifiers joined by ::', () => {
	for (const [folder, namespace] of [['my-app', 'MyApp'], ['MyApp', 'MyApp'], ['hello_world', 'HelloWorld'], ['ex1', 'Ex1'], ['2024 app', 'App'], ['\u65e5\u672c', 'App']]) {
		assert.equal(defaultNamespace(folder), namespace, folder);
	}
	for (const text of ['Sample', 'Acme::Tools', 'lower::case_1', 'Acme::_internal', 'Acme::Maybe', 'Acme::std', 'Std', 'Tasks', 'Task', 'Acme::Task', 'task']) {
		assert.ok(isNamespace(text), text);
	}
	for (const text of ['', '1st', 'Acme.Tools', 'Acme::::Tools', 'Acme:Tools', 'Acme::', 'my-app', 'A::'.repeat(16) + 'A', 'Acme::_', 'Acme::match', 'Maybe', 'IO::Extra', 'std', 'std::Extra']) {
		assert.ok(!isNamespace(text), text);
	}
});

test('static completions offer library members after a module but leave namespace paths to the language server', () => {
	for (const [prefix, module] of [['let x = Maybe.ma', 'Maybe'], ['IO.', 'IO'], ['Holder { value:Maybe.ma', 'Maybe'], ['let x = std::Maybe.ma', 'Maybe'], ['(std::IO.', 'IO'], ['Sample::Maybe.ma', undefined], ['Sample::std::Maybe.ma', undefined], ['Sample::Shape.Maybe.', undefined], ['Shape.Maybe.ma', undefined], ['let x = maybe.', undefined], ['Sample::', undefined]]) {
		assert.equal(libraryQualifier(prefix!), module, prefix);
	}
	for (const prefix of ['Sample::', 'Sample::Fe', 'let ys = x::x', 'def f::Demo::', 'def f::Demo::Sh', 'rec go::Demo::Shapes::']) {
		assert.ok(endsInPath(prefix), prefix);
	}
	for (const prefix of ['def main :: ', 'Sample::Shape.ar', 'let x = Maybe.', 'def f::', 'def f::i', 'export def f::i6', 'rec go::', 'and step::De']) {
		assert.ok(!endsInPath(prefix), prefix);
	}
});

test('namespace rules use the lexer reserved words and reserved standard library modules', async () => {
	const repository = path.resolve(__dirname, '../../..');
	const lexer = await readFile(path.join(repository, 'src/lexer.rs'), 'utf8');
	const identifier = lexer.slice(lexer.indexOf('fn identifier'), lexer.indexOf('name => TokenKind::Ident'));
	assert.deepEqual([...identifier.matchAll(/"(\w+)" => TokenKind::/g)].map(match => match[1]).sort(), [...reservedWords].sort());
	const stdlib = await readFile(path.join(repository, 'crates/tsuzuri-stdlib/src/lib.rs'), 'utf8');
	const start = stdlib.indexOf('pub const RESERVED_MODULES');
	const modules = stdlib.slice(start, stdlib.indexOf('];', start));
	assert.deepEqual([...modules.matchAll(/"(\w+)"/g)].map(match => match[1]).sort(), [...libraryModules].sort());
});

test('project root respects nested projects and source subdirectories', async () => {
	const root = await mkdtemp(path.join(os.tmpdir(), 'tsuzuri-project-'));
	const loose = await mkdtemp(path.join(os.tmpdir(), 'tsuzuri-loose-'));
	try {
		const app = path.join(root, 'app');
		await mkdir(path.join(app, 'Geometry'), { recursive: true });
		await writeFile(path.join(app, 'Main.tz'), '42');
		const file = path.join(app, 'Geometry', 'Point.tz');
		await writeFile(file, '');
		assert.equal(await projectRoot(file, root), app);
		assert.equal(await projectRoot(path.join(app, 'Geometry', 'Unsaved.tz'), root), app);
		await writeFile(path.join(root, 'Library.tz'), '');
		assert.equal(await projectRoot(path.join(root, 'Library.tz'), root), root);
		// G40 D1: a file without a marker takes the highest directory that contains no other project.
		await mkdir(path.join(root, 'scratch'));
		await writeFile(path.join(root, 'scratch', 'Try.tz'), '');
		assert.equal(await projectRoot(path.join(root, 'scratch', 'Try.tz'), root), path.join(root, 'scratch'));
		// A file beside the package stays at the folder, which is a remaining root (G40 spec 1.4); a marked root never is,
		// also with another package below it.
		assert.deepEqual(await new ProjectRoots().find(path.join(root, 'Library.tz'), root), { root, remaining: true });
		assert.deepEqual(await new ProjectRoots().find(path.join(root, 'scratch', 'Try.tz'), root), { root: path.join(root, 'scratch'), remaining: false });
		await mkdir(path.join(app, 'lib'));
		await writeFile(path.join(app, 'lib', 'Tsuzuri.toml'), '');
		assert.deepEqual(await new ProjectRoots().find(path.join(app, 'Main.tz'), root), { root: app, remaining: false });
		assert.deepEqual(await new ProjectRoots().find(path.join(app, 'Geometry', 'Point.tz'), root), { root: app, remaining: false });
		// Outside every workspace folder, the file's directory is the root, and a remaining one when it holds a project.
		assert.deepEqual(await new ProjectRoots().find(path.join(root, 'Notes.tz')), { root, remaining: true });
		assert.deepEqual(await new ProjectRoots().find(path.join(root, 'scratch', 'Try.tz')), { root: path.join(root, 'scratch'), remaining: false });
		// An unsaved file in a directory that does not exist. Such a root has no client or test root (G40 D4).
		assert.deepEqual(await new ProjectRoots().find(path.join(root, 'missing', 'deeper', 'New.tz'), root), { root: path.join(root, 'missing'), remaining: false });
		assert.equal(await directoryExists(path.join(root, 'missing')), false);
		assert.equal(await directoryExists(path.join(root, 'Library.tz')), false);
		assert.equal(await directoryExists(path.join(root, 'Library.tz', 'below')), false);
		assert.equal(await directoryExists(root), true);
		// A folder without a package keeps one root for every file, as before.
		await mkdir(path.join(loose, 'a', 'b'), { recursive: true });
		await writeFile(path.join(loose, 'a', 'X.tz'), '');
		await writeFile(path.join(loose, 'Top.tz'), '');
		assert.equal(await projectRoot(path.join(loose, 'a', 'X.tz'), loose), loose);
		assert.equal(await projectRoot(path.join(loose, 'a', 'b', 'Y.tz'), loose), loose);
		assert.deepEqual(await new ProjectRoots().find(path.join(loose, 'Top.tz'), loose), { root: loose, remaining: false });
		if (process.platform !== 'win32') {
			// Module discovery stops at a directory or source symbolic link, so a folder with one holds another project.
			await mkdir(path.join(loose, 'real'));
			await symlink(path.join(loose, 'real'), path.join(loose, 'linked'));
			assert.equal(await projectRoot(path.join(loose, 'a', 'X.tz'), loose), path.join(loose, 'a'));
			await rm(path.join(loose, 'linked'));
			await writeFile(path.join(loose, 'real', 'data.txt'), '');
			await symlink(path.join(loose, 'real', 'data.txt'), path.join(loose, 'data.txt'));
			assert.equal(await projectRoot(path.join(loose, 'a', 'X.tz'), loose), loose);
			await symlink(path.join(loose, 'real', 'Gone.tz'), path.join(loose, 'Broken.tz'));
			assert.equal(await projectRoot(path.join(loose, 'a', 'X.tz'), loose), path.join(loose, 'a'));
		}
	} finally {
		await rm(root, { recursive: true, force: true });
		await rm(loose, { recursive: true, force: true });
	}
});

/**
 * A file system of directories and their entries, which counts the directories that it lists. A case-insensitive one
 * (macOS and Windows by default) finds a file under any case of its name, as `access` does there. A directory can be
 * unreadable (it cannot be listed) or unsearchable (nothing in it can be inspected, and no directory below it listed).
 */
class VirtualFileSystem implements RootFileSystem {
	readonly directories = new Map<string, DirectoryEntry[]>();
	readonly unreadable = new Set<string>();
	readonly unsearchable = new Set<string>();
	lists = 0;
	/** A directory whose listing, once taken, is returned only after `resume`: a change can come meanwhile. */
	pause?: { directory: string; listed: () => void; resume: Promise<void> };
	constructor(readonly top: string, readonly caseInsensitive = false) { this.directories.set(top, []); }
	add(file: string, kind: DirectoryEntry['kind'] = 'file', target?: DirectoryEntry['target']) {
		const parent = path.dirname(file);
		if (!this.directories.has(parent)) { this.add(parent, 'directory'); }
		this.directories.get(parent)!.push({ name: path.basename(file), kind, target });
		if (kind === 'directory') { this.directories.set(file, []); }
	}
	remove(file: string) {
		const entries = this.directories.get(path.dirname(file))!;
		entries.splice(entries.findIndex(entry => entry.name === path.basename(file)), 1);
	}
	async list(directory: string) {
		this.lists++;
		if (this.unreadable.has(directory) || this.unsearchable.has(path.dirname(directory))) {
			throw Object.assign(new Error(`EACCES: ${directory}`), { code: 'EACCES' });
		}
		const entries = this.directories.get(directory);
		if (!entries) { throw Object.assign(new Error(`ENOENT: ${directory}`), { code: 'ENOENT' }); }
		const listing = [...entries];
		const pause = this.pause;
		if (pause?.directory === directory) {
			this.pause = undefined;
			pause.listed();
			await pause.resume;
		}
		return listing;
	}
	/** The entry of `file`, under the volume's case rule; none in a directory that cannot be searched. */
	private entry(file: string) {
		if (this.unsearchable.has(path.dirname(file))) { return undefined; }
		const fold = (name: string) => this.caseInsensitive ? name.toLowerCase() : name;
		return this.directories.get(path.dirname(file))?.find(entry => fold(entry.name) === fold(path.basename(file)));
	}
	async exists(file: string) { return this.entry(file) !== undefined; }
	async isDirectory(file: string) { return this.directories.has(file); }
	async isRegularFile(file: string) { return this.entry(file)?.kind === 'file'; }
}

test('a folder that module discovery cannot read within its limits counts as one that holds another project', async () => {
	const top = path.resolve('/w');
	const notes = path.join(top, 'notes', 'X.tz');
	const rootOf = (files: VirtualFileSystem) => new ProjectRoots(files).find(notes, top).then(found => found.root);
	const tree = () => { const files = new VirtualFileSystem(top); files.add(notes); return files; };
	// 1024 directories with the root are read, the 1025th is not.
	const wide = tree();
	for (let index = 0; index < 1022; index++) { wide.add(path.join(top, 'many', `d${index}`), 'directory'); }
	assert.equal(wide.directories.size, 1025);
	assert.equal(await rootOf(wide), path.join(top, 'notes'));
	wide.remove(path.join(top, 'many', 'd0'));
	assert.equal(await rootOf(wide), top);
	// A directory 15 segments below the root is read, one 16 segments below is not.
	const deep = tree();
	const chain = Array.from({ length: 15 }, (_, index) => `s${index}`);
	deep.add(path.join(top, ...chain), 'directory');
	assert.equal(await rootOf(deep), top);
	deep.add(path.join(top, ...chain, 's15'), 'directory');
	assert.equal(await rootOf(deep), path.join(top, 'notes'));
	// Source and directory symbolic links, broken ones included, and sources that are not regular files stop module
	// discovery; a link to another file does not.
	for (const [name, kind, target, holds] of [
		['Link.tz', 'symlink', 'file', true], ['linked', 'symlink', 'directory', true], ['broken', 'symlink', undefined, true],
		['data.txt', 'symlink', 'file', false], ['fifo', 'symlink', 'other', false], ['Pipe.tz', 'other', undefined, true], ['socket', 'other', undefined, false],
	] as const) {
		const files = tree();
		files.add(path.join(top, 'sub', name), kind, target);
		assert.equal(await rootOf(files), holds ? path.join(top, 'notes') : top, name);
	}
	// Module discovery reads no name that starts with '.', and no knowledge graph's directory.
	const hidden = tree();
	hidden.add(path.join(top, '.git', 'Main.tz'));
	hidden.add(path.join(top, 'target', 'tz', 'kg', '.tsuzuri-kg'));
	hidden.add(path.join(top, 'target', 'tz', 'kg', 'Main.tz'));
	assert.equal(await rootOf(hidden), top);
	hidden.add(path.join(top, 'target', 'Main.tz'));
	assert.equal(await rootOf(hidden), path.join(top, 'notes'));
	// An unsaved file in a directory that does not exist: the directory is empty.
	const unlisted = new VirtualFileSystem(top);
	assert.deepEqual(await new ProjectRoots(unlisted).find(path.join(top, 'gone', 'New.tz'), top), { root: top, remaining: false });
});

test('a knowledge graph is told by its marker as module discovery tells it, also when it cannot be listed or searched', async () => {
	const top = path.resolve('/w');
	const notes = path.join(top, 'notes', 'X.tz');
	const graph = path.join(top, 'target', 'tz', 'kg');
	const marker = path.join(graph, '.tsuzuri-kg');
	// `collect_sources` checks a directory's marker with `symlink_metadata` before it lists the directory: it skips one
	// whose marker is a regular file, also when the directory cannot be listed, and lists any other, which fails when the
	// directory cannot be listed or a directory below it cannot be read. A marker that is a link or a directory does not
	// count, and neither does one in a directory that cannot be searched.
	for (const [label, build, holds, caseInsensitive] of [
		['a graph', files => files.add(marker), false],
		['a graph that cannot be listed', files => { files.add(marker); files.unreadable.add(graph); }, false],
		['a directory without a marker that cannot be listed', files => { files.add(graph, 'directory'); files.unreadable.add(graph); }, true],
		['a linked marker in a directory that cannot be listed', files => { files.add(marker, 'symlink', 'file'); files.unreadable.add(graph); }, true],
		['a directory marker in a directory that cannot be listed', files => { files.add(marker, 'directory'); files.unreadable.add(graph); }, true],
		['a marker in a directory that cannot be searched, with a directory in it', files => {
			files.add(marker); files.add(path.join(graph, 'nodes'), 'directory'); files.unsearchable.add(graph);
		}, true],
		['a marker in a directory that cannot be searched, with a file in it', files => {
			files.add(marker); files.add(path.join(graph, 'manifest.json')); files.unsearchable.add(graph);
		}, false],
		['a marker under another case, on a case-insensitive volume', files => { files.add(path.join(graph, '.TSUZURI-KG')); files.add(path.join(graph, 'Main.tz')); }, false, true],
		['a marker under another case, on a case-sensitive volume', files => { files.add(path.join(graph, '.TSUZURI-KG')); files.add(path.join(graph, 'Main.tz')); }, true, false],
	] as [string, (files: VirtualFileSystem) => void, boolean, boolean?][]) {
		const files = new VirtualFileSystem(top, caseInsensitive);
		files.add(notes);
		build(files);
		assert.deepEqual(await new ProjectRoots(files).find(notes, top), { root: holds ? path.join(top, 'notes') : top, remaining: false }, label);
	}
	// A graph that was the folder of a lookup first is skipped as well by the scan of a folder above it, which takes what
	// the lookup found.
	const files = new VirtualFileSystem(top);
	files.add(notes);
	files.add(marker);
	files.unreadable.add(graph);
	const roots = new ProjectRoots(files);
	assert.deepEqual(await roots.find(path.join(graph, 'Notes.tz'), top), { root: graph, remaining: true });
	assert.deepEqual(await roots.find(notes, top), { root: top, remaining: false });
	// The same on the disk of this host, where permissions apply (not on Windows, and not to the superuser).
	if (process.platform === 'win32' || process.getuid?.() === 0) { return; }
	const disk = await mkdtemp(path.join(os.tmpdir(), 'tsuzuri-graph-'));
	const locked: string[] = [];
	const lock = async (directory: string, mode: number) => { await chmod(directory, mode); locked.push(directory); };
	try {
		const tree = async (name: string) => {
			const folder = path.join(disk, name);
			await mkdir(path.join(folder, 'notes'), { recursive: true });
			await mkdir(path.join(folder, 'target', 'tz', 'kg'), { recursive: true });
			await writeFile(path.join(folder, 'notes', 'X.tz'), '');
			return { folder, kg: path.join(folder, 'target', 'tz', 'kg') };
		};
		const rootOn = async (folder: string) => path.relative(folder, await projectRoot(path.join(folder, 'notes', 'X.tz'), folder)) || '.';
		const unlisted = await tree('unlisted');
		await writeFile(path.join(unlisted.kg, '.tsuzuri-kg'), '');
		await lock(unlisted.kg, 0o311);
		assert.equal(await rootOn(unlisted.folder), '.', 'a graph that cannot be listed');
		const plain = await tree('plain');
		await lock(plain.kg, 0o311);
		assert.equal(await rootOn(plain.folder), 'notes', 'a directory without a marker that cannot be listed');
		const linked = await tree('linked');
		await writeFile(path.join(linked.folder, 'target', 'tz', 'real'), '');
		await symlink(path.join('..', 'real'), path.join(linked.kg, '.tsuzuri-kg'));
		await lock(linked.kg, 0o311);
		assert.equal(await rootOn(linked.folder), 'notes', 'a linked marker in a directory that cannot be listed');
		const unsearched = await tree('unsearched');
		await writeFile(path.join(unsearched.kg, '.tsuzuri-kg'), '');
		await mkdir(path.join(unsearched.kg, 'nodes'));
		await lock(unsearched.kg, 0o644);
		assert.equal(await rootOn(unsearched.folder), 'notes', 'a marker in a directory that cannot be searched, with a directory in it');
	} finally {
		for (const directory of locked) { await chmod(directory, 0o755); }
		await rm(disk, { recursive: true, force: true });
	}
});

test('project roots read each directory once until a change that module discovery can see', async () => {
	const top = path.resolve('/w');
	const notes = path.join(top, 'notes', 'X.tz');
	const files = new VirtualFileSystem(top);
	files.add(notes);
	for (let index = 0; index < 4095; index++) { files.add(path.join(top, 'src', `S${index}.tz`)); }
	const roots = new ProjectRoots(files);
	assert.deepEqual(await roots.find(notes, top), { root: top, remaining: false });
	const lists = files.lists;
	assert.ok(lists > 0);
	assert.deepEqual(await roots.find(notes, top), { root: top, remaining: false });
	assert.deepEqual(await roots.find(path.join(top, 'notes', 'Other.tz'), top), { root: top, remaining: false });
	assert.deepEqual(await roots.find(path.join(top, 'Top.tz'), top), { root: top, remaining: false });
	assert.equal(files.lists, lists);
	// A marker below the folder shows after the change clears the cache.
	files.add(path.join(top, 'app', 'Main.tz'));
	assert.equal((await roots.find(notes, top)).root, top);
	assert.equal(roots.changed(top, path.join(top, 'app')), true);
	assert.deepEqual(await roots.find(notes, top), { root: path.join(top, 'notes'), remaining: false });
	assert.deepEqual(await roots.find(path.join(top, 'Top.tz'), top), { root: top, remaining: true });
	files.remove(path.join(top, 'app'));
	assert.equal(roots.changed(top, path.join(top, 'app')), true);
	assert.equal((await roots.find(notes, top)).root, top);
	// 4096 sources are read, the 4097th is not: a created source splits the root, and its deletion joins it again.
	const extra = path.join(top, 'src', 'Extra.tz');
	files.add(extra);
	assert.equal((await roots.find(notes, top)).root, top);
	assert.equal(roots.changed(top, extra), true);
	assert.equal((await roots.find(notes, top)).root, path.join(top, 'notes'));
	files.remove(extra);
	assert.equal(roots.changed(top, extra), true);
	assert.equal((await roots.find(notes, top)).root, top);
	// Changes that module discovery does not read keep the cache: names that start with '.' and knowledge graphs.
	const kept = files.lists;
	for (const file of [path.join(top, '.git', 'index.lock'), path.join(top, 'src', '.cache'), path.join(top, 'target', 'tz', 'kg'), path.join(top, 'app', '.tsuzuri', 'bin')]) {
		assert.equal(roots.changed(top, file), false, file);
	}
	assert.equal((await roots.find(notes, top)).root, top);
	assert.equal(files.lists, kept);
});

test('a directory that a scan listed is not listed again for a file opened in it later, and the roots stay the same', async () => {
	const top = path.resolve('/w');
	const files = new VirtualFileSystem(top);
	for (const file of ['a/X.tz', 'b/Y.tz', 'b/c/Z.tz', 'b/c/d/W.tz']) { files.add(path.join(top, file)); }
	const roots = new ProjectRoots(files);
	assert.deepEqual(await roots.find(path.join(top, 'a', 'X.tz'), top), { root: top, remaining: false });
	// The scan of the folder for a/X.tz listed b/ and the directories below it; a file opened there lists none again.
	const lists = files.lists;
	for (const file of ['b/Y.tz', 'b/c/Z.tz', 'b/c/d/W.tz']) {
		assert.deepEqual(await roots.find(path.join(top, file), top), { root: top, remaining: false }, file);
	}
	assert.equal(files.lists, lists);
	// Each file has the root that a lookup of its own finds, in either order of the lookups: with a marker beside the
	// files, at the limits of the directories and the depth, which the folder reaches and a directory below it does not.
	const tree = (sources: string[]) => {
		const files = new VirtualFileSystem(top);
		for (const file of sources) { files.add(path.join(top, file)); }
		return files;
	};
	const wide = tree(['notes/X.tz', 'many/M.tz', 'many/d0/D.tz', 'b/c/Y.tz']);
	for (let index = 1; index < 1021; index++) { wide.add(path.join(top, 'many', `d${index}`), 'directory'); }
	const chain = Array.from({ length: 16 }, (_, index) => `s${index}`);
	for (const files of [
		tree(['a/X.tz', 'b/c/Y.tz', 'b/pkg/Main.tz', 'b/pkg/Util.tz', 'b/Z.tz', 'd/e/f/W.tz', 'Top.tz']),
		wide,
		tree(['notes/X.tz', 's0/F.tz', `${chain.join('/')}/G.tz`, `${chain.slice(0, 8).join('/')}/H.tz`]),
	]) {
		const sources = [...files.directories].flatMap(([directory, entries]) =>
			entries.filter(entry => entry.kind === 'file').map(entry => path.join(directory, entry.name)));
		const alone = await Promise.all(sources.map(file => new ProjectRoots(files).find(file, top)));
		for (const order of [sources, [...sources].reverse()]) {
			const shared = new ProjectRoots(files);
			for (const file of order) { assert.deepEqual(await shared.find(file, top), alone[sources.indexOf(file)], file); }
		}
	}
});

test('a workspace folder that does not exist is its own root, and nothing above it is read', async () => {
	// A workspace folder deleted while VS Code has it open, as Test Project, the commands, and the tasks without an active
	// file look it up: the folder above it holds other projects.
	const top = path.resolve('/home/projects');
	const files = new VirtualFileSystem(top);
	files.add(path.join(top, 'other', 'Main.tz'));
	files.add(path.join(top, 'Notes.tz'));
	const folder = path.join(top, 'gone');
	assert.deepEqual(await new ProjectRoots(files).find(folder, folder), { root: folder, remaining: false });
	assert.equal(files.lists, 1);
	assert.equal(await projectRoot(folder, folder, new ProjectRoots(files)), folder);
});

test('a root that was read while a change cleared the cache is read again before it is used', async () => {
	const top = path.resolve('/w');
	const notes = path.join(top, 'notes', 'X.tz');
	const app = path.join(top, 'app');
	const files = new VirtualFileSystem(top);
	files.add(notes);
	files.add(path.join(app, 'Util.tz'));
	const roots = new ProjectRoots(files);
	let listed!: () => void, resume!: () => void;
	const reached = new Promise<void>(resolve => { listed = resolve; });
	files.pause = { directory: app, listed, resume: new Promise<void>(resolve => { resume = resolve; }) };
	const used: ProjectRoot[] = [];
	const settled = roots.settled(() => roots.find(notes, top), found => { used.push(found); return found.root; });
	// The scan of the folder has listed app/ without a marker. A marker is created there, and its event clears the cache
	// before the lookup ends: a client started from that lookup would serve the folder beside the clients of the new roots.
	await reached;
	files.add(path.join(app, 'Main.tz'));
	assert.equal(roots.changed(top, path.join(app, 'Main.tz')), true);
	resume();
	assert.equal(await settled, path.join(top, 'notes'));
	assert.deepEqual(used, [{ root: path.join(top, 'notes'), remaining: false }]);
	// Without a change meanwhile, the lookup runs once, from the cache.
	const lists = files.lists;
	assert.equal(await roots.settled(() => roots.find(notes, top), found => found.root), path.join(top, 'notes'));
	assert.equal(files.lists, lists);
});

test('a marker that the volume finds under another case of its name holds another project', async () => {
	const top = path.resolve('/w');
	const app = path.join(top, 'app');
	const scratch = path.join(top, 'scratch');
	for (const caseInsensitive of [true, false]) {
		for (const marker of ['tsuzuri.toml', 'main.tz', 'MAIN.TZ']) {
			const files = new VirtualFileSystem(top, caseInsensitive);
			files.add(path.join(scratch, 'Try.tz'));
			files.add(path.join(app, marker));
			const roots = new ProjectRoots(files);
			const label = `${marker}, case-insensitive: ${caseInsensitive}`;
			// The walk up finds the marker under the volume's case rule, as the compiler does, so the scan
			// counts it too: otherwise the folder's client would serve the package's files beside the package's own.
			assert.deepEqual(await roots.find(path.join(app, 'Util.tz'), top), { root: caseInsensitive ? app : top, remaining: false }, label);
			assert.deepEqual(await roots.find(path.join(scratch, 'Try.tz'), top), { root: caseInsensitive ? scratch : top, remaining: false }, label);
			assert.deepEqual(await roots.find(path.join(top, 'Notes.tz'), top), { root: top, remaining: caseInsensitive }, label);
		}
	}
	// The same on the disk of this host, whichever case rule its temporary directory has.
	const disk = await mkdtemp(path.join(os.tmpdir(), 'tsuzuri-case-'));
	try {
		await mkdir(path.join(disk, 'app'));
		await mkdir(path.join(disk, 'scratch'));
		await writeFile(path.join(disk, 'app', 'tsuzuri.toml'), '');
		const insensitive = await projectRoot(path.join(disk, 'app', 'Util.tz'), disk) === path.join(disk, 'app');
		assert.equal(await projectRoot(path.join(disk, 'scratch', 'Try.tz'), disk), insensitive ? path.join(disk, 'scratch') : disk);
	} finally { await rm(disk, { recursive: true, force: true }); }
});

test('a remaining root serves only the files directly in it', () => {
	assert.ok(directlyIn('/w/loose', '/w/loose/Notes.tz', 'linux'));
	assert.ok(directlyIn('/w/loose', '/w/loose/..Notes.tz', 'linux'));
	for (const file of ['/w/loose', '/w/loose/App/Main.tz', '/w/loose/scratch/Try.tz', '/w/other/Notes.tz', '/w/Notes.tz', '/w/loose2/Notes.tz']) {
		assert.ok(!directlyIn('/w/loose', file, 'linux'), file);
	}
	assert.ok(directlyIn('c:\\w\\loose', 'C:\\W\\Loose\\Notes.tz', 'win32'));
	assert.ok(!directlyIn('c:\\w\\loose', 'C:\\w\\loose\\App\\Main.tz', 'win32'));
	assert.equal(sourceSelector('/w/a [b] {c}', false), '/w/a [[]b[]] [{]c[}]/**/*.{tz,tt,tc}');
	assert.equal(sourceSelector('/w/loose', true), '/w/loose/*.{tz,tt,tc}');
	assert.equal(sourceSelector('C:\\w\\loose', true), 'C:/w/loose/*.{tz,tt,tc}');
});

test('run results belong to the roots that contain their files, and deletions that module discovery reads change a root', () => {
	assert.ok(inRoot('/w/app', '/w/app', 'linux'));
	assert.ok(inRoot('/w/app', '/w/app/Main.tz', 'linux'));
	assert.ok(inRoot('/w/app', '/w/app/lib/Calc.tz', 'darwin'));
	assert.ok(inRoot('/w/app', '/w/app/..data/Calc.tz', 'linux'));
	for (const file of ['/w/lib/Calc.tz', '/w/application/Main.tz', '/w', '/other/app/Main.tz']) {
		assert.ok(!inRoot('/w/app', file, 'linux'), file);
	}
	// Windows compares paths without case, as its file systems do, and another drive is never inside.
	assert.ok(inRoot('c:\\w\\app', 'C:\\W\\App\\Main.tz', 'win32'));
	assert.ok(!inRoot('c:\\w\\app', 'd:\\w\\app\\Main.tz', 'win32'));
	assert.ok(!inRoot('c:\\w\\app', 'c:\\w\\lib\\Calc.tz', 'win32'));
	for (const file of ['/w/app/Main.tz', '/w/app/Geometry', '/w/app/target', '/w/app/target/Main.tz', '/w/app/target/tzx/a', '/w/app']) {
		assert.ok(affectsRoot('/w/app', file, 'linux'), file);
	}
	// Module discovery reads no name that starts with '.', and each build rewrites the knowledge graph in target/tz/, also
	// of a package under the root or, for a deletion outside every root, under its workspace folder.
	for (const file of ['/w/app/.tsuzuri', '/w/app/.tsuzuri/test/runner-1', '/w/app/Geometry/.hidden/Point.tz', '/w/app/target/tz/kg', '/w/app/target/tz/kg/nodes.jsonl', '/w/app/lib/target/tz/kg', '/w/lib/Calc.tz']) {
		assert.ok(!affectsRoot('/w/app', file, 'linux'), file);
	}
	// Outside a knowledge graph, module discovery reads target/tz/ like any other directory: a deleted folder of sources there
	// changes the project (Copilot review of PR #119).
	for (const file of ['/w/app/lib/target/tz', '/w/app/lib/target/Calc.tz', '/w/app/lib/tz/kg', '/w/app/target/tz/gen', '/w/app/target/tz/gen/Gen.tz', '/w/app/target/tz/kgx', '/w/app/lib/target/tz/gen']) { assert.ok(affectsRoot('/w/app', file, 'linux'), file); }
	assert.ok(!affectsRoot('c:\\w\\app', 'C:\\w\\app\\target\\tz\\kg', 'win32'));
	assert.ok(affectsRoot('c:\\w\\app', 'C:\\w\\app\\Shapes', 'win32'));
	for (const file of ['Main.tz', 'lib/Calc.tt', 'Show.tc', 'Tsuzuri.toml', 'C:\\w\\Main.tz', '/w/app/Tsuzuri.lock', 'C:\\w\\Tsuzuri.lock', 'Tsuzuri.lock']) { assert.ok(projectFile(file), file); }
	for (const file of ['README.md', 'Main.tzx', 'main.c', 'Tsuzuri.toml.bak', 'tz', '/w/app/Cargo.lock', '/w/app/MyTsuzuri.lock', 'Tsuzuri.lock.bak']) { assert.ok(!projectFile(file), file); }
});

test('the language server hears of every source and manifest event, and of the other deletions that can change its root', () => {
	// The source watcher reported these before G39 added the delete watcher of '**'; module discovery reads sources under
	// target/tz/ outside a knowledge graph, so they are not filtered.
	for (const file of ['/w/app/Main.tz', '/w/app/target/tz/gen/Gen.tz', '/w/app/target/tz/kg/Show.tc', '/w/app/.hidden/Point.tt', '/w/app/lib/Tsuzuri.toml', '/w/app/Geometry', '/w/app/target', '/w/app/target/tz/gen', '/w/app/target/tz']) {
		assert.ok(notifiesServer('/w/app', file, 'linux'), file);
	}
	for (const file of ['/w/app/.tsuzuri', '/w/app/.tsuzuri/test/runner-1', '/w/app/target/tz/kg', '/w/app/target/tz/kg/nodes.jsonl', '/w/app/.git']) {
		assert.ok(!notifiesServer('/w/app', file, 'linux'), file);
	}
	assert.ok(notifiesServer('c:\\w\\app', 'C:\\w\\app\\target\\tz\\gen\\Gen.tz', 'win32'));
	assert.ok(notifiesServer('c:\\w\\app', 'C:\\w\\app\\target\\tz\\gen', 'win32'));
	assert.ok(!notifiesServer('c:\\w\\app', 'C:\\w\\app\\target\\tz\\kg', 'win32'));
});

test('compiler paths are spelled as VS Code names the project: no verbatim prefix, under the root as opened', () => {
	// fs::canonicalize makes the compiler's paths verbatim on Windows (G39 Phase 1 found it in the Windows CI).
	assert.equal(plainPath('\\\\?\\D:\\a\\Tsuzuri\\Main.tz'), 'D:\\a\\Tsuzuri\\Main.tz');
	assert.equal(plainPath('\\\\?\\UNC\\server\\share\\Main.tz'), '\\\\server\\share\\Main.tz');
	assert.equal(plainPath('\\\\?\\GLOBALROOT\\Device\\X'), '\\\\?\\GLOBALROOT\\Device\\X');
	assert.equal(plainPath('/private/tmp/p/Main.tz'), '/private/tmp/p/Main.tz');
	assert.equal(plainPath('Main.tz'), 'Main.tz');
	// A root opened through a symbolic link: the compiler names the real path.
	assert.equal(rootSpelling('/tmp/p', '/private/tmp/p', '/private/tmp/p/A/B.tz', 'darwin'), '/tmp/p/A/B.tz');
	assert.equal(rootSpelling('/tmp/p', '/private/tmp/p', '/tmp/p/B.tz', 'darwin'), '/tmp/p/B.tz');
	assert.equal(rootSpelling('/tmp/p', '/private/tmp/p', '/private/tmp/lib/C.tz', 'darwin'), '/private/tmp/lib/C.tz');
	// Windows compares paths without case, as VS Code's lower-case drive letters need.
	assert.equal(rootSpelling('d:\\a\\p', 'D:\\a\\p', 'D:\\a\\p\\Main.tz', 'win32'), 'D:\\a\\p\\Main.tz');
	assert.equal(inRoot('d:\\a\\p', plainPath('\\\\?\\D:\\a\\p\\Main.tz'), 'win32'), true);
});

test('compiler byte offsets become the positions of the text that VS Code shows', () => {
	const at = (text: string | number[], offset: number) => {
		const position = sourcePosition(typeof text === 'string' ? Buffer.from(text, 'utf8') : Uint8Array.from(text), offset);
		return [position.line, position.character];
	};
	assert.deepEqual(at('ab\ncd', 4), [1, 1]);
	assert.deepEqual(at('ab\ncd', 0), [0, 0]);
	// The byte order mark is not part of the editor's text, though the compiler's offsets count it.
	const bom = [0xef, 0xbb, 0xbf, ...Buffer.from('def x :: i64 = true\r\ndef y :: i64 = "\u{1f600}" + 1\r\n')];
	assert.deepEqual([18, 22, 39, 45].map(offset => at(bom, offset)), [[0, 15], [0, 19], [1, 15], [1, 19]]);
	for (const offset of [0, 1, 2, 3]) { assert.deepEqual(at(bom, offset), [0, 0], String(offset)); }
	assert.deepEqual(at('\ufeffx', 4), [0, 1]);
	// CRLF and a lone CR end a line, as in VS Code; the LF of a CRLF is still the end of its line.
	assert.deepEqual([1, 2, 3, 4].map(offset => at('a\r\nbc', offset)), [[0, 1], [0, 1], [1, 0], [1, 1]]);
	assert.deepEqual([1, 2, 3].map(offset => at('a\rb', offset)), [[0, 1], [1, 0], [1, 1]]);
	assert.deepEqual(at('a\r\n\r\nb', 5), [2, 0]);
	// Columns count UTF-16 code units: a supplementary-plane character is two, a CJK character one.
	assert.deepEqual(at('x = "\u{1f600}" + \u65e5 1', 9), [0, 7]);
	assert.deepEqual(at('x = "\u{1f600}" + \u65e5 1', 16), [0, 12]);
	// An offset inside a character starts at the character; one past the end is the end.
	assert.deepEqual(at('a\u00e9b', 2), [0, 1]);
	assert.deepEqual(at('ab\nc', 99), [1, 1]);
	assert.deepEqual(at('ab', -5), [0, 0]);
});

test('stampedFileTime ignores NTFS ChangeTime on Windows while keeping POSIX status-change times', () => {
	assert.equal(stampedFileTime({ mtimeMs: 1000.9, ctimeMs: 2500.4 }, 'win32'), 1000);
	assert.equal(stampedFileTime({ mtimeMs: 1000.9, ctimeMs: 2500.4 }, 'linux'), 2500);
	assert.equal(stampedFileTime({ mtimeMs: 1000.9, ctimeMs: 2500.4 }, 'darwin'), 2500);
	assert.ok(isMissingError(Object.assign(new Error('gone'), { code: 'ENOENT' })));
	assert.ok(isMissingError(Object.assign(new Error('not dir'), { code: 'ENOTDIR' })));
	assert.ok(!isMissingError(Object.assign(new Error('denied'), { code: 'EACCES' })));
	assert.ok(!isMissingError(new Error('plain')));
	const packages = new Set(['/w/.deps/lib', '/w/app/.deps/nested', 'c:\\w\\.deps\\lib']);
	assert.ok(affectsPackage('/w', '/w/.deps/lib/Calc.tz', dir => packages.has(dir), 'linux'));
	assert.ok(affectsPackage('/w/app', '/w/app/.deps/nested/Calc.tz', dir => packages.has(dir), 'linux'));
	assert.ok(affectsPackage('/w/app', '/w/app/.deps/nested', dir => packages.has(dir), 'linux'));
	assert.ok(affectsPackage('c:\\w', 'C:\\w\\.deps\\lib\\Calc.tz', dir => packages.has(dir.toLowerCase()), 'win32'));
	assert.ok(!affectsPackage('/w', '/w/.tsuzuri/cache.toml', dir => packages.has(dir), 'linux'));
	assert.ok(!affectsPackage('/w/app', '/w/app/.scratch/example/Main.tz', dir => packages.has(dir), 'linux'));
	assert.ok(!affectsPackage('/w', '/w/.deps/lib/.hidden/Scratch.tz', dir => packages.has(dir), 'linux'));
	assert.ok(!affectsPackage('/w', '/w/.deps/lib/target/tz/kg/nodes.jsonl', dir => packages.has(dir), 'linux'));
	assert.ok(affectsRoot('/w/app', '/w/app/x\\.scratch/Main.tz', 'linux'));
	assert.ok(affectsPackage('/w/app', '/w/app/x\\.scratch/Main.tz', dir => packages.has(dir), 'linux'));
	assert.deepEqual(
		manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0-dev"\n\n[dependencies]\nlib = { path = "../.deps/lib" }\nnested = { path = ".deps/nested", native = true, capabilities = ["stdio", "fs"] } # comment\ngitdep = { git = "https://example.com/r.git", rev = "0123456789abcdef0123456789abcdef01234567" }\n\n[wasm]\nstack-size = "0"\nmax-memory = "64MiB"\n\n[windows]\nsubsystem = "windows"\n\n[macos]\nmin_version = "12.000000"\n'),
		['../.deps/lib', '.deps/nested'],
	);
	assert.deepEqual(manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\nedition = "2028"\n[dependencies]\nlib = { path = ".scratch/lib" }\n'), []);
	// Invalid dependency declarations (`typo = true`, invalid `rev`, missing `version`, invalid `subsystem`, rooted paths, unknown sections) are rejected.
	assert.deepEqual(manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nlib = { path = ".scratch/lib", typo = true }\n'), []);
	assert.deepEqual(manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nlib = { path = ".scratch/lib" }\ngitdep = { git = "https://example.com/r.git", rev = "abc" }\n'), []);
	assert.deepEqual(manifestPathDependencies('[package]\nname = "app"\n[dependencies]\nlib = { path = ".scratch/lib" }\n'), []);
	assert.deepEqual(manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nlib = { path = ".scratch/lib" }\n[windows]\nsubsystem = "bogus"\n'), []);
	assert.deepEqual(manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nlib = { path = "/abs/lib" }\n', 'linux'), []);
	assert.deepEqual(manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nlib = { path = "C:\\\\abs\\\\lib" }\n', 'win32'), []);
	assert.deepEqual(manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\ndrive = { path = "C:lib" }\n', 'win32'), []);
	// On POSIX, `C:lib` is a valid relative path (`src/package.rs:1933–1938`) and must not reject sibling hidden dependencies.
	assert.deepEqual(
		manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\ncol = { path = "C:lib" }\nhidden = { path = "../.deps/lib" }\n', 'linux'),
		['C:lib', '../.deps/lib'],
	);
	// Trailing `.` in `[macos] resources = ["assets/."]` matches Rust `Path::file_name()` (`Some("assets")`) without rejecting dependencies, while `"assets/.."` is rejected.
	assert.deepEqual(
		manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nhidden = { path = "../.deps/lib" }\n[macos]\nresources = ["assets/."]\n', 'darwin'),
		['../.deps/lib'],
	);
	assert.deepEqual(
		manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nhidden = { path = "../.deps/lib" }\n[macos]\nresources = ["assets/.."]\n', 'darwin'),
		[],
	);
	// Non-ASCII letters (`Ä.txt` vs `ä.txt`) are distinct under Rust ASCII-only case folding (`src/package.rs:247–253`).
	assert.deepEqual(
		manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nhidden = { path = "../.deps/lib" }\n[macos]\nresources = ["assets/Ä.txt", "assets/ä.txt"]\n', 'darwin'),
		['../.deps/lib'],
	);
	assert.deepEqual(
		manifestPathDependencies('[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nhidden = { path = "../.deps/lib" }\n[macos]\nresources = ["assets/Foo.txt", "assets/foo.txt"]\n', 'darwin'),
		[],
	);
	// Trailing bare `\r` on the final line and U+2028 / U+2029 inside section-header comments match `src/package.rs`.
	assert.deepEqual(
		manifestPathDependencies('[package] # header comment \u2028\u2029 ok\nname = "app"\r\nversion = "0.1.0"\n[dependencies] # \u2028\nhidden = { path = "../.deps/lib" }\r', 'linux'),
		['../.deps/lib'],
	);
	assert.deepEqual(manifestPathDependencies('[dependencies]\nlib = { path = "../lib" }\n'), []);
});

test('a run result duplicates a language server diagnostic of the same code that starts at the same position', () => {
	const server = [{ code: 'W1001', line: 2, character: 8 }, { code: 'E1003', line: 4, character: 0 }];
	assert.ok(reportedByServer({ code: 'W1001', line: 2, character: 8 }, server));
	assert.ok(reportedByServer({ code: 'E1003', line: 4, character: 0 }, server));
	assert.ok(!reportedByServer({ code: 'W1001', line: 2, character: 9 }, server));
	assert.ok(!reportedByServer({ code: 'W1001', line: 3, character: 8 }, server));
	assert.ok(!reportedByServer({ code: 'E1036', line: 2, character: 8 }, server));
	assert.ok(!reportedByServer({ code: 'E2006', line: 0, character: 0 }, []));
});

test('process execution captures Unicode without a shell, reports exit status and signal, and can be cancelled', async () => {
	const value = 'space & $() \' " \u{1f600}';
	const result = await runProcess(process.execPath, ['-e', 'process.stdout.write(process.argv[1]); process.stderr.write("err")', value]);
	assert.equal(result.stdout, value);
	assert.equal(result.stderr, 'err');
	assert.equal(result.code, 0);
	assert.equal(result.signal, null);
	const failed = await runProcess(process.execPath, ['-e', 'process.exit(42)']);
	assert.equal(failed.code, 42);
	assert.equal(failed.signal, null);
	if (process.platform === 'win32') {
		const ntstatus = await runProcess(process.execPath, ['-e', 'process.exit(3221225477)']);
		assert.equal(ntstatus.code, 3221225477);
		assert.equal(ntstatus.signal, null);
	} else {
		const signaled = await runProcess(process.execPath, ['-e', 'process.kill(process.pid, "SIGTERM"); setInterval(() => {}, 1000)']);
		assert.equal(signaled.code, 1);
		assert.equal(signaled.signal, 'SIGTERM');
	}
	const controller = new AbortController();
	const running = runProcess(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], { signal: controller.signal });
	controller.abort();
	await assert.rejects(running, /cancelled/);
	assert.deepEqual(jsonLines('{"index":0}\r\n{"index":1}\n'), [{ index: 0 }, { index: 1 }]);
	assert.throws(() => jsonLines('null'));
});

test('manifest parser supports [sources], package rename, tzlib, trusted, namespace, and .tzlib watching', () => {
	const sha = 'a'.repeat(64);
	assert.deepEqual(
		parseManifestDependencies(
			`[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nv1 = { package = "foo", path = "../foo-v1", trusted = true, namespace = "Acme::V1" }\nbundle = { tzlib = "https://example.org/pkg/demo.tzlib", sha256 = "${sha}", trusted = true, namespace = "Acme::Demo" }\nlocal = { path = "../libs/util.tzlib" }\n[sources]\ncommon = ["*"]\nmacos = ["MacOS", "backends/posix"]\nunix = ["backends/posix"]\nexcludes = ["scratch"]\n`,
		),
		{ paths: ['../foo-v1', '../libs/util.tzlib'], hasGitOrRegistry: true },
	);
	assert.deepEqual(
		parseManifestDependencies(
			`[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nv2 = { package = "bar", version = "1.2.3", namespace = "Acme::V2", trusted = false }\ngitdep = { git = "https://example.org/r.git", rev = "${'0'.repeat(40)}", trusted = true, capabilities = ["fs"] }\n`,
		),
		{ paths: [], hasGitOrRegistry: true },
	);
	// Invalid [sources] entries: wildcard outside common = ["*"], hidden, nested, case-duplicate, common+target overlap.
	for (const badSources of [
		'common = ["*", "src"]',
		'macos = ["*"]',
		'macos = [".hidden"]',
		'macos = ["backends", "backends/metal"]',
		'macos = ["MacOS"]\nlinux = ["macos"]',
		'common = ["shared"]\nmacos = ["shared"]',
		'macos = ["a"]\nmacos = ["b"]',
		'unknown = ["a"]',
	]) {
		assert.deepEqual(
			parseManifestDependencies(`[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\nlib = { path = "../lib" }\n[sources]\n${badSources}\n`),
			{ paths: [], hasGitOrRegistry: false },
			badSources,
		);
	}
	// Invalid tzlib URL / sha256 and duplicate trailing options.
	for (const badDep of [
		`b = { tzlib = "https://example.org/demo.tar.gz", sha256 = "${sha}" }`,
		`b = { tzlib = "https://example.org/.tzlib", sha256 = "${sha}" }`,
		`b = { tzlib = "https://example.org/demo.tzlib", sha256 = "${'A'.repeat(64)}" }`,
		'b = { tzlib = "https://example.org/demo.tzlib", sha256 = "short" }',
		'b = { path = "../lib", trusted = true, trusted = false }',
		'b = { path = "../lib", namespace = "std::Bad" }',
		'b = { package = "Bad_Name", path = "../lib" }',
		'b = { git = "https://example.org/r.git", rev = "' + '0'.repeat(40) + '", native = true }',
	]) {
		assert.deepEqual(
			parseManifestDependencies(`[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\n${badDep}\n`),
			{ paths: [], hasGitOrRegistry: false },
			badDep,
		);
	}
	for (const file of ['lib/foo.tzlib', '/w/app/demo.TZLIB', 'C:\\w\\pkg.TzLib']) {
		assert.ok(projectFile(file), file);
		assert.ok(notifiesServer('/w/app', file, 'linux'), file);
	}
	assert.ok(!projectFile('lib/foo.tzlib.bak'));
});

test('fallback completions include all reserved words, contextual keywords, numeric names, and SIMD types', async () => {
	const repository = path.resolve(__dirname, '../../..');
	const [editor, lexer, syntax, numeric] = await Promise.all([
		readFile(path.join(repository, 'vsc/src/editor.ts'), 'utf8'),
		readFile(path.join(repository, 'src/lexer.rs'), 'utf8'),
		readFile(path.join(repository, 'src/syntax.rs'), 'utf8'),
		readFile(path.join(repository, 'src/numeric.rs'), 'utf8'),
	]);
	const editorKeywords = new Set((/export const keywords = '([^']+)'/.exec(editor)?.[1] ?? '').split(' ').filter(Boolean));
	const editorTypes = new Set((/export const types = '([^']+)'/.exec(editor)?.[1] ?? '').split(' ').filter(Boolean));
	const identifier = lexer.slice(lexer.indexOf('fn identifier'), lexer.indexOf('name => TokenKind::Ident'));
	for (const word of [...identifier.matchAll(/"(\w+)" => TokenKind::/g)].map(match => match[1])) {
		assert.ok(editorKeywords.has(word), `missing reserved word: ${word}`);
	}
	const contextual = /pub const CONTEXTUAL_KEYWORDS[\s\S]*?\];/.exec(syntax)?.[0] ?? '';
	for (const word of [...contextual.matchAll(/"([a-z_]+)"/g)].map(match => match[1])) {
		assert.ok(editorKeywords.has(word), `missing contextual keyword: ${word}`);
	}
	const numericBlock = /pub const NUMERIC_NAMES[\s\S]*?\];/.exec(numeric)?.[0] ?? '';
	for (const ty of [...numericBlock.matchAll(/"([a-z0-9]+)"/g)].map(match => match[1])) {
		assert.ok(editorTypes.has(ty), `missing numeric type: ${ty}`);
	}
	for (const ty of ['bool', 'unit', 'string', 'utf8string', 'char', 'utf8char', 'bigint', 'fix64', 'fix128', 'Self']) {
		assert.ok(editorTypes.has(ty), `missing scalar type: ${ty}`);
	}
	for (const width of [128, 256]) {
		for (const bits of [8, 16, 32, 64]) {
			const lanes = width / bits;
			for (const ty of [`i${bits}x${lanes}`, `i${bits}ux${lanes}`, `mask${bits}x${lanes}`, ...(bits >= 16 ? [`f${bits}x${lanes}`] : [])]) {
				assert.ok(editorTypes.has(ty), `missing SIMD type: ${ty}`);
			}
		}
	}
});
