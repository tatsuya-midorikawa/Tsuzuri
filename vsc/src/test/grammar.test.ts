import * as assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import * as path from 'node:path';
import { test } from 'node:test';
import { Registry, parseRawGrammar, INITIAL } from 'vscode-textmate';
import { loadWASM, OnigScanner, OnigString } from 'vscode-oniguruma';

test('TextMate grammar tokenizes nested comments, type variables, literals, and lambdas', async () => {
	const { grammar, registry } = await loadGrammar();
	try {
		const first = grammar.tokenizeLine('/* outer /* nested */', INITIAL);
		const second = grammar.tokenizeLine('still outer */ def identity :: \'a -> \'a = \\value -> value', first.ruleStack);
		assert.ok(second.tokens[0].scopes.includes('comment.block.tsuzuri'));
		assert.ok(second.tokens.some(token => token.scopes.includes('storage.type.generic.tsuzuri')));
		assert.ok(second.tokens.some(token => token.scopes.includes('keyword.operator.tsuzuri')));
		const literals = grammar.tokenizeLine('let text = u8"a\\n"; let ch = \'A\'; let number = 42i64', INITIAL);
		for (const scope of ['string.quoted.double.tsuzuri', 'string.quoted.single.tsuzuri', 'constant.numeric.tsuzuri', 'constant.character.escape.tsuzuri']) {
			assert.ok(literals.tokens.some(token => token.scopes.includes(scope)), scope);
		}
		const line = 'let a = u8$"é{s}{{x}}{count + 1:>8.2}{f (1, [2])} {$"[{n}]"}"; let b = 7';
		const interpolated = grammar.tokenizeLine(line, INITIAL);
		const at = (text: string, from = 0) => {
			const start = line.indexOf(text, from);
			const token = interpolated.tokens.find(candidate => candidate.startIndex <= start && start < candidate.endIndex);
			assert.ok(token, text);
			return token.scopes;
		};
		assert.ok(at('u8$"').includes('string.interpolated.tsuzuri'));
		assert.ok(at('{{').includes('constant.character.escape.tsuzuri'));
		assert.ok(at('count').includes('meta.embedded.interpolation.tsuzuri'));
		assert.ok(at('1:').includes('constant.numeric.tsuzuri'));
		assert.ok(at('>8.2').includes('constant.other.format-spec.tsuzuri'));
		assert.ok(at('2])').includes('meta.embedded.interpolation.tsuzuri'));
		assert.ok(!at('2])').includes('constant.other.format-spec.tsuzuri'));
		assert.ok(at('n}').filter(scope => scope === 'string.interpolated.tsuzuri').length === 2);
		assert.ok(!at('7').includes('string.interpolated.tsuzuri'));
		assert.ok(at('7').includes('constant.numeric.tsuzuri'));
	} finally { registry.dispose(); }
});

