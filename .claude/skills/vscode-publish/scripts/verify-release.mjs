import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertCompilerVersion } from '../../../../scripts/toolchain/bundle.mjs';
import { extractStdlibCompletions } from '../../../../vsc/scripts/toolchain.mjs';

const repository = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../..');
const require = createRequire(path.join(repository, 'vsc', 'package.json'));
const { readVSIXPackage, readZip } = require('@vscode/vsce/out/zip');
const {
  ExtensionQueryFilterType,
  ExtensionQueryFlags,
  ExtensionVersionFlags,
  TypeInfo,
} = require('azure-devops-node-api/interfaces/GalleryInterfaces');
const { ContractSerializer } = require('azure-devops-node-api/Serialization');
export const hosts = ['darwin-arm64', 'linux-arm64', 'linux-x64', 'win32-arm64', 'win32-x64'];

const VERSION_PATTERN = /^([1-9]\d{3})\.(1[0-2](?:0[1-9]|[12]\d|3[01])|[1-9](?:0[1-9]|[12]\d|3[01]))\.([1-9]\d*)$/;
const ISO_DATE_PATTERN = /^([1-9]\d{3})-(0[1-9]|1[0-2])-(0[1-9]|[12]\d|3[01])$/;
const COMPILER_PATTERN = /^([1-9]\d{3})\.([1-9]|1[0-2])\.([1-9]|[12]\d|3[01])\+stable\.([1-9]\d*)$/;
const MAX_SEGMENT = 2147483647;
const cargoFiles = ['Cargo.toml', 'crates/tsuzuri-diagnostics/Cargo.toml', 'crates/tsuzuri-fast-backend/Cargo.toml', 'crates/tsuzuri-stdlib/Cargo.toml'];
const cargoPackages = ['tsuzuri', 'tsuzuri-diagnostics', 'tsuzuri-fast-backend', 'tsuzuri-stdlib'];
const versionFiles = ['vsc/package.json', 'vsc/package-lock.json', ...cargoFiles, 'Cargo.lock'];
const documentFiles = ['README.md', 'docs/language/01-overview-and-declarations.md', 'docs/language.md', 'docs/stability.md', 'tests/golden/kg/shop/manifest.json'];

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function assertCalendarDate(year, month, day, label) {
  const calendar = new Date(Date.UTC(year, month - 1, day));
  assert.ok(
    calendar.getUTCFullYear() === year && calendar.getUTCMonth() === month - 1 && calendar.getUTCDate() === day,
    `Invalid calendar date in ${label}`,
  );
}

export function parseReleaseVersion(version) {
  assert.equal(typeof version, 'string', 'Use a build-date YYYY.MMDD.N version without leading zeros, such as 2026.1214.1 or 2027.105.1');
  const match = VERSION_PATTERN.exec(version);
  assert.ok(match, 'Use a build-date YYYY.MMDD.N version without leading zeros, such as 2026.1214.1 or 2027.105.1');
  const year = Number(match[1]);
  const mmdd = Number(match[2]);
  const month = Math.floor(mmdd / 100);
  const day = mmdd % 100;
  const sequence = Number(match[3]);
  assert.ok(Number.isSafeInteger(sequence) && sequence <= MAX_SEGMENT, `Invalid release sequence in ${version}`);
  assertCalendarDate(year, month, day, `version: ${version}`);
  return {
    version,
    year,
    month,
    day,
    mmdd,
    sequence,
    datePrefix: `${year}.${mmdd}`,
    isoDate: `${String(year).padStart(4, '0')}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`,
  };
}

export function compilerVersion(version) {
  const { year, month, day, sequence } = parseReleaseVersion(version);
  return `${year}.${month}.${day}+stable.${sequence}`;
}

function parseCompilerVersion(version) {
  const match = COMPILER_PATTERN.exec(version);
  assert.ok(match, `Invalid compiler version: ${version}`);
  const [year, month, day, sequence] = match.slice(1).map(Number);
  assertCalendarDate(year, month, day, `compiler version: ${version}`);
  assert.ok(Number.isSafeInteger(sequence) && sequence <= MAX_SEGMENT, `Invalid compiler sequence in ${version}`);
  return { year, month, day, sequence };
}

export function extensionVersion(version) {
  const { year, month, day, sequence } = parseCompilerVersion(version);
  return `${year}.${month * 100 + day}.${sequence}`;
}

function parseBuildDate(dateInput = new Date()) {
  if (dateInput instanceof Date) {
    assert.ok(!Number.isNaN(dateInput.getTime()), 'Invalid Date instance');
    const year = dateInput.getFullYear();
    const month = dateInput.getMonth() + 1;
    const day = dateInput.getDate();
    assertCalendarDate(year, month, day, 'build date');
    const mmdd = month * 100 + day;
    return {
      year,
      month,
      day,
      mmdd,
      datePrefix: `${year}.${mmdd}`,
      isoDate: `${String(year).padStart(4, '0')}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`,
    };
  }
  assert.equal(typeof dateInput, 'string', 'Build date must be a Date or YYYY-MM-DD string');
  const match = ISO_DATE_PATTERN.exec(dateInput);
  assert.ok(match, `Invalid --date '${dateInput}'; expected YYYY-MM-DD`);
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  assertCalendarDate(year, month, day, `date: ${dateInput}`);
  const mmdd = month * 100 + day;
  return {
    year,
    month,
    day,
    mmdd,
    datePrefix: `${year}.${mmdd}`,
    isoDate: dateInput,
  };
}

