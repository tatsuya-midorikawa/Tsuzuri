import * as assert from 'node:assert/strict';
import { mkdir, readFile, rm, stat, writeFile } from 'node:fs/promises';
import * as path from 'node:path';
import * as vscode from 'vscode';
import type { activate } from '../extension';
import { supportsDebug } from '../core';

async function waitFor<Value>(description: string | (() => string), value: () => Value | undefined | Promise<Value | undefined>, timeout = 30000): Promise<Value> {
	const deadline = Date.now() + timeout;
	while (Date.now() < deadline) {
		const result = await value();
		if (result !== undefined) { return result; }
		await new Promise(resolve => setTimeout(resolve, 50));
	}
	const detail = typeof description === 'function' ? description() : description;
	throw new Error(`Timed out: ${detail}`);
}

/**
 * Creates the folder `directory` and returns once the workspace's watcher reported it. On Linux, VS Code's watcher
 * (inotify) starts to watch a created folder when it handles the folder's creation, without listing the folder: a
 * file or folder created inside it before that is never watched or reported (G61, G58).
 */
async function createWatched(directory: string): Promise<void> {
	let reported = false;
	const watcher = vscode.workspace.createFileSystemWatcher('**', false, true, true);
	watcher.onDidCreate(uri => { reported ||= uri.fsPath === directory; });
	try {
		await mkdir(directory);
		await waitFor(`the watcher's creation event of ${directory}`, () => reported || undefined);
	} finally { watcher.dispose(); }
}

export async function run(): Promise<void> {
	// Match VS Code's fsPath form, which lowercases Windows drive letters.
	const root = vscode.Uri.file(process.env.TSUZURI_TEST_PROJECT!).fsPath;
	const uri = vscode.Uri.file(path.join(root, 'Main.tz'));
	const document = await vscode.workspace.openTextDocument(uri);
	await vscode.window.showTextDocument(document);
	assert.equal(document.languageId, 'tsuzuri');
	const extension = vscode.extensions.getExtension<NonNullable<Awaited<ReturnType<typeof activate>>>>('tmidorikawa.tsuzuri');
	assert.ok(extension);
	if (process.env.TSUZURI_TEST_INSTALLED === '1') {
		assert.ok(extension.extensionPath.includes(`${path.sep}extensions${path.sep}`), extension.extensionPath);
	}
	const api = await extension.activate();
	try {
		await runSuite(root, uri, document, extension.extensionPath, api);
	} catch (error) {
		if (error instanceof Error && error.name === 'DiscoveryError' && 'root' in error) {
			const failure = error as Error & { root: string; code: number | null; signal: NodeJS.Signals | null; stderr: string; stdout: string };
			const status = failure.signal ? `signal=${failure.signal}` : `code=${failure.code}`;
			console.error(`Test discovery failure: root=${failure.root} ${status} stderrBytes=${Buffer.byteLength(failure.stderr, 'utf8')} stdoutBytes=${Buffer.byteLength(failure.stdout, 'utf8')}`);
		}
		if (api?.workflow.trace.length) {
			console.error(`Workflow decision trace (${api.workflow.trace.length} entries):\n${api.workflow.trace.join('\n')}`);
		}
		throw error;
	}
}