test('TextMate grammar tokenizes namespaces, using, error handling, attributes, and literal suffixes', async () => {
	const { grammar, registry } = await loadGrammar();
	try {
		const scopes = (line: string, text: string) => {
			const start = line.indexOf(text);
			const token = grammar.tokenizeLine(line, INITIAL).tokens.find(candidate => candidate.startIndex <= start && start < candidate.endIndex);
			assert.ok(token, text);
			return token.scopes;
		};
		for (const line of ['namespace Sample::Features', 'using Sample::Features // shared shapes']) {
			assert.ok(scopes(line, line.split(' ')[0]).includes('keyword.other.namespace.tsuzuri'), line);
			for (const segment of ['Sample', 'Features']) {
				assert.ok(scopes(line, segment).includes('entity.name.namespace.tsuzuri'), `${line}: ${segment}`);
			}
			assert.ok(scopes(line, '::').includes('keyword.operator.tsuzuri'), line);
		}
		const qualified = 'let area = Sample::Features::Shape.area (lower::Shape.Rect (3.0, 4.0))';
		for (const segment of ['Sample', 'Features', 'Shape.area', 'lower']) {
			assert.ok(scopes(qualified, segment).includes('entity.name.namespace.tsuzuri'), segment);
		}
		assert.ok(scopes(qualified, '::').includes('keyword.operator.tsuzuri'));
		assert.ok(!scopes('let ys = x::xs', 'x::').includes('entity.name.namespace.tsuzuri'));
		assert.ok(scopes('def area::Sample::Shape -> f64', 'area').includes('entity.name.function.tsuzuri'));
		assert.ok(scopes('using Sample // shared', 'shared').includes('comment.line.double-slash.tsuzuri'));
		assert.ok(!scopes('let using = namespace + 1', 'using').includes('keyword.other.namespace.tsuzuri'));
		assert.ok(!scopes('    using resource', 'using').includes('keyword.other.namespace.tsuzuri'));
		for (const word of ['try', 'with', 'is', 'finally']) {
			assert.ok(scopes('try x with | e is OverflowException -> e finally done', word).includes('keyword.control.tsuzuri'), word);
		}
		for (const attribute of ['@checked', '@literal']) {
			assert.ok(scopes(`${attribute} def x :: i32 = 1`, attribute).includes('storage.modifier.attribute.tsuzuri'), attribute);
		}
		const literals = 'let a = [127y, 255uy, 1000s, 1000us, 1200i, 1200u, 1200il, 1200ul, 1200q, 1200iq, 1200uq, 99n, 99I, 1.5hf, 1.5f, 1.5lf, 1.5qf, 1200hm, 1200m, 1200qm, 0.1r, 0.1qr, 12.50fx, 1200fx2, 12.50qfx, 1200qfx4, 0xFFf, 0xFFuy, 0xFFil, 0xFFn, 0xFFbyte, 127sbyte, 255ubyte, 255byte, 1r64, 0.25r128]';
		const literalTokens = grammar.tokenizeLine(literals, INITIAL).tokens;
		for (const literal of literals.slice(9, -1).split(', ')) {
			const token = literalTokens.find(candidate => literals.slice(candidate.startIndex, candidate.endIndex) === literal);
			assert.ok(token?.scopes.includes('constant.numeric.tsuzuri'), literal);
		}
		for (const retired of ['86l', '86L', '86UL', '4.14F', '0.5M']) {
			const retiredLine = `let x = ${retired}`;
			assert.ok(!grammar.tokenizeLine(retiredLine, INITIAL).tokens.some(candidate => candidate.scopes.includes('constant.numeric.tsuzuri')), retired);
		}
		assert.ok(scopes('let b = \'a\'B', '\'a\'B').includes('string.quoted.single.tsuzuri'));
		assert.ok(scopes('let s = "test"B', '"test"B').includes('string.quoted.double.tsuzuri'));
		for (const operator of ['&&&', '|||', '^^^', '~~~', '<<<', '>>>', '**']) {
			assert.ok(scopes(`let v = a ${operator} b`, operator).includes('keyword.operator.tsuzuri'), operator);
		}
	} finally { registry.dispose(); }
});

let oniguruma: Promise<void> | undefined;

test('TextMate grammar treats a first-line shebang as a comment', async () => {
	const { grammar, registry } = await loadGrammar();
	try {
		const shebang = '#!/usr/bin/env tsuzuri script';
		const first = grammar.tokenizeLine(shebang, INITIAL);
		assert.ok(first.tokens[0].scopes.includes('comment.line.shebang.tsuzuri'));
		assert.equal(first.tokens[0].endIndex, shebang.length);
		const later = grammar.tokenizeLine(shebang, grammar.tokenizeLine('let a = 1', INITIAL).ruleStack);
		assert.ok(!later.tokens.some(token => token.scopes.includes('comment.line.shebang.tsuzuri')));
	} finally { registry.dispose(); }
});

test('member-position keywords stay function names', async () => {
	const { grammar, registry } = await loadGrammar();
	try {
		for (const member of ['Routine.yield', 'Set.union', 'Rc.new']) {
			const line = `do! ${member} ()`;
			const start = line.indexOf('.') + 1;
			const token = grammar.tokenizeLine(line, INITIAL).tokens.find(candidate => candidate.startIndex === start);
			assert.ok(token, member);
			assert.ok(token.scopes.includes('entity.name.function.tsuzuri'), member);
			assert.ok(!token.scopes.includes('keyword.control.tsuzuri'), member);
		}
		assert.ok(grammar.tokenizeLine('yield 1', INITIAL).tokens[0].scopes.includes('keyword.control.tsuzuri'));
	} finally { registry.dispose(); }
});