export function extractChangelogVersions(changelogText) {
  return [...changelogText.matchAll(/^## ([^\s]+)(?:[ \t]|$)/gm)]
    .map(match => match[1])
    .filter(version => version.toLowerCase() !== 'unreleased');
}

export function extractGitTagVersions(tagOutput) {
  const versions = [];
  for (const line of tagOutput.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const refPart = trimmed.includes('\t') ? trimmed.split('\t')[1] : trimmed;
    if (refPart.endsWith('^{}')) continue;
    const normalized = refPart.replace(/^refs\/tags\//, '');
    if (normalized.startsWith('vsc-v')) versions.push(normalized.slice('vsc-v'.length));
    else if (/^v\d+\./.test(normalized)) versions.push(normalized.slice(1));
  }
  return versions;
}

export function resolveNextVersion(existingVersions, dateInput = new Date()) {
  const { datePrefix, isoDate } = parseBuildDate(dateInput);
  const prefix = `${datePrefix}.`;
  const sameDay = new Set();
  let maxSequence = 0;
  for (const candidate of existingVersions) {
    if (typeof candidate !== 'string' || !candidate.startsWith(prefix)) continue;
    const rest = candidate.slice(prefix.length);
    if (!/^[1-9]\d*$/.test(rest)) continue;
    const sequence = Number(rest);
    assert.ok(Number.isSafeInteger(sequence) && sequence >= 1 && sequence <= MAX_SEGMENT, `Invalid release sequence in ${candidate}`);
    sameDay.add(candidate);
    if (sequence > maxSequence) maxSequence = sequence;
  }
  assert.ok(maxSequence < MAX_SEGMENT, `No release sequence remains for ${isoDate}`);
  const existingSameDay = [...sameDay].sort(
    (left, right) => Number(left.slice(prefix.length)) - Number(right.slice(prefix.length)),
  );
  const version = `${prefix}${maxSequence + 1}`;
  return {
    date: isoDate,
    version,
    compilerVersion: compilerVersion(version),
    sequence: maxSequence + 1,
    existingSameDay,
  };
}

function validateVersion(version) {
  return parseReleaseVersion(version);
}

function cargoVersion(text, file) {
  const match = /^version[ \t]*=[ \t]*"([^"]+)"/m.exec(text);
  assert.ok(match, `Missing Cargo version in ${file}`);
  return match[1];
}

function cargoLockVersions(text) {
  return new Map([...text.matchAll(/^\[\[package\]\]\r?\nname = "(tsuzuri(?:-diagnostics|-fast-backend|-stdlib)?)"\r?\nversion = "([^"]+)"/gm)]
    .map(([, name, version]) => [name, version]));
}

function replaceField(text, pattern, replacement, label, count) {
  const matches = [...text.matchAll(pattern)];
  if (count === undefined) assert.ok(matches.length > 0, `Missing ${label}`);
  else assert.equal(matches.length, count, `${label}: expected ${count} field(s), found ${matches.length}`);
  return text.replace(pattern, replacement);
}

function updateDocuments(texts, compiler) {
  const readme = [
    [/(現在は \*\*)[^ *]+( — 単一仕様)/g, `$1${compiler}$2`],
    [/(^Tsuzuri )[^\s]+( REPL;)/gm, `$1${compiler}$2`],
    [/(`tsuzuri )[^`\s]+(` の形式)/g, `$1${compiler}$2`],
  ];
  for (const [pattern, replacement] of readme) texts['README.md'] = replaceField(texts['README.md'], pattern, replacement, 'README compiler version', 1);
  for (const file of ['docs/language/01-overview-and-declarations.md', 'docs/language.md']) {
    texts[file] = replaceField(texts[file], /^(# Tsuzuri )[^\s]+( 言語仕様)/gm, `$1${compiler}$2`, file, 1);
  }
  texts['docs/stability.md'] = replaceField(texts['docs/stability.md'], /(現行バージョンは Tsuzuri )[^\s）)]+/g, `$1${compiler}`, 'docs/stability.md compiler version', 1);
  texts['tests/golden/kg/shop/manifest.json'] = replaceField(texts['tests/golden/kg/shop/manifest.json'], /("compiler": "tsuzuri )[^"]+("|$)/g,
    `$1${compiler}$2`, 'KG golden compiler version', 1);
}

function updateChangelog(text, release, compiler) {
  const eol = text.includes('\r\n') ? '\r\n' : '\n';
  const lines = text.split(/\r?\n/);
  const heading = `## ${release.version} - ${release.isoDate}`;
  let start = lines.indexOf(heading);
  const existing = start >= 0;
  if (!existing) {
    assert.equal(lines[0], '# Changelog', 'Missing changelog title');
    start = lines.indexOf('## Unreleased');
    if (start >= 0) lines[start] = heading;
    else { lines.splice(1, 0, '', heading); start = 2; }
    if (lines[start + 1] !== '') lines.splice(start + 1, 0, '');
  }
  const next = lines.findIndex((line, index) => index > start && /^## /.test(line));
  const end = next < 0 ? lines.length : next;
  const note = `- Bundled compiler: \`${compiler}\`.`;
  const noteIndex = lines.findIndex((line, index) => index > start && index < end && /^- Bundled compiler:/.test(line));
  if (noteIndex >= 0) lines[noteIndex] = note;
  else if (!existing) {
    let at = start + 1;
    if (lines[at] === '') at++;
    lines.splice(at, 0, note, '');
  }
  return lines.join(eol);
}

async function readFiles(root, files) {
  return Object.fromEntries(await Promise.all(files.map(async file => [file, await readFile(path.join(root, file), 'utf8')])));
}

function checkVersionFiles(texts, version) {
  const compiler = compilerVersion(version);
  const pkg = JSON.parse(texts['vsc/package.json']);
  const lock = JSON.parse(texts['vsc/package-lock.json']);
  assert.equal(pkg.version, version, 'vsc/package.json version mismatch');
  assert.equal(lock.version, version, 'vsc/package-lock.json version mismatch');
  assert.equal(lock.packages?.['']?.version, version, 'vsc/package-lock.json root package version mismatch');
  for (const file of cargoFiles) assert.equal(cargoVersion(texts[file], file), compiler, `${file} compiler version mismatch`);
  const locked = cargoLockVersions(texts['Cargo.lock']);
  for (const name of cargoPackages) assert.equal(locked.get(name), compiler, `Cargo.lock ${name} compiler version mismatch`);
  return { version, compilerVersion: compiler };
}

export async function checkReleaseVersion(version, root = repository) {
  const texts = await readFiles(root, versionFiles);
  return checkVersionFiles(texts, version ?? JSON.parse(texts['vsc/package.json']).version);
}

export async function setReleaseVersion(version, root = repository) {
  const release = parseReleaseVersion(version);
  const compiler = compilerVersion(version);
  const texts = await readFiles(root, [...versionFiles, ...documentFiles, 'vsc/CHANGELOG.md']);
  const oldCompiler = cargoVersion(texts['Cargo.toml'], 'Cargo.toml');
  if (COMPILER_PATTERN.test(oldCompiler)) {
    const old = parseCompilerVersion(oldCompiler);
    if (old.year > release.year || (old.year === release.year && (old.month > release.month
      || (old.month === release.month && (old.day > release.day || (old.day === release.day && old.sequence > release.sequence)))))) {
      throw new Error(`Cannot lower compiler version from ${oldCompiler} to ${compiler}; choose a newer release version`);
    }
  }
  const next = { ...texts };
  next['vsc/package.json'] = replaceField(next['vsc/package.json'], /^([ \t]*"version":[ \t]*)"[^"]*"/gm, `$1"${version}"`, 'vsc/package.json version', 1);
  next['vsc/package-lock.json'] = replaceField(next['vsc/package-lock.json'], /^(\{\r?\n[ \t]*"name": "tsuzuri",\r?\n[ \t]*"version":[ \t]*)"[^"]*"/gm, `$1"${version}"`, 'vsc/package-lock.json version', 1);
  next['vsc/package-lock.json'] = replaceField(next['vsc/package-lock.json'], /("":\s*\{\r?\n[ \t]*"name": "tsuzuri",\r?\n[ \t]*"version":[ \t]*)"[^"]*"/gm, `$1"${version}"`, 'vsc/package-lock.json root package version', 1);
  for (const file of cargoFiles) next[file] = replaceField(next[file], /^(version[ \t]*=[ \t]*)"[^"]+"/gm, `$1"${compiler}"`, file, 1);
  next['Cargo.lock'] = replaceField(next['Cargo.lock'], /^(\[\[package\]\]\r?\nname = "tsuzuri(?:-diagnostics|-fast-backend|-stdlib)?"\r?\nversion = )"[^"]+"/gm,
    `$1"${compiler}"`, 'Cargo.lock workspace versions', cargoPackages.length);
  updateDocuments(next, compiler);
  next['vsc/CHANGELOG.md'] = updateChangelog(next['vsc/CHANGELOG.md'], release, compiler);
  const result = checkVersionFiles(next, version);
  for (const file of Object.keys(next)) if (next[file] !== texts[file]) await writeFile(path.join(root, file), next[file]);
  return result;
}

export async function verifyVsix(version, host, file) {
  const parsedVersion = validateVersion(version);
  assert.ok(hosts.includes(host), `Unsupported release target: ${host}`);
  const filename = `tsuzuri-${version}-${host}.vsix`;
  assert.equal(path.basename(file), filename, 'Unexpected VSIX filename');
  const checksum = (await readFile(`${file}.sha256`, 'utf8')).trim().split('  ');
  assert.equal(checksum.length, 2, 'Invalid VSIX checksum file');
  assert.match(checksum[0], /^[0-9a-f]{64}$/, 'Invalid VSIX SHA-256');
  assert.equal(checksum[1], filename, 'Checksum filename mismatch');
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  assert.equal(hash.digest('hex'), checksum[0], 'VSIX SHA-256 mismatch');

  const entries = [];
  const contents = await readZip(file, name => {
    entries.push(name);
    return ['extension/toolchain/manifest.json', 'extension/changelog.md'].includes(name);
  });
  const files = new Set(entries);
  assert.equal(files.size, entries.length, 'Duplicate VSIX entries');
  const { manifest, xmlManifest } = await readVSIXPackage(file);
  assert.equal(manifest.publisher, 'tmidorikawa', 'VSIX publisher mismatch');
  assert.equal(manifest.name, 'tsuzuri', 'VSIX name mismatch');
  assert.equal(manifest.version, version, 'VSIX version mismatch');
  assert.equal(manifest.main, './dist/extension.js', 'VSIX entry point mismatch');
  const identity = xmlManifest.PackageManifest?.Metadata?.[0]?.Identity?.[0]?.$;
  assert.ok(identity, 'Missing VSIX identity');
  for (const [key, value] of Object.entries({ Publisher: 'tmidorikawa', Id: 'tsuzuri', Version: version, TargetPlatform: host })) {
    assert.equal(identity[key], value, `VSIX ${key} mismatch`);
  }
  const toolchain = contents.get('extension/toolchain/manifest.json');
  assert.ok(toolchain, 'Missing bundled toolchain manifest');
  const tools = JSON.parse(toolchain.toString('utf8'));
  assert.equal(`${tools.platform}-${tools.arch}`, host, 'Toolchain host mismatch');
  assert.match(tools.id, /^[0-9a-f]{64}$/, 'Invalid toolchain identity');
  const compiler = compilerVersion(version);
  assertCompilerVersion(`tsuzuri ${compiler}`, tools.compiler);
  const suffix = host.startsWith('win32-') ? '.exe' : '';
  for (const name of ['tsuzuri', 'tsuzuri-clang', 'clang', 'wasm-ld']) {
    assert.ok(files.has(`extension/toolchain/bin/${name}${suffix}`), `Missing bundled tool: ${name}`);
  }
  assert.ok(files.has('extension/dist/extension.js'), 'Missing extension bundle');
  assert.equal(files.has('extension/resources/codelldb.vsix'), host !== 'win32-arm64', 'Bundled debugger policy mismatch');
  const changelog = contents.get('extension/changelog.md');
  assert.ok(changelog, 'Missing packaged changelog');
  assert.match(
    changelog.toString('utf8'),
    new RegExp(`^## ${escapeRegExp(version)} - ${escapeRegExp(parsedVersion.isoDate)}[ \\t]*$`, 'm'),
    'Missing release notes for this version and build date',
  );
  return { publisher: manifest.publisher, name: manifest.name, version, compilerVersion: compiler, host, sha256: checksum[0], toolchainId: tools.id, file: path.resolve(file) };
}

function formatVersionTarget(item) {
  return `${item?.version ?? 'unknown'}@${item?.targetPlatform || 'universal'}`;
}

function assertValidatedTargets(items, label) {
  for (const item of items) {
    assert.ok(Number.isInteger(item.flags), `Invalid ${label} flags: ${item.targetPlatform}`);
    assert.equal(item.flags & ExtensionVersionFlags.Validated, ExtensionVersionFlags.Validated,
      `${label} validation is not complete: ${item.targetPlatform}${item.validationResultMessage ? `: ${item.validationResultMessage}` : ''}. Do not republish uploaded packages.`);
  }
}

export async function queryLatestMarketplace(fetchImpl = globalThis.fetch) {
  const marketplaceUrl = (process.env.VSCE_MARKETPLACE_URL || 'https://marketplace.visualstudio.com').replace(/\/+$/, '');
  const response = await fetchImpl(`${marketplaceUrl}/_apis/public/gallery/extensionquery`, {
    method: 'POST',
    headers: {
      Accept: 'application/json;api-version=3.0-preview.1',
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({
      filters: [{
        pageNumber: 1,
        pageSize: 1,
        criteria: [
          { filterType: ExtensionQueryFilterType.Name, value: 'tmidorikawa.tsuzuri' },
          { filterType: ExtensionQueryFilterType.InstallationTarget, value: 'Microsoft.VisualStudio.Code' },
        ],
      }],
      flags: ExtensionQueryFlags.IncludeLatestVersionOnly
        | ExtensionQueryFlags.IncludeVersionProperties
        | ExtensionQueryFlags.ExcludeNonValidated,
    }),
    signal: AbortSignal.timeout(120000),
  });
  assert.ok(response.ok, `Marketplace extensionquery failed: HTTP ${response.status} ${response.statusText}`);
  const payload = await response.json();
  if (payload?.errorCode !== undefined) {
    throw new Error(payload.message || `Marketplace extensionquery error: ${payload.errorCode}`);
  }
  const extensions = ContractSerializer.deserialize(
    payload?.results?.[0]?.extensions ?? [],
    TypeInfo.PublishedExtension,
    false,
    false,
  );
  const match = extensions?.find(
    item => `${item.publisher?.publisherName ?? ''}.${item.extensionName ?? ''}`.toLowerCase() === 'tmidorikawa.tsuzuri',
  );
  assert.ok(match, 'Extension tmidorikawa.tsuzuri not found in Marketplace IncludeLatestVersionOnly query');
  return match;
}

export function verifyMarketplace(version, metadata, latestMetadata) {
  validateVersion(version);
  assert.equal(metadata.publisher?.publisherName, 'tmidorikawa', 'Marketplace publisher mismatch');
  assert.equal(metadata.extensionName, 'tsuzuri', 'Marketplace name mismatch');
  assert.ok(Array.isArray(metadata.versions), 'Missing Marketplace versions');
  const versions = metadata.versions.filter(item => item.version === version);
  assert.deepEqual(versions.map(item => item.targetPlatform).sort(), hosts,
    'Marketplace target set mismatch (missing, duplicate, or unexpected targets). If uploads were accepted, inspect propagation before retrying publication.');
  assertValidatedTargets(versions, 'Marketplace');
  const orphaned = metadata.versions.filter(item => !hosts.includes(item.targetPlatform));
  assert.equal(orphaned.length, 0,
    `Marketplace has unsupported or orphaned targetPlatform entries: ${orphaned.map(formatVersionTarget).join(', ')}`);

  if (latestMetadata !== undefined) {
    assert.ok(latestMetadata && typeof latestMetadata === 'object', 'Missing Marketplace IncludeLatestVersionOnly metadata');
    assert.equal(latestMetadata.publisher?.publisherName, 'tmidorikawa', 'Marketplace IncludeLatestVersionOnly publisher mismatch');
    assert.equal(latestMetadata.extensionName, 'tsuzuri', 'Marketplace IncludeLatestVersionOnly name mismatch');
    assert.ok(Array.isArray(latestMetadata.versions), 'Missing Marketplace IncludeLatestVersionOnly versions');
    const orphanedLatest = latestMetadata.versions.filter(item => !hosts.includes(item.targetPlatform));
    assert.equal(orphanedLatest.length, 0,
      `Marketplace IncludeLatestVersionOnly has unsupported or orphaned targetPlatform entries: ${orphanedLatest.map(formatVersionTarget).join(', ')}`);
    const wrongVersionLatest = latestMetadata.versions.filter(item => item.version !== version);
    assert.equal(wrongVersionLatest.length, 0,
      `Marketplace IncludeLatestVersionOnly returned unexpected version entries: ${wrongVersionLatest.map(formatVersionTarget).join(', ')}`);
    assert.deepEqual(latestMetadata.versions.map(item => item.targetPlatform).sort(), hosts,
      'Marketplace IncludeLatestVersionOnly target set mismatch (missing, duplicate, or unexpected targets).');
    assertValidatedTargets(latestMetadata.versions, 'Marketplace IncludeLatestVersionOnly');
  }
  return { publisher: 'tmidorikawa', name: 'tsuzuri', version, hosts, validated: true };
}

async function collectReleasedVersions() {
  const found = new Set();
  const localTags = execFileSync('git', ['--no-pager', 'tag', '-l', 'vsc-v*'], {
    cwd: repository,
    encoding: 'utf8',
    timeout: 30000,
  });
  for (const item of extractGitTagVersions(localTags)) found.add(item);
  const remoteTags = execFileSync('git', ['ls-remote', '--tags', 'origin', 'refs/tags/vsc-v*'], {
    cwd: repository,
    encoding: 'utf8',
    timeout: 60000,
  });
  for (const item of extractGitTagVersions(remoteTags)) found.add(item);
  const compiler = cargoVersion(await readFile(path.join(repository, 'Cargo.toml'), 'utf8'), 'Cargo.toml');
  if (COMPILER_PATTERN.test(compiler)) found.add(extensionVersion(compiler));
  const json = execFileSync(process.execPath, [require.resolve('@vscode/vsce/vsce'), 'show', 'tmidorikawa.tsuzuri', '--json'],
    { encoding: 'utf8', timeout: 120000, maxBuffer: 8 * 1024 * 1024 });
  const metadata = JSON.parse(json);
  for (const item of metadata?.versions ?? []) {
    if (typeof item?.version === 'string') found.add(item.version);
  }
  return found;
}

export async function collectCompilerAttributes(root) {
  const syntax = await readFile(path.join(root, 'src/syntax.rs'), 'utf8');
  const attrs = new Set();
  const effectBlock = /impl EffectKind \{[\s\S]*?\n\}/.exec(syntax)?.[0] ?? '';
  for (const match of effectBlock.matchAll(/EffectKind::\w+\s*=>\s*"([a-z_]+)"/g)) {
    attrs.add(match[1]);
  }
  for (const file of ['src/parser.rs', 'src/parse_control.rs']) {
    const src = await readFile(path.join(root, file), 'utf8');
    const lines = src.split(/\r?\n/);
    for (let i = 0; i < lines.length; i += 1) {
      if (!lines[i].includes('TokenKind::At')) continue;
      // Match attribute-name checks right after a `TokenKind::At` guard or lookahead (`@cold` sits in the same `match` arm block).
      const windowEnd = Math.min(lines.length, i + 45);
      for (let j = i; j < windowEnd; j += 1) {
        if (j > i + 2 && /^\s*(?:pub(?:\([^)]*\))?\s+)?fn\s+/.test(lines[j])) break;
        const match = /Some\(TokenKind::Ident\(name\)\) if (name == "[a-z_]+"(?:\s*\|\|\s*name == "[a-z_]+")*)/.exec(lines[j]);
        if (!match) continue;
        for (const quoted of match[1].matchAll(/"([a-z_]+)"/g)) attrs.add(quoted[1]);
      }
    }
  }
  return [...attrs].sort();
}

export function deriveSimdTypes() {
  const types = [];
  for (const width of [128, 256]) {
    for (const bits of [8, 16, 32, 64]) {
      const lanes = width / bits;
      types.push(`i${bits}x${lanes}`, `i${bits}ux${lanes}`, `mask${bits}x${lanes}`);
      if (bits >= 16) types.push(`f${bits}x${lanes}`);
    }
  }
  return types;
}

function extractJsStringSet(source, name) {
  const escaped = escapeRegExp(name);
  const setLiteral = new RegExp(`(?:export\\s+)?const\\s+${escaped}\\s*=\\s*new\\s+Set\\(\\[([\\s\\S]*?)\\]\\)`).exec(source);
  if (setLiteral) return new Set([...setLiteral[1].matchAll(/'([^']+)'/g)].map(match => match[1]));
  const splitLiteral = new RegExp(`(?:export\\s+)?const\\s+${escaped}\\s*=\\s*new\\s+Set\\('([^']+)'\\.split\\(' '\\)\\)`).exec(source);
  if (splitLiteral) return new Set(splitLiteral[1].split(' ').filter(Boolean));
  const plainString = new RegExp(`(?:export\\s+)?const\\s+${escaped}\\s*=\\s*'([^']+)'`).exec(source);
  if (plainString) return new Set(plainString[1].split(' ').filter(Boolean));
  return null;
}

async function listExpectedStdlibCompletionKeys(stdDir) {
  const keys = new Set();
  for (const name of (await readdir(stdDir)).sort()) {
    if (!/\.(tz|tc|tt)$/.test(name)) continue;
    const source = await readFile(path.join(stdDir, name), 'utf8');
    const module = path.basename(name, path.extname(name));
    const lines = source.split(/\r?\n/);
    for (const line of lines) {
      if (name.endsWith('.tt')) {
        const match = /^[ \t]+(?:(?:pure|const)\s+)?def\s+([A-Za-z_][A-Za-z_0-9]*)\s*(?:\{[^}]*\}\s*)?::/.exec(line);
        if (match && !match[1].startsWith('__')) keys.add(`${module}.${match[1]}`);
      } else {
        const match = /^(?:(?:export|pure|const)\s+)*def\s+(?:rec\s+)?([A-Za-z_][A-Za-z_0-9]*)\s*(?:\{[^}]*\}\s*)?::/.exec(line);
        if (match && !match[1].startsWith('__')) keys.add(`${module}.${match[1]}`);
      }
    }
  }
  return keys;
}

let cachedOniguruma;

async function tokenizeWithGrammar(grammarFile, lines) {
  const { Registry, parseRawGrammar, INITIAL } = require('vscode-textmate');
  const { loadWASM, OnigScanner, OnigString } = require('vscode-oniguruma');
  cachedOniguruma ??= readFile(require.resolve('vscode-oniguruma/release/onig.wasm')).then(data => loadWASM(data));
  await cachedOniguruma;
  const raw = await readFile(grammarFile, 'utf8');
  const registry = new Registry({
    onigLib: Promise.resolve({
      createOnigScanner: patterns => new OnigScanner(patterns),
      createOnigString: text => new OnigString(text),
    }),
    loadGrammar: async () => parseRawGrammar(raw, 'tsuzuri.json'),
  });
  try {
    const grammar = await registry.loadGrammar('source.tsuzuri');
    assert.ok(grammar, 'Failed to load TextMate grammar');
    return lines.map(line => grammar.tokenizeLine(line, INITIAL).tokens);
  } finally {
    registry.dispose();
  }
}

function tokenScopesAt(line, tokens, text, from = 0) {
  const start = line.indexOf(text, from);
  if (start < 0) return [];
  const token = tokens.find(candidate => candidate.startIndex <= start && start < candidate.endIndex);
  return token ? token.scopes : [];
}

export async function checkExtensionParity(root = repository) {
  const errors = [];
  const check = (condition, message) => {
    if (!condition) errors.push(message);
  };
  const [
    coreTs,
    editorTs,
    lexerRs,
    stdlibRs,
    syntaxRs,
    numericRs,
    builtinsRs,
    packageRs,
    capabilitiesRs,
    parserRs,
    extensionTs,
    testingTs,
  ] = await Promise.all([
    readFile(path.join(root, 'vsc/src/core.ts'), 'utf8'),
    readFile(path.join(root, 'vsc/src/editor.ts'), 'utf8'),
    readFile(path.join(root, 'src/lexer.rs'), 'utf8'),
    readFile(path.join(root, 'crates/tsuzuri-stdlib/src/lib.rs'), 'utf8'),
    readFile(path.join(root, 'src/syntax.rs'), 'utf8'),
    readFile(path.join(root, 'src/numeric.rs'), 'utf8'),
    readFile(path.join(root, 'src/check/builtins.rs'), 'utf8'),
    readFile(path.join(root, 'src/package.rs'), 'utf8'),
    readFile(path.join(root, 'src/capabilities.rs'), 'utf8'),
    readFile(path.join(root, 'src/parser.rs'), 'utf8'),
    readFile(path.join(root, 'vsc/src/extension.ts'), 'utf8'),
    readFile(path.join(root, 'vsc/src/testing.ts'), 'utf8'),
  ]);

  // 1. Reserved words: src/lexer.rs vs vsc/src/core.ts
  const identifierBlock = lexerRs.slice(lexerRs.indexOf('fn identifier'), lexerRs.indexOf('name => TokenKind::Ident'));
  const rustKeywords = [...identifierBlock.matchAll(/"(\w+)" => TokenKind::/g)].map(match => match[1]);
  const coreReserved = extractJsStringSet(coreTs, 'reservedWords');
  check(coreReserved !== null, 'Missing reservedWords in vsc/src/core.ts');
  if (coreReserved) {
    for (const word of rustKeywords) check(coreReserved.has(word), `vsc/src/core.ts reservedWords missing '${word}'`);
    for (const word of coreReserved) check(rustKeywords.includes(word), `vsc/src/core.ts reservedWords has extra '${word}'`);
  }

  // 2. Reserved stdlib modules: crates/tsuzuri-stdlib/src/lib.rs vs vsc/src/core.ts
  const modulesStart = stdlibRs.indexOf('pub const RESERVED_MODULES');
  const rustModules = [...stdlibRs.slice(modulesStart, stdlibRs.indexOf('];', modulesStart)).matchAll(/"(\w+)"/g)].map(match => match[1]);
  const coreModules = extractJsStringSet(coreTs, 'libraryModules');
  check(coreModules !== null, 'Missing libraryModules in vsc/src/core.ts');
  if (coreModules) {
    for (const mod of rustModules) check(coreModules.has(mod), `vsc/src/core.ts libraryModules missing '${mod}'`);
    for (const mod of coreModules) check(rustModules.includes(mod), `vsc/src/core.ts libraryModules has extra '${mod}'`);
  }

  // 3. Fallback keywords: src/lexer.rs + CONTEXTUAL_KEYWORDS vs vsc/src/editor.ts
  const contextualBlock = /pub const CONTEXTUAL_KEYWORDS[\s\S]*?\];/.exec(syntaxRs)?.[0] ?? '';
  const contextualKeywords = [...contextualBlock.matchAll(/"([a-z_]+)"/g)].map(match => match[1]);
  const editorKeywords = extractJsStringSet(editorTs, 'keywords');
  check(editorKeywords !== null, 'Missing keywords in vsc/src/editor.ts');
  if (editorKeywords) {
    for (const word of rustKeywords) check(editorKeywords.has(word), `vsc/src/editor.ts keywords missing reserved word '${word}'`);
    for (const word of contextualKeywords) check(editorKeywords.has(word), `vsc/src/editor.ts keywords missing contextual keyword '${word}'`);
  }

  // 4. Fallback types: scalars + NUMERIC_NAMES + 30 SIMD types vs vsc/src/editor.ts
  const numericNamesBlock = /pub const NUMERIC_NAMES[\s\S]*?\];/.exec(numericRs)?.[0] ?? '';
  const numericNames = [...numericNamesBlock.matchAll(/"([a-z0-9]+)"/g)].map(match => match[1]);
  const scalarTypes = ['bool', 'unit', 'string', 'utf8string', 'char', 'utf8char', 'bigint', 'fix64', 'fix128', 'Self'];
  const simdTypes = deriveSimdTypes();
  const editorTypes = extractJsStringSet(editorTs, 'types');
  check(editorTypes !== null, 'Missing types in vsc/src/editor.ts');
  if (editorTypes) {
    for (const ty of [...scalarTypes, ...numericNames, ...simdTypes]) {
      check(editorTypes.has(ty), `vsc/src/editor.ts types missing '${ty}'`);
    }
  }

  // 5. TextMate grammar checks
  const attrs = await collectCompilerAttributes(root);
  check(attrs.length >= 26, `Expected at least 26 compiler @ attributes, found ${attrs.length}`);
  const shortSuffixBlock = /const SHORT_SUFFIXES[\s\S]*?\];/.exec(numericRs)?.[0] ?? '';
  const shortSuffixes = [...shortSuffixBlock.matchAll(/\("([a-zA-Z]+)",\s*"[a-z0-9]+"\)/g)].map(match => match[1]);
  const numericSuffixes = [...new Set([...shortSuffixes, ...numericNames, 'fx', 'qfx', 'n', 'I'])];
  const dotMemberBlock = /fn is_dot_member[\s\S]*?\n    \}/.exec(parserRs)?.[0] ?? '';
  const dotMembers = [...dotMemberBlock.matchAll(/TokenKind::(\w+)/g)]
    .map(match => match[1])
    .filter(name => name !== 'Ident')
    .map(name => name.toLowerCase());
  const builtinNameBlock = /pub fn name\(self\)[\s\S]*?\n    \}/.exec(builtinsRs)?.[0] ?? '';
  const unqualifiedBuiltins = [...new Set(
    [...builtinNameBlock.matchAll(/=> "([^"]+)"/g)]
      .map(match => match[1])
      .filter(name => !name.includes('.') && !name.startsWith('__') && !name.startsWith('$')),
  )];

  const checks = [];
  for (const attr of attrs) {
    const line = attr === 'alias' ? '@alias query' : `@${attr} def x :: i64 = 1`;
    checks.push({ line, text: `@${attr}`, scope: 'storage.modifier.attribute.tsuzuri', label: `grammar attribute @${attr}` });
  }
  for (const ty of [...scalarTypes, ...numericNames, ...simdTypes]) {
    checks.push({ line: `let x: ${ty} = v`, text: ty, scope: 'storage.type.tsuzuri', label: `grammar type ${ty}` });
  }
  for (const suffix of numericSuffixes) {
    const literal = suffix.startsWith('f') || suffix.startsWith('d') || suffix.startsWith('r')
      || suffix.startsWith('qfx') || ['hf', 'lf', 'qf', 'hm', 'qm', 'qr', 'm', 'r'].includes(suffix)
      ? `1.5${suffix}`
      : `10${suffix}`;
    checks.push({ line: `let n = ${literal}`, text: literal, scope: 'constant.numeric.tsuzuri', label: `grammar numeric suffix ${suffix}` });
  }
  for (const member of dotMembers) {
    checks.push({ line: `let f = Range.${member}`, text: member, scope: 'entity.name.function.tsuzuri', label: `grammar dot-member .${member}` });
  }
  for (const [line, text, scope, label] of [
    ['extern type copy Hwnd', 'copy', 'keyword.declaration.tsuzuri', 'grammar extern type copy'],
    ['extern type local Handle', 'local', 'keyword.declaration.tsuzuri', 'grammar extern type local'],
    ['extern type main Window', 'main', 'keyword.declaration.tsuzuri', 'grammar extern type main'],
    ['extern class Obj : Base', 'class', 'keyword.declaration.tsuzuri', 'grammar extern class'],
    ['extern category Cat : Base', 'category', 'keyword.declaration.tsuzuri', 'grammar extern category'],
    ['extern protocol Proto', 'protocol', 'keyword.declaration.tsuzuri', 'grammar extern protocol'],
    ['extern interface Iface : Base', 'interface', 'keyword.declaration.tsuzuri', 'grammar extern interface'],
    ['extern "sym" view def gv :: unit -> i64', 'view', 'keyword.declaration.tsuzuri', 'grammar extern view def'],
    ['extern "sym" address def pv :: unit -> i64u', 'address', 'keyword.declaration.tsuzuri', 'grammar extern address def'],
    ['pure def add :: i64 -> i64 = \\x -> x', 'pure', 'keyword.declaration.tsuzuri', 'grammar pure def'],
    ['def f :: own i64 -> unit', 'own', 'keyword.declaration.tsuzuri', 'grammar own type modifier'],
    ['let a = x |?> f', '|?>', 'keyword.operator.tsuzuri', 'grammar operator |?>'],
    ['match x with | :? i64 -> 1', ':?', 'keyword.operator.tsuzuri', 'grammar operator :?'],
    ['for i in 0..=10 do ()', '..=', 'keyword.operator.tsuzuri', 'grammar operator ..='],
    ['for i in 0..<10 do ()', '..<', 'keyword.operator.tsuzuri', 'grammar operator ..<'],
    ['let r = 0<..10', '<..', 'keyword.operator.tsuzuri', 'grammar operator <..'],
    ['let r = 0<..<10', '<..<', 'keyword.operator.tsuzuri', 'grammar operator <..<'],
    ['let v = k@[m]', '@', 'keyword.operator.tsuzuri', 'grammar operator @['],
    ['let v = k?@[m]', '?@', 'keyword.operator.tsuzuri', 'grammar operator ?@['],
    ['let y = x |> f $ 1', '$', 'keyword.operator.tsuzuri', 'grammar operator $'],
  ]) {
    checks.push({ line, text, scope, label });
  }
  for (const builtin of unqualifiedBuiltins) {
    checks.push({ line: `let x = ${builtin} y`, text: builtin, scope: 'support.function.builtin.tsuzuri', label: `grammar builtin ${builtin}` });
  }
  const tokenized = await tokenizeWithGrammar(path.join(root, 'vsc/syntaxes/tsuzuri.tmLanguage.json'), checks.map(item => item.line));
  for (let i = 0; i < checks.length; i += 1) {
    const item = checks[i];
    const scopes = tokenScopesAt(item.line, tokenized[i], item.text);
    check(scopes.includes(item.scope), `${item.label}: expected scope ${item.scope}, got [${scopes.join(', ')}]`);
  }

  // 6. Manifest sections, capabilities, tzlib/package/options, and .tzlib watchers
  const parseManifestStart = packageRs.indexOf('pub fn parse_manifest');
  const parseManifestMatch = packageRs.indexOf('match section {', parseManifestStart);
  const parseManifestHeader = packageRs.slice(parseManifestStart, parseManifestMatch > parseManifestStart ? parseManifestMatch : parseManifestStart + 6000);
  const rustSections = [...new Set([...parseManifestHeader.matchAll(/cursor\.take\("\[([a-z0-9_-]+)\]"\)/g)].map(match => match[1]))];
  const coreSections = extractJsStringSet(coreTs, 'validManifestSections');
  check(coreSections !== null, 'Missing validManifestSections in vsc/src/core.ts');
  if (coreSections) {
    for (const section of rustSections) check(coreSections.has(section), `vsc/src/core.ts validManifestSections missing '${section}'`);
    for (const section of coreSections) check(rustSections.includes(section), `vsc/src/core.ts validManifestSections has extra '${section}'`);
  }
  const capNamesLine = /pub const NAMES:\s*&'static str\s*=\s*"([^"]+)"/.exec(capabilitiesRs)?.[1] ?? '';
  const rustCapabilities = capNamesLine.split(',').map(item => item.trim()).filter(Boolean);
  const coreCapabilities = extractJsStringSet(coreTs, 'validManifestCapabilities');
  check(coreCapabilities !== null, 'Missing validManifestCapabilities in vsc/src/core.ts');
  if (coreCapabilities) {
    for (const cap of rustCapabilities) check(coreCapabilities.has(cap), `vsc/src/core.ts validManifestCapabilities missing '${cap}'`);
    for (const cap of coreCapabilities) check(rustCapabilities.includes(cap), `vsc/src/core.ts validManifestCapabilities has extra '${cap}'`);
  }
  check(/function validTzlibUrl\(/.test(coreTs) && /form === 'tzlib'/.test(coreTs), 'vsc/src/core.ts missing tzlib dependency support');
  check(/form === 'package'/.test(coreTs), 'vsc/src/core.ts missing package rename dependency support');
  check(/extraKey === 'trusted'/.test(coreTs), 'vsc/src/core.ts missing trusted dependency option support');
  check(/extraKey === 'namespace'/.test(coreTs), 'vsc/src/core.ts missing namespace dependency option support');
  check(/sourceFiles\s*=\s*'[^']*tzlib[^']*'/.test(coreTs), 'vsc/src/core.ts sourceFiles missing .tzlib');
  check(/tzlib|\[tT\]\[zZ\]\[lL\]\[iI\]\[bB\]/.test(coreTs.match(/export function projectFile[\s\S]*?\n\}/)?.[0] ?? ''), 'vsc/src/core.ts projectFile missing .tzlib');
  check(/tzlib|\[tT\]\[zZ\]\[lL\]\[iI\]\[bB\]/.test(coreTs.match(/export function notifiesServer[\s\S]*?\n\}/)?.[0] ?? ''), 'vsc/src/core.ts notifiesServer missing .tzlib');
  check(extensionTs.includes('{tz,tt,tc,toml,tzlib}'), 'vsc/src/extension.ts watcher missing .tzlib');
  check(testingTs.includes('{tz,tt,tc,toml,tzlib}'), 'vsc/src/testing.ts watcher missing .tzlib');

  // 7. Stdlib completions coverage
  const stdDir = path.join(root, 'std');
  const extracted = await extractStdlibCompletions(stdDir);
  const extractedKeys = new Set(extracted.map(item => `${item.module}.${item.name}`));
  const expectedKeys = await listExpectedStdlibCompletionKeys(stdDir);
  for (const key of expectedKeys) {
    check(extractedKeys.has(key), `extractStdlibCompletions missing public stdlib item '${key}'`);
  }

  // 8. Skill mirror parity across .claude/, .agents/, and .github/
  const mirrorFiles = ['SKILL.md', 'scripts/verify-release.mjs', 'scripts/verify-release.test.mjs'];
  for (const mirrorDir of ['.agents/skills/vscode-publish', '.github/skills/vscode-publish']) {
    let existsMirror = false;
    try {
      await readFile(path.join(root, mirrorDir, 'SKILL.md'));
      existsMirror = true;
    } catch {
      existsMirror = false;
    }
    if (!existsMirror) continue;
    for (const rel of mirrorFiles) {
      const canonical = await readFile(path.join(root, '.claude/skills/vscode-publish', rel));
      let copy;
      try {
        copy = await readFile(path.join(root, mirrorDir, rel));
      } catch {
        errors.push(`Skill mirror missing ${mirrorDir}/${rel}`);
        continue;
      }
      check(canonical.equals(copy), `Skill mirror drifted: ${mirrorDir}/${rel} differs from .claude/skills/vscode-publish/${rel}`);
    }
  }

  assert.equal(errors.length, 0, `Extension language-feature parity check failed (${errors.length} issue(s)):\n- ${errors.join('\n- ')}`);
  return {
    ok: true,
    reservedWords: rustKeywords.length,
    contextualKeywords: contextualKeywords.length,
    libraryModules: rustModules.length,
    attributes: attrs.length,
    simdTypes: simdTypes.length,
    numericSuffixes: numericSuffixes.length,
    dotMembers: dotMembers.length,
    unqualifiedBuiltins: unqualifiedBuiltins.length,
    manifestSections: rustSections.length,
    capabilities: rustCapabilities.length,
    stdlibCompletions: extracted.length,
  };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const [command, ...rest] = process.argv.slice(2);
    let result;
    const usage = 'Usage: verify-release.mjs next-version [--date YYYY-MM-DD] | set-version VERSION | check-version [VERSION] | check-parity | vsix VERSION HOST FILE | marketplace VERSION';
    if (command === 'next-version') {
      let dateArg;
      for (let i = 0; i < rest.length; i += 1) {
        if (rest[i] === '--date' && i + 1 < rest.length) {
          dateArg = rest[++i];
        } else {
          throw new Error(usage);
        }
      }
      const released = await collectReleasedVersions();
      result = resolveNextVersion(released, dateArg ?? new Date());
    } else if (command === 'set-version' && rest.length === 1) {
      result = await setReleaseVersion(rest[0]);
    } else if (command === 'check-version' && rest.length <= 1) {
      result = await checkReleaseVersion(rest[0]);
    } else if (command === 'check-parity' && rest.length === 0) {
      result = await checkExtensionParity();
    } else if (command === 'vsix' && rest.length === 3) {
      const [version, host, file] = rest;
      validateVersion(version);
      result = await verifyVsix(version, host, file);
    } else if (command === 'marketplace' && rest.length === 1) {
      const [version] = rest;
      validateVersion(version);
      const json = execFileSync(process.execPath, [require.resolve('@vscode/vsce/vsce'), 'show', 'tmidorikawa.tsuzuri', '--json'],
        { encoding: 'utf8', timeout: 120000, maxBuffer: 8 * 1024 * 1024 });
      const latestMetadata = await queryLatestMarketplace();
      result = verifyMarketplace(version, JSON.parse(json), latestMetadata);
    } else {
      throw new Error(usage);
    }
    console.log(JSON.stringify(result, null, 2));
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  }
}