async function runSuite(
	root: string,
	uri: vscode.Uri,
	document: vscode.TextDocument,
	extensionPath: string,
	api: NonNullable<Awaited<ReturnType<typeof activate>>>,
): Promise<void> {
	const original = document.getText();
	// G55: VS Code closes a document that an extension opened and that no editor shows three minutes after the
	// `openTextDocument` that loaded it, and `openTextDocument` of a document that is still open returns the same object
	// without renewing that time. A closed `TextDocument` keeps the text it had, and its `save()` fails with "Document
	// has been closed": a document held across the steps of this suite fails on a slow host. So the suite keeps URIs, and
	// takes the document from its URI where it reads, edits or saves it (`document`, which an editor shows, is also read
	// directly). A document with an unsaved edit is not closed, so `save` after `replaceText` saves that edit.
	const replaceText = async (target: vscode.Uri, text: string) => {
		const live = await vscode.workspace.openTextDocument(target);
		const edit = new vscode.WorkspaceEdit();
		edit.replace(target, new vscode.Range(live.positionAt(0), live.positionAt(live.getText().length)), text);
		assert.ok(await vscode.workspace.applyEdit(edit));
	};
	const save = async (target: vscode.Uri) => (await vscode.workspace.openTextDocument(target)).save();
	const replace = (text: string) => replaceText(uri, text);
	const hover = await waitFor('language server hover', async () => {
		const values = await vscode.commands.executeCommand<vscode.Hover[]>('vscode.executeHoverProvider', uri, document.positionAt(original.indexOf('calculate 2')));
		return values?.length ? values : undefined;
	});
	assert.match(hover.flatMap(item => item.contents.map(content => typeof content === 'string' ? content : content.value)).join('\n'), /i64/);
	const symbols = await vscode.commands.executeCommand<vscode.DocumentSymbol[]>('vscode.executeDocumentSymbolProvider', uri);
	assert.ok(symbols.some(symbol => symbol.name === 'calculate'));
	const definitions = await vscode.commands.executeCommand<(vscode.Location | vscode.LocationLink)[]>('vscode.executeDefinitionProvider', uri, document.positionAt(original.indexOf('Geometry::Point.offset')));
	assert.ok(definitions.length);
	const target = 'targetUri' in definitions[0] ? definitions[0].targetUri : definitions[0].uri;
	assert.equal(target.fsPath, path.join(root, 'Geometry', 'Point.tz'));
	const report = await vscode.workspace.openTextDocument(vscode.Uri.file(path.join(root, 'Report.tz')));
	for (const needle of ['Circle.radius', 'Shapes::Circle.radius']) {
		const found = await waitFor(`namespace definition of ${needle}`, async () => {
			const values = await vscode.commands.executeCommand<(vscode.Location | vscode.LocationLink)[]>('vscode.executeDefinitionProvider', report.uri, report.positionAt(report.getText().indexOf(needle)));
			return values?.length ? values[0] : undefined;
		});
		assert.equal(('targetUri' in found ? found.targetUri : found.uri).fsPath, path.join(root, 'Shapes', 'Circle.tz'), needle);
	}
	console.log('VS Code: language registration, hover, outline, cross-file and namespace definitions passed.');

	const otherUri = vscode.Uri.file(path.join(process.env.TSUZURI_TEST_OTHER!, 'Main.tz'));
	await vscode.workspace.openTextDocument(otherUri);
	await waitFor('independent workspace language servers', () => api.clients.size === 2 ? true : undefined);

	// G40: a folder that is not a project, with a package below it. Each file has one client: a file outside the package
	// takes the highest directory that holds no other project, and a file beside the package takes a remaining root,
	// whose client serves only the files directly in the folder.
	const tsuzuri = (target: vscode.Uri, code?: string) => vscode.languages.getDiagnostics(target).filter(item => item.source === 'tsuzuri' && (!code || item.code === code));
	// The roots below come from the open documents, so each file stays open in an editor of its own until the suite ends.
	// A preview editor (`vscode.open`) stays when the next file opens only if a code editor has the keyboard focus, which a
	// window in the background lacks; otherwise the next file replaces it, and the document closes at once when the
	// extension host already knew it, as `openTextDocument` then takes no reference of its own (G60).
	const opened = async (target: vscode.Uri) => (await vscode.window.showTextDocument(target, { preview: false })).document;
	const hovers = async (target: vscode.TextDocument, needle: string) =>
		await vscode.commands.executeCommand<vscode.Hover[]>('vscode.executeHoverProvider', target.uri, target.positionAt(target.getText().indexOf(needle))) ?? [];
	const outline = async (target: vscode.TextDocument) =>
		(await vscode.commands.executeCommand<vscode.DocumentSymbol[]>('vscode.executeDocumentSymbolProvider', target.uri) ?? []).map(symbol => symbol.name);
	const hovered = (description: string, target: vscode.TextDocument, needle: string) =>
		waitFor(description, async () => (await hovers(target, needle)).length ? true : undefined);
	const selector = (root: string) => {
		const filter = api.clients.get(root)?.clientOptions.documentSelector?.[0];
		return typeof filter === 'object' && 'pattern' in filter ? String(filter.pattern) : undefined;
	};
	// VS Code sends a document to every client whose selector matches it, by its own matching of the glob.
	const matches = (root: string, target: vscode.TextDocument) =>
		vscode.languages.match(api.clients.get(root)!.clientOptions.documentSelector as unknown as vscode.DocumentSelector, target);
	const loose = vscode.Uri.file(process.env.TSUZURI_TEST_LOOSE!).fsPath;
	const scratch = path.join(loose, 'scratch');
	const looseApp = path.join(loose, 'App');
	const packageMain = vscode.Uri.file(path.join(looseApp, 'Main.tz'));
	const scratchDocument = await opened(vscode.Uri.file(path.join(scratch, 'Try.tz')));
	await hovered('hover of a file outside the package', scratchDocument, 't()');
	assert.ok(api.clients.has(scratch));
	assert.ok(!api.clients.has(loose));
	assert.deepEqual(tsuzuri(packageMain, 'E1002'), []);
	const appDocument = await opened(packageMain);
	await hovered('hover of the package', appDocument, 'main');
	assert.ok(api.clients.has(looseApp));
	assert.deepEqual(tsuzuri(packageMain), []);
	assert.equal((await hovers(appDocument, 'main')).length, 1);
	assert.deepEqual(await outline(appDocument), ['main']);
	const looseNotes = vscode.Uri.file(path.join(loose, 'Notes.tz'));
	const looseNotesDocument = await opened(looseNotes);
	await waitFor('the error of the file beside the package', () => tsuzuri(looseNotes, 'E1003')[0]);
	assert.ok(selector(loose)?.endsWith('/loose/*.{tz,tt,tc}'), selector(loose));
	assert.ok(matches(loose, looseNotesDocument) > 0);
	assert.equal(matches(loose, appDocument), 0);
	// The remaining root's server reads App without its manifest; its E1002 in App/Main.tz, sent before Notes.tz, is dropped.
	assert.deepEqual(tsuzuri(packageMain), []);
	assert.equal((await hovers(appDocument, 'main')).length, 1);
	assert.deepEqual(await outline(appDocument), ['main']);
	// With namespace headers both servers read App alike: one hover and one symbol show that only App's client serves it.
	const loose2 = vscode.Uri.file(process.env.TSUZURI_TEST_LOOSE2!).fsPath;
	const notes2Document = await opened(vscode.Uri.file(path.join(loose2, 'Notes.tz')));
	await hovered('hover beside a package with headers', notes2Document, 'n()');
	assert.ok(selector(loose2)?.endsWith('/loose2/*.{tz,tt,tc}'), selector(loose2));
	const app2Document = await opened(vscode.Uri.file(path.join(loose2, 'App', 'Main.tz')));
	await hovered('hover of the package with headers', app2Document, 'main');
	// The remaining root's client is never sent App/Main.tz, which only App's client serves. The matching decides this
	// without timing; the counts below agree with it, but alone they would show a second client only once its server
	// answers.
	assert.ok(matches(loose2, notes2Document) > 0);
	assert.equal(matches(loose2, app2Document), 0);
	assert.ok(matches(path.join(loose2, 'App'), app2Document) > 0);
	assert.equal((await hovers(app2Document, 'main')).length, 1);
	assert.deepEqual(await outline(app2Document), ['main']);
	console.log('VS Code: a folder with a package gives each file one client, and a remaining root serves only its own files.');
	// G40 D4: a created or deleted marker, or a deleted package folder, decides the roots again.
	const remaining = api.clients.get(loose);
	await writeFile(path.join(loose, 'Main.tz'), 'def main :: unit -> i32 = \\() -> 0\n');
	await waitFor('the roots after a marker was created', () => !api.clients.has(scratch) && !api.testing.roots.has(scratch)
		&& api.clients.get(loose) !== remaining && selector(loose)?.endsWith('/loose/**/*.{tz,tt,tc}') ? true : undefined);
	await rm(path.join(loose, 'Main.tz'));
	await waitFor('the roots after the marker was deleted', () => api.clients.has(scratch) && api.testing.roots.has(scratch)
		&& selector(loose)?.endsWith('/loose/*.{tz,tt,tc}') ? true : undefined);
	assert.ok(api.clients.has(looseApp));
	// A deleted folder with open files in it leaves no client or test root: not for an open file of a project in it, whose
	// walk up now ends at the folder above, which remains (extra, as loose above it holds App), and not for a root that is
	// the deleted folder itself.
	const extra = path.join(loose, 'extra');
	const demo = path.join(extra, 'demo');
	const gone = path.join(loose, 'gone');
	// G43 below needs the deletion event of demo/Main.tz, which comes only from a watched demo (createWatched).
	await createWatched(extra);
	await createWatched(demo);
	await mkdir(gone);
	await writeFile(path.join(demo, 'Main.tz'), 'def main :: unit -> i32 = \\() -> 0\n');
	await writeFile(path.join(gone, 'Other.tz'), 'fn o() -> i64 { 1 }\n');
	await hovered('hover of a project in a folder to delete', await opened(vscode.Uri.file(path.join(demo, 'Main.tz'))), 'main');
	await hovered('hover of a root to delete', await opened(vscode.Uri.file(path.join(gone, 'Other.tz'))), 'o()');
	assert.ok(api.clients.has(demo) && api.clients.has(gone));
	await api.testing.discover(demo);
	await api.testing.discover(gone);
	// G43: a recursive deletion unlinks the contents before the folder. The marker of demo goes first here, and the roots
	// are decided again while the folder remains: the walk up from the open, unchanged document now ends at extra, which
	// gets neither a client nor a test root, at this step as after the folder's deletion below. The document stays open in
	// its editor (`opened`): without an open document nothing would give extra as a root, with or without the fix.
	const demoMain = vscode.Uri.file(path.join(demo, 'Main.tz'));
	await rm(demoMain.fsPath);
	await waitFor('the roots after the open file of a folder was deleted before the folder', () => !api.clients.has(demo) && !api.testing.roots.has(demo) ? true : undefined);
	const unlinked = vscode.workspace.textDocuments.find(item => item.uri.fsPath === demoMain.fsPath);
	assert.ok(unlinked && !unlinked.isDirty && !unlinked.isClosed, 'the document of the deleted file is still open and unchanged');
	assert.ok(!api.clients.has(extra), 'no client for the folder above a folder that is being deleted');
	assert.ok(!api.testing.roots.has(extra), 'no test root for the folder above a folder that is being deleted');
	// A short-lived compiler run in the folder (a test discovery) can hold it on Windows for a moment; a language server
	// would hold it for good, which the retries do not outlast.
	await rm(demo, { recursive: true, maxRetries: 10, retryDelay: 100 });
	await rm(gone, { recursive: true, maxRetries: 10, retryDelay: 100 });
	await waitFor('the roots after folders with open files were deleted', () => !api.clients.has(demo) && !api.clients.has(gone)
		&& !api.testing.roots.has(demo) && !api.testing.roots.has(gone) ? true : undefined);
	assert.ok(!api.clients.has(extra), 'no client for the folder above the deleted folder');
	assert.ok(!api.testing.roots.has(extra), 'no test root for the folder above the deleted folder');
	const restored = api.clients.get(loose);
	await rm(looseApp, { recursive: true, maxRetries: 10, retryDelay: 100 });
	await waitFor('the roots after the package folder was deleted', () => !api.clients.has(scratch) && !api.clients.has(looseApp)
		&& !api.testing.roots.has(scratch) && !api.testing.roots.has(looseApp)
		&& api.clients.get(loose) !== restored && selector(loose)?.endsWith('/loose/**/*.{tz,tt,tc}') ? true : undefined);
	console.log('VS Code: creating or deleting a marker or a package folder decides the roots of the language servers and tests again.');
	await vscode.window.showTextDocument(document);
	const invalid = 'def bad :: i64 = { let _text = "\u65e5\u{1f600}"; true }\n';
	await replace(invalid);
	const error = await waitFor('unsaved UTF-16 diagnostic', () => vscode.languages.getDiagnostics(uri).find(item => item.code === 'E1003'));
	assert.equal(error.range.start.character, invalid.indexOf('true'));
	assert.equal(vscode.languages.getDiagnostics(otherUri).filter(item => item.severity === vscode.DiagnosticSeverity.Error).length, 0);
	assert.equal(await readFile(uri.fsPath, 'utf8'), original);
	await replace(original.replace('    let result', '    let unused = 7\n    let result'));
	await waitFor('unused binding warning', () => vscode.languages.getDiagnostics(uri).find(item => item.severity === vscode.DiagnosticSeverity.Warning));
	await replace(original);
	await waitFor('diagnostics cleared', () => !vscode.languages.getDiagnostics(uri).length ? true : undefined);
	console.log('VS Code: unsaved Unicode errors, warnings, clearing, multi-root isolation passed.');

	// G39: renaming or deleting a file that is not open clears the language server's diagnostics of its old name, also
	// when its folder is renamed or deleted (the operations of the Explorer: WorkspaceEdit.renameFile, workspace.fs.delete).
	const serverCodes = (target: vscode.Uri) => vscode.languages.getDiagnostics(target).filter(item => item.source === 'tsuzuri').map(item => String(item.code));
	const reported = (description: string, target: vscode.Uri) => waitFor(description, () => serverCodes(target).includes('E1003') ? true : undefined);
	const serverCleared = (description: string, target: vscode.Uri) => waitFor(description, () => serverCodes(target).length ? undefined : true);
	const renameFile = async (from: vscode.Uri, to: vscode.Uri) => {
		const edit = new vscode.WorkspaceEdit();
		edit.renameFile(from, to);
		assert.ok(await vscode.workspace.applyEdit(edit));
	};
	const stale = vscode.Uri.file(path.join(root, 'Stale.tz'));
	const renamed = vscode.Uri.file(path.join(root, 'Renamed.tz'));
	await vscode.workspace.fs.writeFile(stale, Buffer.from('def stale :: i64 = true\n'));
	await reported('diagnostics of a file that is not open', stale);
	await renameFile(stale, renamed);
	await serverCleared('diagnostics of the old name of a renamed file', stale);
	await reported('diagnostics of the new name of a renamed file', renamed);
	await vscode.workspace.fs.delete(renamed);
	await serverCleared('diagnostics of a deleted file', renamed);
	const folder = vscode.Uri.file(path.join(root, 'Stale'));
	const moved = vscode.Uri.file(path.join(root, 'Moved'));
	// VS Code's watcher on Linux can miss a file written right after its folder was created (the folder is not watched
	// yet), and then the server never hears of it. Writing it again sends a change event once the folder is watched; the
	// renames and deletions below are what this part checks.
	for (let attempt = 1; ; attempt++) {
		await vscode.workspace.fs.writeFile(vscode.Uri.joinPath(folder, 'Inner.tz'), Buffer.from('def inner :: i64 = true\n'));
		try {
			await waitFor('diagnostics of a file in a folder', () => serverCodes(vscode.Uri.joinPath(folder, 'Inner.tz')).includes('E1003') ? true : undefined, 10000);
			break;
		} catch (error) { if (attempt === 3) { throw error; } }
	}
	await renameFile(folder, moved);
	await serverCleared('diagnostics of a file in a renamed folder', vscode.Uri.joinPath(folder, 'Inner.tz'));
	await reported('diagnostics of the file in the folder of the new name', vscode.Uri.joinPath(moved, 'Inner.tz'));
	await vscode.workspace.fs.delete(moved, { recursive: true });
	await serverCleared('diagnostics of a file in a deleted folder', vscode.Uri.joinPath(moved, 'Inner.tz'));
	console.log('VS Code: renaming or deleting a file or folder that is not open clears its language server diagnostics.');

	await replace('def reuse :: own [i64] -> i64\nfn reuse a =\n    let b = a\n    Array.length (ref a) + Array.length (ref b)\n');
	const hints = await waitFor('implicit copy inlay hint', async () => {
		const values = await vscode.commands.executeCommand<vscode.InlayHint[]>('vscode.executeInlayHintProvider', uri, new vscode.Range(0, 0, 4, 0));
		return values?.length ? values : undefined;
	});
	assert.deepEqual(hints.map(hint => [hint.label, hint.position.line, hint.position.character]), [['copy (local)', 2, 13]]);
	await replace('def identity::i64->i64=\\value->value+1\n');
	const edits = await vscode.commands.executeCommand<vscode.TextEdit[]>('vscode.executeFormatDocumentProvider', uri, { tabSize: 4, insertSpaces: true });
	assert.ok(edits.length);
	const formatting = new vscode.WorkspaceEdit();
	formatting.set(uri, edits);
	assert.ok(await vscode.workspace.applyEdit(formatting));
	assert.match(document.getText(), /def identity :: i64 -> i64/);
	assert.equal(await readFile(uri.fsPath, 'utf8'), original);
	await replace('def main :: unit -> i32 = \\() ->\n    do! IO.\n');
	const completions = await vscode.commands.executeCommand<vscode.CompletionList>('vscode.executeCompletionItemProvider', uri, new vscode.Position(1, 11), '.');
	assert.ok(completions.items.some(item => item.label === 'writeln'));
	await replace('');
	const snippets = JSON.parse(await readFile(path.join(extensionPath, 'snippets', 'tsuzuri.json'), 'utf8'));
	assert.ok(await vscode.window.activeTextEditor!.insertSnippet(new vscode.SnippetString(snippets.Function.body.join('\n'))));
	assert.match(document.getText(), /= \\value ->/);
	await vscode.commands.executeCommand('leaveSnippet');
	await replace(original);
	assert.ok(await save(uri));
	console.log('VS Code: unsaved formatting, standard-library completion, and copy inlay hints passed.');

	const tasks = await vscode.tasks.fetchTasks({ type: 'tsuzuri' });
	assert.ok(tasks.some(task => task.definition.action === 'build'));
	assert.ok(tasks.some(task => task.definition.action === 'test'));
	const runTask = async (action: string) => {
		let exitCode: number | undefined;
		const taskSubscription = vscode.tasks.onDidEndTaskProcess(event => {
			if (event.execution.task.definition.action === action && event.execution.task.definition.project === root) { exitCode = event.exitCode; }
		});
		try {
			await vscode.commands.executeCommand(`tsuzuri.${action}`, uri);
			assert.equal(await waitFor(`VS Code ${action} task`, () => exitCode, 180000), 0);
		} finally { taskSubscription.dispose(); }
	};
	for (const action of ['build', 'run', 'check']) { await runTask(action); }
	// G39: the tasks have no problem matcher, whose markers VS Code keeps until the next task. getDiagnostics can miss the
	// removal of such markers, so the editor's marker navigation tells whether Main.tz has any.
	const hasMarkers = async () => {
		const editor = await vscode.window.showTextDocument(document);
		const last = document.lineAt(document.lineCount - 1).range.end;
		editor.selection = new vscode.Selection(last, last);
		await vscode.commands.executeCommand('editor.action.marker.next');
		const moved = await waitFor('marker navigation', () => editor.selection.active.isEqual(last) ? undefined : true, 2000).catch(() => false);
		await vscode.commands.executeCommand('closeMarkersNavigation');
		return moved;
	};
	await replace(original.replace('    let result', '    let unused = 7\n    let result'));
	for (const action of ['check', 'run']) { await runTask(action); }
	await waitFor('language server warning', () => vscode.languages.getDiagnostics(uri).find(item => item.code === 'W1001' && item.source === 'tsuzuri'));
	assert.equal(await hasMarkers(), true);
	await replace(original);
	assert.ok(await save(uri));
	await waitFor('language server warning cleared', () => vscode.languages.getDiagnostics(uri).some(item => item.source === 'tsuzuri') ? undefined : true);
	assert.equal(await hasMarkers(), false);
	console.log('VS Code: Check and Run tasks with a warning leave no marker after the fix.');
	// G39: the test discovery that a save starts reports no diagnostics, so no copy of a fixed error stays behind.
	await replace(original.replace('calculate 2', 'calculate missing'));
	assert.ok(await save(uri));
	await waitFor('failed test discovery after saving an error', () => api.testing.roots.get(root)!.error !== undefined ? true : undefined);
	await replace(original);
	assert.ok(await save(uri));
	await waitFor('test discovery after saving the fix', () => api.testing.roots.get(root)!.error === undefined ? true : undefined);
	assert.deepEqual(vscode.languages.getDiagnostics(uri).filter(item => item.source === 'Tsuzuri').map(item => item.code), []);
	console.log('VS Code: test discovery after saving an error and its fix leaves no copy of the error.');
	await api.testing.discover(root);
	const project = api.testing.roots.get(root)!;
	const tests: vscode.TestItem[] = [];
	project.children.forEach(file => file.children.forEach(item => tests.push(item)));
	assert.equal(tests.length, 2);
	assert.equal(tests[0].label, tests[1].label);
	assert.notEqual(tests[0].id, tests[1].id);
	const cancellation = new vscode.CancellationTokenSource();
	try {
		assert.deepEqual(await api.testing.run(new vscode.TestRunRequest([tests[0]]), cancellation.token, 0), { passed: 1, failed: 0, errored: 0, skipped: 0 });
		assert.deepEqual(await api.testing.run(new vscode.TestRunRequest([tests[1]]), cancellation.token, 3), { passed: 0, failed: 1, errored: 0, skipped: 0 });
	} finally { cancellation.dispose(); }
	// G39: a test run leaves out the warnings that the language server reports at the same place.
	await replace(original.replace('    let result', '    let unused = 7\n    let result'));
	await waitFor('language server warning', () => vscode.languages.getDiagnostics(uri).find(item => item.code === 'W1001' && item.source === 'tsuzuri'));
	const warned = new vscode.CancellationTokenSource();
	try {
		assert.deepEqual(await api.testing.run(new vscode.TestRunRequest([project]), warned.token, 0), { passed: 1, failed: 1, errored: 0, skipped: 0 });
	} finally { warned.dispose(); }
	assert.deepEqual(vscode.languages.getDiagnostics(uri).filter(item => item.code === 'W1001').map(item => item.source).sort(), ['tsuzuri']);
	assert.deepEqual(vscode.languages.getDiagnostics(uri).filter(item => item.source === 'Tsuzuri').map(item => item.code), ['E2006']);
	console.log('VS Code: a test run shows no copy of a language server warning.');
	await replace(`${original}\ntest "new" = assert true\n`);
	assert.ok(await save(uri));
	await waitFor('automatic test discovery after save', () => {
		const names: string[] = [];
		api.testing.roots.get(root)!.children.forEach(file => file.children.forEach(item => names.push(item.label)));
		return names.includes('new') ? true : undefined;
	});
	await replace(original);
	assert.ok(await save(uri));
	await vscode.commands.executeCommand('tsuzuri.restartLanguageServer');
	await waitFor('language server restart', async () => {
		const values = await vscode.commands.executeCommand<vscode.Hover[]>('vscode.executeHoverProvider', uri, document.positionAt(original.indexOf('calculate 2')));
		return values?.length ? true : undefined;
	});
	console.log('VS Code: build task, test discovery, duplicate-name selection, pass/fail reporting passed.');

	// G39: an explicit test run reports its failed discovery, such as E1036 that the language server does not check,
	// until the project changes: an edit, a deleted folder, or a changed manifest. The run's own saveAll keeps it.
	const packages = vscode.Uri.file(process.env.TSUZURI_TEST_PACKAGES!).fsPath;
	const copies = (target: vscode.Uri, code?: string) => vscode.languages.getDiagnostics(target).filter(item => item.source === 'Tsuzuri' && (!code || item.code === code));
	const cleared = (description: string, target: vscode.Uri) => waitFor(description, () => copies(target).length ? undefined : true);
	const runProject = async (project: string) => {
		const token = new vscode.CancellationTokenSource();
		try { return await api.testing.run(new vscode.TestRunRequest([api.testing.roots.get(project)!]), token.token, 0); }
		finally { token.dispose(); }
	};
	const failed = { passed: 0, failed: 0, errored: 1, skipped: 0 };
	const limited = path.join(packages, 'capabilities');
	const limitedUri = vscode.Uri.file(path.join(limited, 'Main.tz'));
	const limitedText = (await vscode.workspace.openTextDocument(limitedUri)).getText();
	const editLimited = (text: string) => replaceText(limitedUri, text);
	await waitFor('capabilities project', () => api.testing.roots.get(limited));
	const saves = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(limited, 'Main.tz'), false, false, true);
	try {
		const saved = new Promise(resolve => { saves.onDidCreate(resolve); saves.onDidChange(resolve); });
		await editLimited(`${limitedText}\n`);
		assert.deepEqual(await runProject(limited), failed);
		assert.equal(copies(limitedUri, 'E1036').length, 1);
		// The watcher reports the saveAll of the run late, as a change or as a creation, or (on macOS, for the first
		// saves of a file in a session) not at all.
		await Promise.race([saved, new Promise(resolve => setTimeout(resolve, 3000))]);
		await new Promise(resolve => setTimeout(resolve, 500));
		assert.equal(copies(limitedUri, 'E1036').length, 1);
	} finally { saves.dispose(); }
	await editLimited(limitedText);
	await cleared('run result cleared by an edit', limitedUri);
	assert.deepEqual(await runProject(limited), failed);
	assert.equal(copies(limitedUri, 'E1036').length, 1);
	await rm(path.join(limited, 'Extra'), { recursive: true });
	await cleared('run result cleared by a deleted folder', limitedUri);
	assert.deepEqual(await runProject(limited), failed);
	assert.equal(copies(limitedUri, 'E1036').length, 1);
	await writeFile(path.join(limited, 'Fresh.tz'), 'def fresh :: i64 = 2\n');
	await cleared('run result cleared by a created source', limitedUri);
	assert.deepEqual(await runProject(limited), failed);
	assert.equal(copies(limitedUri, 'E1036').length, 1);
	const manifest = path.join(limited, 'Tsuzuri.toml');
	const denied = await readFile(manifest, 'utf8');
	await writeFile(manifest, denied.replace('allow = []', 'allow = ["stdio"]'));
	await cleared('run result cleared by a manifest change', limitedUri);
	console.log('VS Code: a test run reports E1036 of its discovery until an edit, a deleted folder, a created source, or a manifest change.');

	// G39: a root that a run first follows after its start (found by refreshRoots) keeps an edit made before that.
	const lateRoot = async (name: string) => {
		const root = path.join(packages, name);
		await mkdir(root, { recursive: true });
		await writeFile(path.join(root, 'Main.tz'), 'def late :: i64 = 1\n');
		const uri = vscode.Uri.file(path.join(root, 'Main.tz'));
		return { root, uri, text: JSON.stringify({ severity: 'error', code: 'E2005', message: 'late', path: uri.fsPath, span: { start: 0, end: 3 } }) };
	};
	const edited = await lateRoot('late-edited');
	let lateStart = await api.workflow.begin([]);
	const lateDocument = await vscode.workspace.openTextDocument(edited.uri);
	const lateEdit = new vscode.WorkspaceEdit();
	lateEdit.insert(edited.uri, lateDocument.positionAt(0), '\n');
	assert.ok(await vscode.workspace.applyEdit(lateEdit));
	api.workflow.track(edited.root);
	await api.workflow.publishDiagnostics(edited.root, edited.text, lateStart);
	assert.equal(copies(edited.uri).length, 0);
	assert.ok(await save(edited.uri));
	const untouched = await lateRoot('late-untouched');
	lateStart = await api.workflow.begin([]);
	api.workflow.track(untouched.root);
	await api.workflow.publishDiagnostics(untouched.root, untouched.text, lateStart);
	assert.equal(copies(untouched.uri, 'E2005').length, 1);
	console.log('VS Code: a root that a run follows after its start keeps the edits made before.');

	// G39: a result in a path dependency outside the root (../lib) depends on every source outside the root: a change
	// there clears it, also one that is not in the result's files, and a change during the run drops it.
	const app = path.join(packages, 'app');
	const calc = vscode.Uri.file(path.join(packages, 'lib', 'Calc.tz'));
	const shapes = path.join(packages, 'lib', 'Shapes.tz');
	await api.testing.discover(app).catch(() => undefined);
	assert.deepEqual(await runProject(app), failed);
	assert.equal(copies(calc, 'E1003').length, 1);
	await writeFile(shapes, 'export def base :: i64 = 0\n');
	await cleared('dependency result cleared by a change of another file outside the root', calc);
	await writeFile(calc.fsPath, 'export def twice :: i64 -> i64 = \\value ->\n    let unused = 7\n    value * 2 + Shapes.base()\n');
	const passed = { passed: 1, failed: 0, errored: 0, skipped: 0 };
	// The language server also reports this W1001, and a run leaves out what it reports (step 3). No client covers lib
	// until Calc.tz opens below, so the run's copy shows; the checks of a dropped run below rely on that.
	const server = () => vscode.languages.getDiagnostics(calc).filter(item => item.source === 'tsuzuri').map(item => item.code);
	assert.deepEqual(await runProject(app), passed);
	assert.deepEqual(server(), []);
	assert.equal(copies(calc, 'W1001').length, 1);
	const latest = () => { let item: vscode.TestItem | undefined; api.testing.roots.get(app)!.children.forEach(child => { item = child; }); return item; };
	/**
	 * Runs app and makes `change` once the run's discovery has replaced the items. The run takes the change numbers and
	 * starts the compiler in the same task as that replacement, so the change comes during the compilation. An edit in
	 * the editor counts at once, without a watcher or a file time.
	 */
	const changedDuringRun = async (change: () => Promise<void>) => {
		const discovered = latest();
		const inFlight = runProject(app);
		await waitFor('the discovery of the run', () => latest() !== discovered ? true : undefined);
		await change();
		return inFlight;
	};
	// An edit of a Tsuzuri document outside the root (other/Main.tz, opened at the start) during the run drops a result
	// that points outside the root.
	const otherText = (await vscode.workspace.openTextDocument(otherUri)).getText();
	assert.deepEqual(await changedDuringRun(() => replaceText(otherUri, `${otherText}\n`)), passed);
	assert.deepEqual(copies(calc), []);
	await replaceText(otherUri, otherText);
	assert.ok(await save(otherUri));
	assert.deepEqual(await runProject(app), passed);
	assert.deepEqual(server(), []);
	assert.equal(copies(calc, 'W1001').length, 1);
	// G42: repeat the three Windows x64 race patterns (pre-run saveAll on the root, pre-run save on a sibling document
	// before an external path-dependency warning, and background sibling directory creation/deletion before an external
	// error) across 5 consecutive rounds in `npm test` and 5 in `npm run test:installed` (= 10 consecutive passes on
	// `windows-2022` in `vscode.yml`).
	const g42Rounds = Number(process.env.TSUZURI_G42_ROUNDS ?? '1');
	const awaitSaveDelivery = async (description: string, targetPath: string, action: () => Promise<void>) => {
		await api.workflow.ready();
		const normalizedTarget = path.normalize(targetPath);
		const matchesTarget = (candidate: string) => process.platform === 'win32'
			? path.normalize(candidate).toLowerCase() === normalizedTarget.toLowerCase()
			: path.normalize(candidate) === normalizedTarget;
		let heldWriteCount = 0;
		const releaseHeldWrites = api.workflow.holdWrites(candidate => {
			if (matchesTarget(candidate)) {
				heldWriteCount++;
				return true;
			}
			return false;
		});
		try {
			await action();
			if (process.platform === 'darwin') {
				// On macOS, FSEvents can omit save notifications on freshly watched files (see line 363).
				const deadline = Date.now() + 1500;
				while (heldWriteCount === 0 && Date.now() < deadline) {
					await new Promise<void>(resolve => setTimeout(resolve, 25));
				}
			} else {
				await waitFor(description, () => heldWriteCount > 0 ? true : undefined);
			}
		} finally {
			await releaseHeldWrites();
		}
		await api.workflow.ready();
	};
	const awaitIndexedWrite = async (description: string, targetPath: string, action: () => Promise<void>) => {
		await api.workflow.ready();
		const beforeCount = api.workflow.processedCount(targetPath);
		await action();
		const expectedBytes = (await stat(targetPath)).size;
		const sawWrite = () => api.workflow.processedCount(targetPath) > beforeCount
			&& api.workflow.lastProcessedSize(targetPath) === expectedBytes;
		if (process.platform === 'darwin') {
			const deadline = Date.now() + 1500;
			while (!sawWrite() && Date.now() < deadline) {
				await new Promise<void>(resolve => setTimeout(resolve, 25));
			}
		} else {
			await waitFor(
				() => `${description} (processedCount: ${beforeCount} -> ${api.workflow.processedCount(targetPath)}, lastProcessedSize: ${api.workflow.lastProcessedSize(targetPath) ?? 'none'}, expectedBytes: ${expectedBytes})`,
				() => sawWrite() ? true : undefined,
			);
		}
		await api.workflow.ready();
	};
	const calcWarningText = 'export def twice :: i64 -> i64 = \\value ->\n    let unused = 7\n    value * 2 + Shapes.base()\n';
	const calcErrorText = 'export def twice :: i64 -> i64 = \\value -> value * 2 + true\n';
	try {
		for (let round = 1; round <= g42Rounds; round++) {
			await replace(`${original}${'\n'.repeat(round)}`);
			await awaitSaveDelivery(`save notification of Main.tz in G42 round ${round}`, uri.fsPath, async () => {
				const roundToken = new vscode.CancellationTokenSource();
				try {
					assert.deepEqual(await api.testing.run(new vscode.TestRunRequest([project]), roundToken.token, 0), { passed: 1, failed: 1, errored: 0, skipped: 0 });
				} finally { roundToken.dispose(); }
			});
			assert.deepEqual(vscode.languages.getDiagnostics(uri).filter(item => item.source === 'Tsuzuri').map(item => item.code), ['E2006']);
			const transient = path.join(packages, `g42-round-${round}`);
			await mkdir(transient, { recursive: true });
			await writeFile(path.join(transient, 'Main.tz'), `def v :: i64 = ${round}\n`);
			await replaceText(otherUri, `${otherText}${'\n'.repeat(round)}`);
			await awaitSaveDelivery(`save notification of other/Main.tz in G42 round ${round}`, otherUri.fsPath, async () => {
				assert.ok(await save(otherUri));
				assert.deepEqual(await runProject(app), passed);
			});
			assert.deepEqual(server(), []);
			assert.equal(copies(calc, 'W1001').length, 1);
			await rm(transient, { recursive: true });
			await cleared(`dependency result cleared by deleting g42-round-${round}`, calc);
			// Separate case: delete an already-existing sibling directory BEFORE starting the next run while holding its
			// watcher delete notification across the run boundary, then release it after the `E1003` run and verify `E1003` stays!
			// G58: wait for the watcher's creation event on the new folder before writing `Main.tz` inside it (Linux inotify).
			const delayedTransient = path.join(packages, `g42-delayed-${round}`);
			await createWatched(delayedTransient);
			const delayedMain = path.join(delayedTransient, 'Main.tz');
			await awaitIndexedWrite(`create notification of g42-delayed-${round}`, delayedMain, async () => {
				await writeFile(delayedMain, `def dv :: i64 = ${round}\n`);
			});
			let heldDeleteCount = 0;
			const releaseHeldDeletes = api.workflow.holdDeletes(targetPath => {
				if (targetPath.startsWith(delayedTransient)) {
					heldDeleteCount++;
					return true;
				}
				return false;
			});
			try {
				await rm(delayedTransient, { recursive: true });
				await waitFor(`held delete notification of g42-delayed-${round}`, () => heldDeleteCount > 0 ? true : undefined);
				await writeFile(calc.fsPath, calcErrorText);
				assert.deepEqual(await runProject(app), failed);
				await releaseHeldDeletes();
				await api.workflow.ready();
				assert.equal(copies(calc, 'E1003').length, 1);
			} finally {
				await releaseHeldDeletes();
			}
			await writeFile(calc.fsPath, calcWarningText);
			await cleared(`dependency E1003 cleared before restoring W1001 in round ${round}`, calc);
			assert.deepEqual(await runProject(app), passed);
			assert.equal(copies(calc, 'W1001').length, 1);
		}
	} finally {
		if ((await vscode.workspace.openTextDocument(otherUri)).getText() !== otherText) {
			await replaceText(otherUri, otherText);
			await save(otherUri);
		}
	}
	await replace(original);
	assert.ok(await save(uri));
	// An edit of any document under the root during the run drops its result: the root's own change number.
	const notes = vscode.Uri.file(path.join(app, 'notes.txt'));
	const notesText = (await vscode.workspace.openTextDocument(notes)).getText();
	assert.deepEqual(await changedDuringRun(() => replaceText(notes, `${notesText}More.\n`)), passed);
	assert.deepEqual(copies(calc), []);
	await replaceText(notes, notesText);
	assert.ok(await save(notes));
	// A change on disk clears a result made before it, also when a later run of the root started after the change but
	// stopped after its discovery without a result (here, a run that excludes every test).
	const appMain = vscode.Uri.file(path.join(app, 'Main.tz'));
	const appText = await readFile(appMain.fsPath, 'utf8');
	await writeFile(appMain.fsPath, appText.replace('== 4', '== 5'));
	assert.deepEqual(await runProject(app), { passed: 0, failed: 1, errored: 0, skipped: 0 });
	assert.equal(copies(appMain, 'E2006').length, 1);
	await writeFile(appMain.fsPath, appText);
	const appItem = api.testing.roots.get(app)!;
	const none = new vscode.CancellationTokenSource();
	try {
		assert.deepEqual(await api.testing.run(new vscode.TestRunRequest([appItem], [appItem]), none.token, 0), { passed: 0, failed: 0, errored: 0, skipped: 0 });
	} finally { none.dispose(); }
	await cleared('run result cleared by a change on disk before a run that stopped after its discovery', appMain);
	await writeFile(calc.fsPath, 'export def twice :: i64 -> i64 = \\value -> value * 2 + true\n');
	assert.deepEqual(await runProject(app), failed);
	assert.equal(copies(calc, 'E1003').length, 1);
	// VS Code reports a deleted folder as one event of the folder, also outside the root.
	await rm(path.join(packages, 'lib', 'Extra'), { recursive: true });
	await cleared('dependency result cleared by a deleted folder outside the root', calc);
	assert.deepEqual(await runProject(app), failed);
	assert.equal(copies(calc, 'E1003').length, 1);
	await replaceText(calc, 'export def twice :: i64 -> i64 = \\value -> value * 2\n');
	assert.ok(await save(calc));
	await cleared('dependency result cleared by an edit outside the root', calc);
	console.log('VS Code: a result in a path dependency clears on changes outside the root, and a run changed while it runs shows no result.');

	// G39: removing a workspace folder clears the results of its projects. This is the last check, as the language
	// servers restart. The packages folder is not the first, whose removal would restart the extension host.
	const removeFolder = async () => {
		await writeFile(manifest, denied);
		assert.deepEqual(await runProject(limited), failed);
		assert.equal(copies(limitedUri, 'E1036').length, 1);
		const index = vscode.workspace.workspaceFolders!.findIndex(folder => folder.uri.fsPath === packages);
		assert.equal(index, 2);
		assert.ok(vscode.workspace.updateWorkspaceFolders(index, 1));
		await cleared('run result cleared by removing its workspace folder', limitedUri);
		console.log('VS Code: removing a workspace folder clears the run results of its projects.');
	};

	if (!supportsDebug()) {
		assert.equal(process.platform, 'win32');
		assert.equal(process.arch, 'arm64');
		assert.equal(vscode.extensions.getExtension('vadimcn.vscode-lldb'), undefined);
		assert.equal(await vscode.commands.executeCommand('tsuzuri.debug', uri), false);
		await removeFolder();
		console.log('Windows ARM64: editing, diagnostics, build, tests passed; only debugging is unavailable.');
		return;
	}
	let stopped: { session: vscode.DebugSession; threadId: number } | undefined;
	const tracker = vscode.debug.registerDebugAdapterTrackerFactory('lldb', {
		createDebugAdapterTracker: session => ({ onDidSendMessage(message) {
			if (message.type === 'event' && message.event === 'stopped') { stopped = { session, threadId: message.body.threadId }; }
		} }),
	});
	const breakpoint = new vscode.SourceBreakpoint(new vscode.Location(uri, new vscode.Position(3, 4)));
	vscode.debug.addBreakpoints([breakpoint]);
	try {
		assert.ok(await vscode.commands.executeCommand('tsuzuri.debug', uri));
		const pause = await waitFor('source breakpoint', () => stopped, 180000);
		// PB26: on macOS the debug build leaves its DWARF in the objects of the build cache, which LLDB reads through
		// the debug map of the executable: no `.dwarf` is written, and the launch adds none.
		if (process.platform === 'darwin') { await assert.rejects(stat(path.join(root, '.tsuzuri', 'debug', 'Main.dwarf'))); }
		const stack = await pause.session.customRequest('stackTrace', { threadId: pause.threadId });
		assert.equal(stack.stackFrames[0].source.path, uri.fsPath);
		assert.match(stack.stackFrames[0].name, /calculate/);
		const scopes = await pause.session.customRequest('scopes', { frameId: stack.stackFrames[0].id });
		const variables = (await Promise.all(scopes.scopes.map((scope: { variablesReference: number }) => pause.session.customRequest('variables', { variablesReference: scope.variablesReference })))).flatMap(result => result.variables);
		assert.ok(variables.some((variable: { name: string; value: string }) => variable.name === 'result' && variable.value === '42'), JSON.stringify(variables));
		// The Tsuzuri LLDB formatters, which the launch loads, show a string as its text.
		assert.ok(variables.some((variable: { name: string; value: string }) => variable.name === 'label' && variable.value === '"ok"'), JSON.stringify(variables));
		stopped = undefined;
		await pause.session.customRequest('next', { threadId: pause.threadId });
		await waitFor('source step', () => stopped, 30000);
		await vscode.debug.stopDebugging(pause.session);
		console.log('VS Code: debug build, CodeLLDB launch, source breakpoint, stack, formatted local variables, stepping passed.');
	} finally {
		vscode.debug.removeBreakpoints([breakpoint]);
		tracker.dispose();
		if (vscode.debug.activeDebugSession) { await vscode.debug.stopDebugging(); }
	}

	// The Debug test profile builds one test with debug information and stops in its body.
	await api.testing.discover(root);
	const current: vscode.TestItem[] = [];
	api.testing.roots.get(root)!.children.forEach(file => file.children.forEach(item => current.push(item)));
	const passing = current.find(item => item.range?.start.line === 9);
	assert.ok(passing, JSON.stringify(current.map(item => [item.label, item.range?.start.line])));
	stopped = undefined;
	const testTracker = vscode.debug.registerDebugAdapterTrackerFactory('lldb', {
		createDebugAdapterTracker: session => ({ onDidSendMessage(message) {
			if (message.type === 'event' && message.event === 'stopped') { stopped = { session, threadId: message.body.threadId }; }
		} }),
	});
	const testBreakpoint = new vscode.SourceBreakpoint(new vscode.Location(uri, new vscode.Position(9, 14)));
	vscode.debug.addBreakpoints([testBreakpoint]);
	const debugging = new vscode.CancellationTokenSource();
	try {
		const result = api.testing.debug(new vscode.TestRunRequest([passing]), debugging.token);
		const pause = await waitFor('test body breakpoint', () => stopped, 180000);
		const stack = await pause.session.customRequest('stackTrace', { threadId: pause.threadId });
		assert.equal(stack.stackFrames[0].source.path, uri.fsPath);
		assert.match(stack.stackFrames[0].name, /test@10:/);
		await pause.session.customRequest('continue', { threadId: pause.threadId });
		assert.deepEqual(await result, { passed: 1, failed: 0, errored: 0, skipped: 0 });
		console.log('VS Code: Debug test profile, test body breakpoint, and result passed.');
	} finally {
		vscode.debug.removeBreakpoints([testBreakpoint]);
		testTracker.dispose();
		debugging.dispose();
		if (vscode.debug.activeDebugSession) { await vscode.debug.stopDebugging(); }
	}

	// G39 / G42: Debug Project reports E1036 of its build across a delayed saveAll notification, then clears on a later edit.
	await writeFile(manifest, denied);
	const unsavedBeforeDebug = `${limitedText}\n\n`;
	await replaceText(limitedUri, unsavedBeforeDebug);
	await awaitSaveDelivery('save notification of limited/Main.tz during Debug Project', limitedUri.fsPath, async () => {
		assert.equal(await vscode.commands.executeCommand('tsuzuri.debug', limitedUri), false);
	});
	assert.equal(copies(limitedUri, 'E1036').length, 1);
	await editLimited(`${limitedText}\n`);
	await cleared('Debug Project result cleared by an edit', limitedUri);
	console.log('VS Code: Debug Project reports E1036 of its build across delayed save notifications until an edit.');
	await removeFolder();
	console.log('All Tsuzuri VS Code integration checks passed.');
}
