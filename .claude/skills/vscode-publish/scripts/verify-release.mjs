import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { readFile, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertCompilerVersion } from '../../../../scripts/toolchain/bundle.mjs';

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

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const [command, ...rest] = process.argv.slice(2);
    let result;
    const usage = 'Usage: verify-release.mjs next-version [--date YYYY-MM-DD] | set-version VERSION | check-version [VERSION] | vsix VERSION HOST FILE | marketplace VERSION';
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
