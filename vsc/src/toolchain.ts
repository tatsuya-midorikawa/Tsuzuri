import { readFile, stat } from 'node:fs/promises';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { assertSupportedHost, debugMapSupport, exists, runProcess, ProcessOptions } from './core';

export interface Toolchain {
	compiler: string;
	root: string;
	env: NodeJS.ProcessEnv;
}

export async function toolchain(context: vscode.ExtensionContext, resource?: vscode.Uri): Promise<Toolchain> {
	if (!vscode.workspace.isTrusted) {
		throw new Error('Trust this workspace before running Tsuzuri.');
	}
	assertSupportedHost();
	const settings = vscode.workspace.getConfiguration('tsuzuri', resource);
	const root = settings.get<string>('toolchainPath') || context.asAbsolutePath('toolchain');
	const suffix = process.platform === 'win32' ? '.exe' : '';
	const compiler = settings.get<string>('compilerPath') || path.join(root, 'bin', `tsuzuri${suffix}`);
	if (!path.isAbsolute(root) || !path.isAbsolute(compiler)) {
		throw new Error('Tsuzuri compilerPath and toolchainPath must be absolute paths.');
	}
	if (!await exists(compiler)) {
		throw new Error(`Tsuzuri compiler is missing: ${compiler}. Install the VSIX for ${process.platform}-${process.arch}, or configure a development compiler.`);
	}
	let id = 'development';
	const manifest = path.join(root, 'manifest.json');
	if (await exists(manifest)) {
		const metadata = JSON.parse(await readFile(manifest, 'utf8'));
		if (metadata.platform !== process.platform || metadata.arch !== process.arch) {
			throw new Error(`This toolchain is for ${metadata.platform}-${metadata.arch}; this extension host is ${process.platform}-${process.arch}.`);
		}
		if (typeof metadata.id !== 'string' || !/^[a-f0-9]{64}$/.test(metadata.id)) {
			throw new Error('Invalid Tsuzuri toolchain manifest.');
		}
		id = metadata.id;
	}
	const env = { ...process.env };
	for (const [variable, name] of Object.entries({
		TSUZURI_CLANG: 'tsuzuri-clang', TSUZURI_LLVM_CLANG: 'clang',
		TSUZURI_WASM_LD: 'wasm-ld', TSUZURI_LLVM_LINK: 'llvm-link', TSUZURI_DSYMUTIL: 'dsymutil',
	})) {
		const executable = path.join(root, 'bin', name + suffix);
		if (await exists(executable)) { env[variable] = executable; }
	}
	const zig = path.join(root, 'zig', `zig${suffix}`);
	if (await exists(zig)) { env.TSUZURI_ZIG = zig; }
	env.TSUZURI_CACHE_DIR = path.join(context.globalStorageUri.fsPath, 'cache', id);
	env.ZIG_GLOBAL_CACHE_DIR = path.join(context.globalStorageUri.fsPath, 'zig-cache');
	env.ZIG_LOCAL_CACHE_DIR = path.join(context.globalStorageUri.fsPath, 'zig-local-cache');
	const pathKey = Object.keys(env).find(key => key.toLowerCase() === 'path') ?? 'PATH';
	env[pathKey] = path.join(root, 'bin') + path.delimiter + (env[pathKey] ?? '');
	return { compiler, root, env };
}

export async function runCompiler(context: vscode.ExtensionContext, root: string, args: string[], options: ProcessOptions = {}) {
	const tools = await toolchain(context, vscode.Uri.file(root));
	return runProcess(tools.compiler, args, { ...options, cwd: root, env: tools.env });
}

/** The `tsuzuri --help` of each compiler file (its path, time, and size), read once by this extension host. */
const helps = new Map<string, Promise<string>>();

/**
 * Whether the compiler that `root` uses takes `--debug-map` (`debugMapSupport`), which only a macOS build uses. A
 * compiler whose help cannot be read is taken for one without the option, whose debug builds keep the `.dwarf`.
 */
export async function compilerDebugMap(context: vscode.ExtensionContext, root: string): Promise<{ build: boolean; test: boolean }> {
	if (process.platform !== 'darwin') { return { build: false, test: false }; }
	const tools = await toolchain(context, vscode.Uri.file(root));
	const file = await stat(tools.compiler);
	const key = `${tools.compiler}\0${file.mtimeMs}\0${file.size}`;
	let help = helps.get(key);
	if (!help) {
		help = runProcess(tools.compiler, ['--help'], { cwd: root, env: tools.env, timeout: 30000 })
			.then(result => result.code === 0 ? result.stdout : '', () => '');
		helps.set(key, help);
	}
	return debugMapSupport(await help);
}