test('a builder alias is an attribute and a module-like name', async () => {
	const { grammar, registry } = await loadGrammar();
	try {
		// The formatter keeps one space, but unformatted declarations are valid too.
		for (const line of ['@alias query', '@alias    query', '@alias\tquery', '@alias \t query // note']) {
			const tokens = grammar.tokenizeLine(line, INITIAL).tokens;
			const at = (offset: number) => {
				const token = tokens.find(candidate => candidate.startIndex <= offset && offset < candidate.endIndex);
				assert.ok(token, `${JSON.stringify(line)} offset ${offset}`);
				return token.scopes;
			};
			assert.ok(at(0).includes('storage.modifier.attribute.tsuzuri'), JSON.stringify(line));
			assert.ok(at(line.indexOf('query')).includes('entity.name.namespace.tsuzuri'), JSON.stringify(line));
		}
		// Without a name yet, the attribute alone is still highlighted.
		const bare = grammar.tokenizeLine('@alias', INITIAL).tokens;
		assert.ok(bare[0].scopes.includes('storage.modifier.attribute.tsuzuri'));
	} finally { registry.dispose(); }
});

test('a select arm keeps the tokens of its value', async () => {
	const { grammar, registry } = await loadGrammar();
	try {
		const scopesAt = (line: string, text: string) => {
			const start = line.indexOf(text);
			const token = grammar.tokenizeLine(line, INITIAL).tokens.find(candidate => candidate.startIndex <= start && start < candidate.endIndex);
			assert.ok(token, `${line}: ${text}`);
			return token.scopes;
		};
		const send = '    | send "hello to world" to ch -> ()';
		assert.ok(scopesAt(send, 'send').includes('keyword.control.tsuzuri'));
		assert.ok(scopesAt(send, '"hello').includes('string.quoted.double.tsuzuri'));
		assert.ok(scopesAt(send, 'world"').includes('string.quoted.double.tsuzuri'));
		assert.ok(scopesAt(send, 'to ch').includes('keyword.control.tsuzuri'));
		// The line after the arm is not inside a string.
		const after = grammar.tokenizeLine('let x = 1', grammar.tokenizeLine(send, INITIAL).ruleStack);
		assert.ok(!after.tokens.some(token => token.scopes.includes('string.quoted.double.tsuzuri')));
		const recv = '    | recv item from jobs when ready -> item';
		assert.ok(scopesAt(recv, 'recv').includes('keyword.control.tsuzuri'));
		assert.ok(scopesAt(recv, 'from').includes('keyword.control.tsuzuri'));
		assert.ok(!scopesAt(recv, 'item').includes('keyword.control.tsuzuri'));
		assert.ok(scopesAt('    | default -> 0', 'default').includes('keyword.control.tsuzuri'));
		// `select` at the end of its line, with the arms on the next lines, as the formatter writes it.
		for (const line of ['let got = select', 'select', 'select // wait', 'select | recv x from a -> x']) {
			assert.ok(scopesAt(line, 'select').includes('keyword.control.tsuzuri'), line);
		}
		for (const line of ['let select = 1', 'select + 1', 'f select xs']) {
			assert.ok(!scopesAt(line, 'select').includes('keyword.control.tsuzuri'), line);
		}
		for (const line of ['extern type copy Hwnd', 'private extern   type\tcopy   Hwnd']) {
			for (const kw of ['extern', 'type', 'copy']) {
				assert.ok(scopesAt(line, kw).includes('keyword.declaration.tsuzuri'), `${line}: ${kw}`);
			}
			assert.ok(scopesAt(line, 'Hwnd').includes('entity.name.type.tsuzuri'), `${line}: Hwnd`);
		}
		assert.ok(scopesAt('extern type copy', 'copy').includes('entity.name.type.tsuzuri'));
		assert.ok(!scopesAt('extern type copy', 'copy').includes('keyword.declaration.tsuzuri'));
		assert.ok(!scopesAt('let copy = 1', 'copy').includes('keyword.declaration.tsuzuri'));
		for (const [line, mod, ty] of [
			['extern class export TzBox', 'export', 'TzBox'],
			['extern class sync TzShared', 'sync', 'TzShared'],
			['extern protocol TzNamed', 'protocol', 'TzNamed'],
		] as const) {
			assert.ok(scopesAt(line, 'extern').includes('keyword.declaration.tsuzuri'), line);
			assert.ok(scopesAt(line, mod).includes('keyword.declaration.tsuzuri'), `${line}: ${mod}`);
			assert.ok(scopesAt(line, ty).includes('entity.name.type.tsuzuri'), `${line}: ${ty}`);
		}
		assert.ok(scopesAt('    override "count" count :: unit -> i64 = on_count', 'override').includes('keyword.declaration.tsuzuri'));
		assert.ok(scopesAt('    override count :: unit -> i64 = on_count', 'override').includes('keyword.declaration.tsuzuri'));
		assert.ok(scopesAt('    optional "step:" step :: i64 -> i64', 'optional').includes('keyword.declaration.tsuzuri'));
		assert.ok(scopesAt('    optional class "shared" shared :: unit -> Self', 'optional').includes('keyword.declaration.tsuzuri'));
		for (const word of ['protocol', 'sync', 'override', 'optional']) {
			assert.ok(!scopesAt(`let ${word} = 1`, word).includes('keyword.declaration.tsuzuri'), word);
		}
		for (const [line, word] of [['    override x', 'override'], ['    optional "arg"', 'optional']] as const) {
			assert.ok(!scopesAt(line, word).includes('keyword.declaration.tsuzuri'), line);
		}
	} finally { registry.dispose(); }
});

