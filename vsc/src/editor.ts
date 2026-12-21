import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { toolchain } from './toolchain';
import { endsInPath, libraryQualifier, runProcess } from './core';

export const keywords = 'def fn rec and export extern private record union type const test bench class protocol category interface instance deriving dyn let do return yield for in to downto while break continue mut ref deref own new as if then elif else match with when true false where finally is namespace of pure select try tzroutine using use';
export const types = 'bool unit string utf8string char utf8char byte ubyte sbyte bigint Self i8 i16 i32 i64 i128 i8u i16u i32u i64u i128u f16 f32 f64 f128 d32 d64 d128 fix64 fix128 r64 r128 i8x16 i8x32 i8ux16 i8ux32 i16x8 i16x16 i16ux8 i16ux16 i32x4 i32x8 i32ux4 i32ux8 i64x2 i64x4 i64ux2 i64ux4 f16x8 f16x16 f32x4 f32x8 f64x2 f64x4 mask8x16 mask8x32 mask16x8 mask16x16 mask32x4 mask32x8 mask64x2 mask64x4 Array List Maybe Result Vec Map Set HashMap HashSet PriorityQueue SmallBytes SmallVec Seq IO Bytes FixedArray Rc Arc Owned Channel DataChannel';

export function registerEditor(context: vscode.ExtensionContext) {
	context.subscriptions.push(vscode.languages.registerDocumentFormattingEditProvider('tsuzuri', {
		async provideDocumentFormattingEdits(document, _options, token) {
			if (token.isCancellationRequested) { return []; }
			const version = document.version;
			const tools = await toolchain(context, document.uri);
			const directory = await mkdtemp(path.join(os.tmpdir(), 'tsuzuri-format-'));
			const controller = new AbortController();
			const cancellation = token.onCancellationRequested(() => controller.abort());
			try {
				const file = path.join(directory, /\.(tz|tt|tc)$/.test(document.fileName) ? path.basename(document.fileName) : 'Main.tz');
				await writeFile(file, document.getText(), 'utf8');
				const result = await runProcess(tools.compiler, ['fmt', file, '--json'], {
					env: tools.env, signal: controller.signal, timeout: 30000,
				});
				if (token.isCancellationRequested || document.version !== version) { return []; }
				if (result.code !== 0) { throw new Error(result.stderr || 'Tsuzuri formatting failed.'); }
				const formatted = await readFile(file, 'utf8');
				if (token.isCancellationRequested || document.version !== version) { return []; }
				return [vscode.TextEdit.replace(new vscode.Range(document.positionAt(0), document.positionAt(document.getText().length)), formatted)];
			} finally {
				cancellation.dispose();
				await rm(directory, { recursive: true, force: true });
			}
		},
	}));
	context.subscriptions.push(vscode.languages.registerCompletionItemProvider('tsuzuri', {
		async provideCompletionItems(document, position) {
			const prefix = document.lineAt(position).text.slice(0, position.character);
			if (endsInPath(prefix)) { return []; }
			const module = libraryQualifier(prefix);
			if (module) {
				const file = context.asAbsolutePath('resources/completions.json');
				try {
					const library: { module: string; name: string; signature: string }[] = JSON.parse(await readFile(file, 'utf8'));
					return library.filter(item => item.module === module).map(item => {
						const completion = new vscode.CompletionItem(item.name, vscode.CompletionItemKind.Function);
						completion.detail = item.signature;
						return completion;
					});
				} catch { return []; }
			}
			return [
				...keywords.split(' ').map(word => new vscode.CompletionItem(word, vscode.CompletionItemKind.Keyword)),
				...types.split(' ').map(word => new vscode.CompletionItem(word, vscode.CompletionItemKind.TypeParameter)),
			];
		},
	}, '.'));
}