test('TextMate grammar covers all compiler attributes, SIMD types, extern forms, modifiers, builtins, and operators', async () => {
	const { grammar, registry } = await loadGrammar();
	try {
		const scopesAt = (line: string, text: string, from = 0) => {
			const start = line.indexOf(text, from);
			assert.ok(start >= 0, `missing ${text} in ${line}`);
			const token = grammar.tokenizeLine(line, INITIAL).tokens.find(candidate => candidate.startIndex <= start && start < candidate.endIndex);
			assert.ok(token, `${line}: ${text}`);
			return token.scopes;
		};
		for (const attr of [
			'@alias', '@bits', '@c_layout', '@cfg', '@checked', '@cold', '@count', '@cpu',
			'@ensures', '@inline', '@json', '@last_error', '@link', '@literal',
			'@no_alloc', '@no_copy', '@no_trap', '@old', '@packed', '@requires',
			'@returns_not_retained', '@returns_retained', '@soa', '@terminates', '@trusted', '@weak',
		]) {
			const line = attr === '@alias' ? '@alias query' : `${attr} def x :: i64 = 1`;
			assert.ok(scopesAt(line, attr).includes('storage.modifier.attribute.tsuzuri'), attr);
		}
		assert.ok(scopesAt("    @'a: Eq, #function", "@'a").includes('storage.modifier.attribute.tsuzuri'));
		assert.ok(scopesAt("    @'a: Eq, #function", '#function').includes('storage.modifier.attribute.tsuzuri'));

		const simdTypes = [
			'i8x16', 'i8x32', 'i8ux16', 'i8ux32',
			'i16x8', 'i16x16', 'i16ux8', 'i16ux16',
			'i32x4', 'i32x8', 'i32ux4', 'i32ux8',
			'i64x2', 'i64x4', 'i64ux2', 'i64ux4',
			'f16x8', 'f16x16', 'f32x4', 'f32x8', 'f64x2', 'f64x4',
			'mask8x16', 'mask8x32', 'mask16x8', 'mask16x16', 'mask32x4', 'mask32x8', 'mask64x2', 'mask64x4',
			'Self',
		];
		for (const ty of simdTypes) {
			const line = `let x: ${ty} = v`;
			assert.ok(scopesAt(line, ty).includes('storage.type.tsuzuri'), ty);
		}
		assert.ok(!scopesAt('let x: i128x32 = v', 'i128x32').includes('storage.type.tsuzuri'));

		for (const kw of ['extern', 'type', 'main']) {
			assert.ok(scopesAt('extern type main Window', kw).includes('keyword.declaration.tsuzuri'), `extern type main: ${kw}`);
		}
		assert.ok(scopesAt('extern type main Window', 'Window').includes('entity.name.type.tsuzuri'));
		assert.ok(scopesAt('extern type main', 'main').includes('entity.name.type.tsuzuri'));
		assert.ok(!scopesAt('extern type main', 'main').includes('keyword.declaration.tsuzuri'));

		for (const [line, kind, name] of [
			['extern category Geometry : NSView', 'category', 'Geometry'],
			['extern interface IStream : Com.IUnknown', 'interface', 'IStream'],
		] as const) {
			assert.ok(scopesAt(line, 'extern').includes('keyword.declaration.tsuzuri'), line);
			assert.ok(scopesAt(line, kind).includes('keyword.declaration.tsuzuri'), `${line}: ${kind}`);
			assert.ok(scopesAt(line, name).includes('entity.name.type.tsuzuri'), `${line}: ${name}`);
		}
		assert.ok(!scopesAt('let category = 1', 'category').includes('keyword.declaration.tsuzuri'));
		assert.ok(!scopesAt('let interface = 1', 'interface').includes('keyword.declaration.tsuzuri'));

		for (const line of ['extern "sym" view def get_val :: unit -> i64', 'extern "sym" address def ptr_val :: unit -> i64u']) {
			const kw = line.includes('view') ? 'view' : 'address';
			assert.ok(scopesAt(line, 'extern').includes('keyword.declaration.tsuzuri'), line);
			assert.ok(scopesAt(line, kw).includes('keyword.declaration.tsuzuri'), `${line}: ${kw}`);
			assert.ok(scopesAt(line, 'def').includes('keyword.declaration.tsuzuri'), `${line}: def`);
		}
		assert.ok(scopesAt('extern "sym" view def get_val :: unit -> i64', 'get_val').includes('entity.name.function.tsuzuri'));

		assert.ok(scopesAt('pure def add :: i64 -> i64 = \\x -> x', 'pure').includes('keyword.declaration.tsuzuri'));
		assert.ok(scopesAt("def apply :: pure ('a -> 'b) -> 'a -> 'b", 'pure').includes('keyword.declaration.tsuzuri'));
		assert.ok(!scopesAt('let pure = 1', 'pure').includes('keyword.declaration.tsuzuri'));
		assert.ok(!scopesAt('let y = pure (x)', 'pure').includes('keyword.declaration.tsuzuri'));

		assert.ok(scopesAt('def f :: own i64 -> unit', 'own').includes('keyword.declaration.tsuzuri'));
		assert.ok(scopesAt("def g :: own 'a -> unit", 'own').includes('keyword.declaration.tsuzuri'));
		assert.ok(scopesAt('def h :: own Vec<i64> -> unit', 'own').includes('keyword.declaration.tsuzuri'));
		assert.ok(!scopesAt('let own = 1', 'own').includes('keyword.declaration.tsuzuri'));
		assert.ok(!scopesAt('| x -> own x', 'own').includes('keyword.declaration.tsuzuri'));

		for (const member of ['Range.to', 'Range.downto']) {
			const line = `let f = ${member}`;
			const name = member.split('.')[1];
			assert.ok(scopesAt(line, name).includes('entity.name.function.tsuzuri'), member);
			assert.ok(!scopesAt(line, name).includes('keyword.control.tsuzuri'), member);
		}

		for (const builtin of ['not', 'ignore', 'assert', 'unreachable', 'strdup', 'str', 'int', 'flt', 'sqrt', 'floor', 'ceil', 'abs']) {
			const line = `let x = ${builtin} y`;
			assert.ok(scopesAt(line, builtin).includes('support.function.builtin.tsuzuri'), builtin);
		}
		assert.ok(!scopesAt('let x = Math.abs y', 'abs').includes('support.function.builtin.tsuzuri'));
		assert.ok(!scopesAt('let x = ZString.str y', 'str').includes('support.function.builtin.tsuzuri'));

		for (const [line, op] of [
			['let a = x |?> f', '|?>'],
			['match x with | :? i64 -> 1', ':?'],
			['for i in 0..=10 do ()', '..='],
			['for i in 0..<10 do ()', '..<'],
			['let r = 0<..<10', '<..<'],
			['let r = 0<..10', '<..'],
			['let v = k@[m]', '@'],
			['let v = k?@[m]', '?@'],
			['let y = x |> f $ 1', '$'],
		] as const) {
			assert.ok(scopesAt(line, op).includes('keyword.operator.tsuzuri'), `${line}: ${op}`);
		}
		assert.ok(scopesAt('let s = $"hi {x}"', '$"').includes('string.interpolated.tsuzuri'));
	} finally { registry.dispose(); }
});

async function loadGrammar() {
	const root = path.resolve(__dirname, '../..');
	oniguruma ??= readFile(require.resolve('vscode-oniguruma/release/onig.wasm')).then(data => loadWASM(data));
	await oniguruma;
	const registry = new Registry({
		onigLib: Promise.resolve({ createOnigScanner: patterns => new OnigScanner(patterns), createOnigString: text => new OnigString(text) }),
		loadGrammar: async () => parseRawGrammar(await readFile(path.join(root, 'syntaxes/tsuzuri.tmLanguage.json'), 'utf8'), 'tsuzuri.json'),
	});
	const grammar = await registry.loadGrammar('source.tsuzuri');
	assert.ok(grammar);
	return { grammar, registry };
}
