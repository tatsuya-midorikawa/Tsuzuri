// E2E for git and registry dependencies (E10): `tsuzuri fetch` downloads commits
// of local bare repositories through file:/// urls (no network), writes
// Tsuzuri.lock, and every later build reads only the lockfile and the package
// store. `tsuzuri publish` prints the index entries of a local registry index.
// E28: `tsuzuri build --emit tzlib` writes a library as one file, and an
// application that names the file builds as one that names the directory.
// E29: `tsuzuri publish --tzlib-url` prints the index entry of a `.tzlib`, and
// `fetch` takes one version of a package for the `.tzlib` files that require
// compatible versions of it.
// E30: libraries that require incompatible versions of a package build together,
// each with its own version.
// E31: a package with `[sources]` checks the directory of the target that `--target`
// names, and `fmt` and `audit` read the directories of every target.
// E32: `@cfg` chooses the declarations of a target in a file that every target reads.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, "target/release/tsuzuri"));
const directory = join(root, "target", "tmp", `packages-e2e-${process.pid}`);
const cache = join(directory, "cache");
const gitConfig = join(directory, "gitconfig");
const exe = process.platform === "win32" ? ".exe" : "";

function run(program, args, { input, env = {}, success = true } = {}) {
  const result = spawnSync(program, args, {
    input,
    env: { ...process.env, ...env },
    encoding: "utf8",
    timeout: 180_000,
    maxBuffer: 16 * 1024 * 1024,
  });
  if (result.error) throw result.error;
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}

const cli = (args, success = true) => run(compiler, args, { env: { TSUZURI_CACHE_DIR: cache }, success });

// Fixture git commands ignore the user's configuration and always name their repository.
function gitEnvironment() {
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.toUpperCase().startsWith("GIT_")));
  Object.assign(env, {
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: gitConfig,
    GIT_AUTHOR_NAME: "Tsuzuri Test",
    GIT_AUTHOR_EMAIL: "test@example.org",
    GIT_AUTHOR_DATE: "2026-01-01T00:00:00Z",
    GIT_COMMITTER_NAME: "Tsuzuri Test",
    GIT_COMMITTER_EMAIL: "test@example.org",
    GIT_COMMITTER_DATE: "2026-01-01T00:00:00Z",
  });
  return env;
}

function git(repository, args, input) {
  const result = spawnSync("git", ["-c", "init.defaultBranch=main", `--git-dir=${repository}`, ...args], { input, env: gitEnvironment() });
  if (result.error) throw result.error;
  assert.equal(result.status, 0, `git ${args.join(" ")}\n${result.stderr}`);
  return result.stdout.toString().trim();
}

// Commits files (one directory level) on top of main of a bare repository without a
// working tree; returns the commit id.
function commit(repository, files) {
  mkdirSync(repository, { recursive: true });
  git(repository, ["init", "--bare", "--quiet"]);
  const tree = (entries) => git(repository, ["mktree", "-z"], entries.join(""));
  const top = [];
  const directories = {};
  for (const [path, text] of Object.entries(files)) {
    const line = (name) => `100644 blob ${git(repository, ["hash-object", "-w", "--stdin"], text)}\t${name}\0`;
    const [head, ...rest] = path.split("/");
    if (rest.length === 0) top.push(line(head));
    else (directories[head] ??= []).push(line(rest.join("/")));
  }
  for (const [name, entries] of Object.entries(directories)) top.push(`040000 tree ${tree(entries)}\t${name}\0`);
  const parent = spawnSync("git", [`--git-dir=${repository}`, "rev-parse", "--verify", "--quiet", "refs/heads/main"], { env: gitEnvironment() });
  const rev = git(repository, ["commit-tree", tree(top), "-m", "fixture", ...(parent.status === 0 ? ["-p", parent.stdout.toString().trim()] : [])]);
  git(repository, ["update-ref", "refs/heads/main", rev]);
  return rev;
}

function writeFiles(root, files) {
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  }
}

const gitDependency = (name, url, rev) => `${name} = { git = "${url}", rev = "${rev}" }\n`;

rmSync(directory, { recursive: true, force: true });
mkdirSync(directory, { recursive: true });
writeFileSync(gitConfig, "");
try {
  const geometry = join(directory, "repos", "geometry-core.git");
  const geometryRev = commit(geometry, {
    "Tsuzuri.toml": '[package]\nname = "geometry-core"\nversion = "0.1.0"\n',
    "Point.tz": "def value :: i64\nfn value = Maybe.get (Maybe.Some 42)\n",
    "Main.tz": "def main :: i64\nfn main = 99\n",
  });
  const other = join(directory, "repos", "other.git");
  const otherRev = commit(other, {
    "Tsuzuri.toml": `[package]\nname = "other"\nversion = "0.1.0"\n[dependencies]\n${gitDependency("geometry-core", pathToFileURL(geometry).href, geometryRev)}`,
    "Library.tz": "def value :: i64\nfn value = GeometryCore::Main.main() - 99\n",
  });
  const app = join(directory, "app");
  mkdirSync(app);
  writeFileSync(join(app, "Tsuzuri.toml"), `[package]\nname = "app"\nversion = "0.1.0"\n[dependencies]\n${gitDependency("geometry-core", pathToFileURL(geometry).href, geometryRev)}${gitDependency("other", pathToFileURL(other).href, otherRev)}`);
  writeFileSync(join(app, "Main.tz"), "export def answer :: i64\nfn answer = GeometryCore::Point.value() + Other::Library.value()\n\nanswer()\n");
  // The value of Point.value() plus Library.value(), computed here independently.
  const expected = 42n + (99n - 99n);

  const fetched = cli(["fetch", app]);
  assert.equal(fetched.stdout + fetched.stderr, "");
  const lock = JSON.parse(readFileSync(join(app, "Tsuzuri.lock"), "utf8"));
  assert.equal(lock.format, 1);
  assert.deepEqual(lock.packages.map(entry => [entry.name, entry.git, entry.rev]), [
    ["geometry-core", pathToFileURL(geometry).href, geometryRev],
    ["other", pathToFileURL(other).href, otherRev],
  ]);

  const first = join(directory, "first.ll");
  const second = join(directory, "second.ll");
  cli(["build", app, "--emit", "llvm", "-o", first]);
  cli(["build", app, "--emit", "llvm", "--no-cache", "-o", second]);
  assert.deepEqual(readFileSync(first), readFileSync(second));
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(cli(["run", app, optimization]).stdout, `${expected}\n`);
    assert.equal(cli(["run", app, optimization, "--no-cache"]).stdout, `${expected}\n`);
    const native = join(directory, `app${optimization}${exe}`);
    cli(["build", app, optimization, "-o", native]);
    assert.equal(run(native, []).stdout, `${expected}\n`);
    const wasm = join(directory, `app${optimization}.wasm`);
    cli(["build", app, "--target", "wasm32", optimization, "-o", wasm]);
    const { module, instance } = await WebAssembly.instantiate(readFileSync(wasm));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    assert.equal(instance.exports.tz_answer(), expected);
  }

  rmSync(join(app, "Tsuzuri.lock"));
  const missing = cli(["build", app, "--emit", "llvm", "-o", first], false);
  assert.equal(missing.status, 1);
  assert.match(missing.stderr, /error\[E2007\]: Tsuzuri\.lock is missing; run tsuzuri fetch/);
  cli(["fetch", app]);
  assert.equal(cli(["run", app]).stdout, `${expected}\n`);

  // A registry: publish prints each version's index entry from a working copy that
  // matches its commit, the index repository lists the entries, and fetch selects
  // the minimal versions that satisfy every requirement.
  const index = join(directory, "repos", "index.git");
  const versions = {};
  const commitIndex = () => commit(index, Object.fromEntries(Object.entries(versions).map(([name, entries]) =>
    [`index/${name}.json`, `${JSON.stringify({ name, versions: entries }, null, 2)}\n`])));
  const registry = `\n[registry]\nindex = "${pathToFileURL(index).href}"\n`;
  function publish(name, version, files) {
    const repository = join(directory, "repos", `${name}.git`);
    const rev = commit(repository, files);
    const copy = join(directory, "copies", `${name}-${version}`);
    writeFiles(copy, files);
    // A package with registry dependencies fetches them before publish checks it.
    if (files["Tsuzuri.toml"].includes("[registry]")) cli(["fetch", copy]);
    const printed = cli(["publish", copy, "--git", pathToFileURL(repository).href, "--rev", rev]);
    const entry = JSON.parse(printed.stdout);
    assert.deepEqual([entry.version, entry.git, entry.rev], [version, pathToFileURL(repository).href, rev]);
    (versions[name] ??= []).push(entry);
  }
  const shapes = (version, unit) => ({
    "Tsuzuri.toml": `[package]\nname = "shapes"\nversion = "${version}"\n`,
    "Area.tz": `def unit :: i64\nfn unit = ${unit}\n`,
  });
  publish("shapes", "1.0.0", shapes("1.0.0", 7));
  publish("shapes", "1.1.0", shapes("1.1.0", 8));
  publish("shapes", "1.2.0", shapes("1.2.0", 9));
  commitIndex();
  publish("tiles", "1.0.0", {
    "Tsuzuri.toml": `[package]\nname = "tiles"\nversion = "1.0.0"\n[dependencies]\nshapes = { version = "1.1.0" }\n${registry}`,
    "Grid/Count.tz": "def count :: i64\nfn count = Shapes::Area.unit() * 3\n",
  });
  commitIndex();
  const store = join(directory, "registry-app");
  writeFiles(store, {
    "Tsuzuri.toml": `[package]\nname = "store"\nversion = "0.1.0"\n[dependencies]\nshapes = { version = "1.0.0" }\ntiles = { version = "1.0.0" }\n${registry}`,
    "Main.tz": "export def answer :: i64\nfn answer = Shapes::Area.unit() + Tiles::Grid::Count.count()\n\nanswer()\n",
  });
  cli(["fetch", store]);
  const registryLock = JSON.parse(readFileSync(join(store, "Tsuzuri.lock"), "utf8"));
  assert.equal(registryLock.format, 2);
  // shapes 1.0.0 (store) and 1.1.0 (tiles) select 1.1.0, not the newest 1.2.0.
  assert.deepEqual(registryLock.packages.map(entry => [entry.name, entry.version]), [["shapes", "1.1.0"], ["tiles", "1.0.0"]]);
  const registryExpected = 8n + 8n * 3n;
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(cli(["run", store, optimization]).stdout, `${registryExpected}\n`);
    const wasm = join(directory, `store${optimization}.wasm`);
    cli(["build", store, "--target", "wasm32", optimization, "-o", wasm]);
    const { module, instance } = await WebAssembly.instantiate(readFileSync(wasm));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    assert.equal(instance.exports.tz_answer(), registryExpected);
  }
  console.log("Packages: git and registry dependencies through file:/// repositories, publish, minimal version selection, Tsuzuri.lock, offline native/WASM O0/O3 builds, deterministic IR");

  // E28: a library as one `.tzlib` file. An application that names the file builds to the same
  // IR, and gives the same result, as one that names the package directory: generics, a type
  // class (.tt), a builder (.tc), a `const def`, and [capabilities] included.
  const library = join(directory, "tzlib", "geometry");
  writeFiles(library, {
    "Tsuzuri.toml": '[package]\nname = "geometry-core"\nversion = "0.2.0"\n',
    "Traits.tt": "class Sized<'a> {\n    def size :: ref 'a -> i64\n}\n",
    "Choice.tc": "record Result { valid: bool, value: i64 }\n\ndef Return :: own i64 -> Result\nfn Return value = Result { valid: true, value: value }\n\ndef Bind :: own Result -> own (i64 -> Result) -> Result\nfn Bind result next =\n    if result.valid { next result.value } else { result }\n",
    "Shapes/Area.tz": "record Point { x: i64, y: i64 }\n\ninstance Traits.Sized<Point> {\n    fn size point = point.x + point.y\n}\n\ndef twice :: own 'a -> 'a\nfn twice value = value + value\n\nconst def scale :: i64 -> i64\nfn scale value = value * 3\n\nconst Scaled: i64 = scale(7)\n\ndef half :: own i64 -> Choice.Result\nfn half value = Choice {\n    let! checked = Choice.Result { valid: value % 2 == 0, value: value }\n    return checked / 2\n}\n\ndef say :: own string -> IO<unit> = \\text -> IO.puts text\n",
  });
  const tzlibMain = "export def answer :: i64\nfn answer = {\n    let point = GeometryCore::Shapes::Area.Point { x: 3, y: 4 };\n    GeometryCore::Traits.Sized.size (ref point)\n        + GeometryCore::Shapes::Area.twice 10\n        + GeometryCore::Shapes::Area.Scaled\n        + (GeometryCore::Shapes::Area.half 8).value\n}\n\nanswer()\n";
  // 3 + 4 (the instance), 10 + 10 (the generic function), 7 * 3 (the constant), 8 / 2 (the builder).
  const tzlibExpected = (3n + 4n) + (10n + 10n) + 7n * 3n + 8n / 2n;
  const tzlibManifest = (path) => `[package]\nname = "app"\nversion = "0.1.0"\n\n[dependencies]\ngeometry-core = { path = "${path}", capabilities = ["stdio"] }\n\n[capabilities]\nallow = ["stdio"]\n`;
  const apps = { directory: join(directory, "tzlib", "from-directory", "app"), tzlib: join(directory, "tzlib", "from-tzlib", "app") };
  writeFiles(apps.directory, { "Tsuzuri.toml": tzlibManifest("../../geometry"), "Main.tz": tzlibMain });
  writeFiles(apps.tzlib, { "Tsuzuri.toml": tzlibManifest("vendor/geometry-core-0.2.0.tzlib"), "Main.tz": tzlibMain });
  const archive = join(apps.tzlib, "vendor", "geometry-core-0.2.0.tzlib");
  mkdirSync(dirname(archive), { recursive: true });
  cli(["build", library, "--emit", "tzlib", "-o", archive]);
  // The same bytes again, also from CRLF sources.
  const crlf = join(directory, "tzlib", "crlf");
  for (const name of ["Tsuzuri.toml", "Traits.tt", "Choice.tc", "Shapes/Area.tz"]) {
    writeFiles(crlf, { [name]: readFileSync(join(library, name), "utf8").replaceAll("\n", "\r\n") });
  }
  cli(["build", crlf, "--emit", "tzlib"]);
  assert.deepEqual(readFileSync(join(crlf, "geometry-core.tzlib")), readFileSync(archive));
  assert.equal(readFileSync(archive).subarray(0, 8).toString("latin1"), "TZLIB\0\0\x01");
  for (const optimization of ["-O0", "-O3"]) {
    for (const target of ["native", "wasm32"]) {
      const ir = Object.fromEntries(Object.entries(apps).map(([kind, app]) => {
        const output = join(directory, `tzlib-${kind}${optimization}-${target}.ll`);
        cli(["build", app, "--emit", "llvm", "--target", target, optimization, "-o", output]);
        return [kind, readFileSync(output)];
      }));
      assert.deepEqual(ir.tzlib, ir.directory, `IR ${target} ${optimization}`);
    }
    for (const [kind, app] of Object.entries(apps)) {
      assert.equal(cli(["run", app, optimization]).stdout, `${tzlibExpected}\n`, `${kind} ${optimization}`);
      const wasm = join(directory, `tzlib-${kind}${optimization}.wasm`);
      cli(["build", app, "--target", "wasm32", optimization, "-o", wasm]);
      const { module, instance } = await WebAssembly.instantiate(readFileSync(wasm));
      assert.deepEqual(WebAssembly.Module.imports(module), []);
      assert.equal(instance.exports.tz_answer(), tzlibExpected, `${kind} ${optimization} wasm32`);
    }
    // Without a cache root the `.tzlib` is read in memory.
    const direct = run(compiler, ["run", apps.tzlib, optimization], { env: { TSUZURI_CACHE_DIR: "" } });
    assert.equal(direct.stdout, `${tzlibExpected}\n`);
    assert.equal(cli(["run", apps.tzlib, optimization, "--no-cache"]).stdout, `${tzlibExpected}\n`);
  }
  // A changed file is refused where the application names it.
  const damaged = readFileSync(archive);
  damaged[damaged.length - 1] ^= 1;
  writeFileSync(archive, damaged);
  const refused = cli(["build", apps.tzlib, "--emit", "llvm", "-o", first], false);
  assert.equal(refused.status, 1);
  assert.match(refused.stderr, /Tsuzuri\.toml:6:1: error\[E2007\]: the \.tzlib does not match its archive SHA-256/);
  console.log("Packages: .tzlib files with the bytes of every host, and the IR and results of their package directories (native/WASM O0/O3, with and without the package store)");

  // E29: libraries that a registry lists as `.tzlib` files, next to the git packages above. Two
  // of them require compatible versions of `common`, and the application builds with the one
  // version that minimal version selection takes, from the lockfile and the store alone.
  const dist = join(directory, "dist");
  mkdirSync(dist);
  function publishTzlib(name, version, files) {
    const source = join(directory, "tzlib-packages", `${name}-${version}`);
    writeFiles(source, files);
    // A package with registry dependencies fetches them before it is checked.
    if (files["Tsuzuri.toml"].includes("[registry]")) cli(["fetch", source]);
    const file = join(dist, `${name}-${version}.tzlib`);
    cli(["build", source, "--emit", "tzlib", "-o", file]);
    const url = pathToFileURL(file).href;
    const entry = JSON.parse(cli(["publish", source, "--tzlib-url", url, "--tzlib", file]).stdout);
    assert.deepEqual(Object.keys(entry), ["version", "tzlib", "sha256", "dependencies"]);
    assert.deepEqual([entry.version, entry.tzlib], [version, url]);
    (versions[name] ??= []).push(entry);
    return url;
  }
  const common = (version, unit) => ({
    "Tsuzuri.toml": `[package]\nname = "common"\nversion = "${version}"\n`,
    "Unit.tz": `def unit :: i64\nfn unit = ${unit}\n`,
  });
  publishTzlib("common", "1.1.0", common("1.1.0", 11));
  const commonUrl = publishTzlib("common", "1.3.0", common("1.3.0", 13));
  publishTzlib("common", "1.4.0", common("1.4.0", 14));
  commitIndex();
  const scaled = (name, requirement, factor) => ({
    "Tsuzuri.toml": `[package]\nname = "${name}"\nversion = "1.0.0"\n[dependencies]\ncommon = { version = "${requirement}" }\n${registry}`,
    "Scaled.tz": `def scaled :: i64\nfn scaled = Common::Unit.unit() * ${factor}\n`,
  });
  const libAUrl = publishTzlib("lib-a", "1.0.0", scaled("lib-a", "1.1.0", 2));
  const libBUrl = publishTzlib("lib-b", "1.0.0", scaled("lib-b", "1.3.0", 3));
  commitIndex();
  const diamond = join(directory, "diamond-app");
  writeFiles(diamond, {
    "Tsuzuri.toml": `[package]\nname = "diamond"\nversion = "0.1.0"\n[dependencies]\nlib-a = { version = "1.0.0" }\nlib-b = { version = "1.0.0" }\n${registry}`,
    "Main.tz": "export def answer :: i64\nfn answer = LibA::Scaled.scaled() + LibB::Scaled.scaled()\n\nanswer()\n",
  });
  cli(["fetch", diamond]);
  const diamondLock = JSON.parse(readFileSync(join(diamond, "Tsuzuri.lock"), "utf8"));
  assert.equal(diamondLock.format, 3);
  // common 1.1.0 (lib-a) and 1.3.0 (lib-b) select 1.3.0, not the newest 1.4.0.
  assert.deepEqual(diamondLock.packages.map(entry => [entry.name, entry.version, entry.tzlib]), [
    ["common", "1.3.0", commonUrl],
    ["lib-a", "1.0.0", libAUrl],
    ["lib-b", "1.0.0", libBUrl],
  ]);
  // The files are not read again: the unpacked packages are in the store.
  rmSync(dist, { recursive: true });
  const diamondExpected = 13n * 2n + 13n * 3n;
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(cli(["run", diamond, optimization]).stdout, `${diamondExpected}\n`);
    const wasm = join(directory, `diamond${optimization}.wasm`);
    cli(["build", diamond, "--target", "wasm32", optimization, "-o", wasm]);
    const { module, instance } = await WebAssembly.instantiate(readFileSync(wasm));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    assert.equal(instance.exports.tz_answer(), diamondExpected);
  }
  console.log("Packages: .tzlib files as registry versions through file:/// urls, publish --tzlib-url, one version for compatible requirements, Tsuzuri.lock format 3, offline native/WASM O0/O3 builds");

  // E30: two libraries that require incompatible versions of one package. Each version is a
  // package of the build with its own types, instances and symbols: both declare a record
  // `Token`, its `Display` instance and an exported `helper`, with different meanings.
  mkdirSync(dist);
  const kit = (version, field, type, increment) => ({
    "Tsuzuri.toml": `[package]\nname = "token-kit"\nversion = "${version}"\n`,
    "Kit.tz": `record Token { ${field}: ${type} }\n\ninstance Display<Token> {\n    fn display token = $"${field}:{token.${field}}"\n}\n\nexport def helper :: i64 -> i64\nfn helper value = value + ${increment}\n\ndef make :: own ${type} -> Token\nfn make value = Token { ${field}: value }\n`,
  });
  const kitOneUrl = publishTzlib("token-kit", "1.2.0", kit("1.2.0", "v1", "i64", 1));
  const kitTwoUrl = publishTzlib("token-kit", "2.0.0", kit("2.0.0", "v2", "string", 2));
  commitIndex();
  const above = (name, requirement, argument, extra) => ({
    "Tsuzuri.toml": `[package]\nname = "${name}"\nversion = "1.0.0"\n[dependencies]\ntoken-kit = { version = "${requirement}" }\n${registry}`,
    "Api.tz": `def token :: unit -> TokenKit::Kit.Token\nfn token _unit = TokenKit::Kit.make (${argument})\n\ndef show :: ref TokenKit::Kit.Token -> string\nfn show token = Display.display token\n${extra}`,
  });
  const kitAUrl = publishTzlib("kit-a", "1.0.0", above("kit-a", "1.2.0", "TokenKit::Kit.helper 10", ""));
  const kitBUrl = publishTzlib("kit-b", "1.0.0", above("kit-b", "2.0.0", '"two"', "\ndef bump :: i64 -> i64\nfn bump value = TokenKit::Kit.helper value\n"));
  commitIndex();
  const series = join(directory, "series-app");
  writeFiles(series, {
    "Tsuzuri.toml": `[package]\nname = "series"\nversion = "0.1.0"\n[dependencies]\nkit-a = { version = "1.0.0" }\nkit-b = { version = "1.0.0" }\n${registry}`,
    "Main.tz": 'export def answer :: i64\nfn answer = {\n    let a = KitA::Api.token ();\n    let b = KitB::Api.token ();\n    let first = KitA::Api.show (ref a);\n    let second = KitB::Api.show (ref b);\n    if first == "v1:11" && second == "v2:two" { KitB::Api.bump 40 } else { 1 }\n}\n\nanswer()\n',
  });
  cli(["fetch", series]);
  const seriesLock = JSON.parse(readFileSync(join(series, "Tsuzuri.lock"), "utf8"));
  assert.equal(seriesLock.format, 3);
  // Both versions of token-kit are locked, in version order.
  assert.deepEqual(seriesLock.packages.map(entry => [entry.name, entry.version, entry.tzlib]), [
    ["kit-a", "1.0.0", kitAUrl],
    ["kit-b", "1.0.0", kitBUrl],
    ["token-kit", "1.2.0", kitOneUrl],
    ["token-kit", "2.0.0", kitTwoUrl],
  ]);
  rmSync(dist, { recursive: true });
  // 40 + 2: `helper` of 2.0.0, after each library showed its token with its own instance.
  const seriesExpected = 42n;
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(cli(["run", series, optimization]).stdout, `${seriesExpected}\n`);
    const wasm = join(directory, `series${optimization}.wasm`);
    cli(["build", series, "--target", "wasm32", optimization, "-o", wasm]);
    const { module, instance } = await WebAssembly.instantiate(readFileSync(wasm));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    assert.equal(instance.exports.tz_answer(), seriesExpected);
    // The `export def helper` of the two dependencies are functions of their packages, not exports.
    assert.ok(!WebAssembly.Module.exports(module).some(entry => entry.name === "tz_helper"));
  }
  console.log("Packages: incompatible versions of one package side by side (registry .tzlib files, Tsuzuri.lock format 3 with both versions, native/WASM O0/O3, no host export of a dependency)");

  // E33: two versions of a package with distinct manifest namespaces whose sources both declare
  // `namespace Acme::Common` are separated by instance segment on native and WASM O0/O3.
  const srcNsRoot = join(directory, "source-ns");
  writeFiles(srcNsRoot, {
    "c1/Tsuzuri.toml": '[package]\nname = "common"\nversion = "1.2.0"\nnamespace = "CommonV1"\n',
    "c1/Value.tz": "namespace Acme::Common\n\nrecord Token { v1: i64 }\n\ndef value :: unit -> i64\nfn value _u = 10\n",
    "c2/Tsuzuri.toml": '[package]\nname = "common"\nversion = "2.0.0"\nnamespace = "CommonV2"\n',
    "c2/Value.tz": "namespace Acme::Common\n\nrecord Token { v2: i64 }\n\ndef value :: unit -> i64\nfn value _u = 32\n",
    "liba/Tsuzuri.toml": '[package]\nname = "liba"\nversion = "1.0.0"\nnamespace = "LibA"\n[dependencies]\ncommon = { path = "../c1" }\n',
    "liba/Api.tz": "def get :: unit -> i64\nfn get _u = Acme::Common::Value.value ()\n",
    "libb/Tsuzuri.toml": '[package]\nname = "libb"\nversion = "1.0.0"\nnamespace = "LibB"\n[dependencies]\ncommon = { path = "../c2" }\n',
    "libb/Api.tz": "def get :: unit -> i64\nfn get _u = Acme::Common::Value.value ()\n",
    "app/Tsuzuri.toml": '[package]\nname = "src-ns-app"\nversion = "0.1.0"\n[dependencies]\nliba = { path = "../liba" }\nlibb = { path = "../libb" }\n',
    "app/Main.tz": "export def answer :: i64\nfn answer = LibA::Api.get () + LibB::Api.get ()\n\nanswer()\n",
  });
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(cli(["run", join(srcNsRoot, "app"), optimization]).stdout, "42\n");
    const wasm = join(directory, `source-ns${optimization}.wasm`);
    cli(["build", join(srcNsRoot, "app"), "--target", "wasm32", optimization, "-o", wasm]);
    const { module, instance } = await WebAssembly.instantiate(readFileSync(wasm));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    assert.equal(instance.exports.tz_answer(), 42n);
  }
  console.log("Packages: E33 colliding source namespace declarations isolated across manifest namespaces (native/WASM O0/O3)");

  // E31: one package with a directory for each operating system, which declare the same module
  // `Multi::Platform::Backend`, and folders that are no part of it. A check takes the directory
  // of the target that `--target` names; `fmt` and `audit` take those of every target.
  const multi = join(directory, "multi-os");
  const backend = (code) => `namespace Multi::Platform\n\ndef code :: i64\nfn code = ${code}\n`;
  writeFiles(multi, {
    "Tsuzuri.toml": '[package]\nname = "multi"\nversion = "0.1.0"\n\n[sources]\ncommon = ["*"]\nexcludes = ["docs", "examples"]\nmacos = ["MacOS"]\nwindows = ["Windows"]\nlinux = ["Linux"]\n',
    "Main.tz": "export def answer :: i64\nfn answer = Multi::Platform::Backend.code() * 2\n\nanswer()\n",
    "MacOS/Backend.tz": backend(1),
    "Windows/Backend.tz": backend(2),
    "Linux/Backend.tz": backend(3),
    // Neither parses, and the second would be another entry of the program.
    "docs/Broken.tz": "this is no source (((\n",
    "examples/Main.tz": "def main :: unit -> i32 = \\() -> missing\n",
  });
  const targets = ["aarch64-apple-darwin", "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"];
  const checked = {};
  for (let round = 0; round < 2; round++) {
    for (const target of targets) {
      const result = cli(["check", multi, "--target", target]);
      // The same target gives the same output, whatever was checked in between.
      checked[target] ??= result.stderr;
      assert.equal(result.stderr, checked[target], target);
    }
    // WebAssembly has none of the three directories, so the module is not there.
    const wasm = cli(["check", multi, "--target", "wasm32"], false);
    assert.equal(wasm.status, 1, wasm.stderr);
    assert.match(wasm.stderr, /error\[E10\d\d\]/);
    assert.ok(wasm.stderr.includes("Main.tz"), wasm.stderr);
  }
  // Without --target the directory is that of this machine.
  const hostCode = { darwin: 1n, win32: 2n, linux: 3n }[process.platform];
  assert.ok(hostCode, `no expectation for ${process.platform}`);
  for (const optimization of ["-O0", "-O3"]) assert.equal(cli(["run", multi, optimization]).stdout, `${hostCode * 2n}\n`);
  cli(["check", multi]);
  cli(["fmt", "--check", multi]);
  const audited = cli(["audit", multi, "--json", "--deny-warnings"]);
  assert.ok(!audited.stdout.includes('"type":"extern"'), audited.stdout);

  // A file that is not formatted, in the directories of two operating systems: at least one of
  // them is not the directory of this machine, and `fmt` reports both. The one in `docs` is not
  // a file of the package.
  const raw = "def  raw ::   i64\nfn raw   =  1\n";
  writeFiles(multi, { "MacOS/Raw.tz": raw, "Windows/Raw.tz": raw, "docs/Raw.tz": raw });
  const unformatted = cli(["fmt", "--check", multi], false);
  assert.equal(unformatted.status, 1, unformatted.stderr);
  for (const os of ["MacOS", "Windows"]) assert.ok(unformatted.stderr.includes(`${join(os, "Raw.tz")}: not formatted`), unformatted.stderr);
  assert.ok(!unformatted.stderr.includes("docs"), unformatted.stderr);
  cli(["fmt", multi]);
  cli(["fmt", "--check", multi]);
  for (const os of ["MacOS", "Windows"]) assert.equal(readFileSync(join(multi, os, "Raw.tz"), "utf8"), "def raw :: i64\nfn raw = 1\n");
  assert.equal(readFileSync(join(multi, "docs", "Raw.tz"), "utf8"), raw);
  // A path dependency (direct or transitive) in a directory of the package is a package of its
  // own, with its own `[sources]`: neither `fmt` nor `check` takes its files for those of
  // `multi` (GA38). A non-dependency subdirectory with a `Tsuzuri.toml` stays part of `multi`.
  const multiManifest = readFileSync(join(multi, "Tsuzuri.toml"), "utf8");
  writeFiles(multi, {
    "Tsuzuri.toml": `${multiManifest}\n[dependencies]\ndep = { path = "vendor/dep" }\n`,
    "vendor/dep/Tsuzuri.toml": '[package]\nname = "dep"\nversion = "0.1.0"\n\n[dependencies]\ndep2 = { path = "../dep2" }\n\n[sources]\nexcludes = ["docs"]\n',
    "vendor/dep/Raw.tz": raw,
    "vendor/dep/docs/Broken.tz": "this is no source (((\n",
    "vendor/dep2/Tsuzuri.toml": '[package]\nname = "dep2"\nversion = "0.1.0"\n',
    "vendor/dep2/Raw.tz": raw,
  });
  cli(["fmt", "--check", multi]);
  cli(["fmt", multi]);
  assert.equal(readFileSync(join(multi, "vendor", "dep", "Raw.tz"), "utf8"), raw);
  assert.equal(readFileSync(join(multi, "vendor", "dep2", "Raw.tz"), "utf8"), raw);
  for (const target of targets) cli(["check", multi, "--target", target]);
  writeFiles(multi, {
    "helper/Tsuzuri.toml": '[package]\nname = "helper"\nversion = "0.1.0"\n',
    "helper/Helper.tz": raw,
  });
  const helperCheck = cli(["fmt", "--check", multi], false);
  assert.equal(helperCheck.status, 1, helperCheck.stderr);
  assert.ok(helperCheck.stderr.includes(join("helper", "Helper.tz")), helperCheck.stderr);
  assert.ok(!helperCheck.stderr.includes(join("vendor", "dep2", "Raw.tz")), helperCheck.stderr);
  cli(["fmt", multi]);
  assert.equal(readFileSync(join(multi, "helper", "Helper.tz"), "utf8"), "def raw :: i64\nfn raw = 1\n");
  assert.equal(readFileSync(join(multi, "vendor", "dep2", "Raw.tz"), "utf8"), raw);
  rmSync(join(multi, "helper"), { recursive: true, force: true });
  rmSync(join(multi, "vendor"), { recursive: true, force: true });
  writeFiles(multi, { "Tsuzuri.toml": multiManifest });

  // An extern function without @trusted in the directory of another target than the audited
  // one: nothing tells whether it is used, so `audit` reports it. Those of `docs` are not read.
  const ffi = (symbol, mark = "") => `namespace Multi::Platform\n\n${mark}extern "${symbol}" def process_id :: unit -> i32\n`;
  writeFiles(multi, {
    "MacOS/Ffi.tz": ffi("getpid"),
    "Windows/Ffi.tz": ffi("GetCurrentProcessId"),
    "docs/Ffi.tz": 'extern "system" def run :: i32 -> i32\n',
  });
  for (const [target, other, own] of [["aarch64-apple-darwin", "Windows", "MacOS"], ["x86_64-pc-windows-msvc", "MacOS", "Windows"]]) {
    cli(["check", multi, "--target", target]);
    cli(["audit", multi, "--target", target]);
    const denied = cli(["audit", multi, "--target", target, "--json", "--deny-warnings"], false);
    assert.equal(denied.status, 1, denied.stderr);
    const rows = denied.stdout.trim().split("\n").map(line => JSON.parse(line)).filter(row => row.type === "extern");
    assert.deepEqual(rows.map(row => [row.path, row.name, row.trusted, row.inactive ?? false]), [
      [`${own}/Ffi.tz`, "process_id", false, false],
      [`${other}/Ffi.tz`, "process_id", false, true],
    ]);
    const warnings = denied.stderr.trim().split("\n").map(line => JSON.parse(line));
    assert.deepEqual(warnings.map(warning => [warning.code, warning.kind]), [["W1010", "untrusted_extern"]]);
    assert.ok(warnings[0].path.endsWith(join(other, "Ffi.tz")), warnings[0].path);
    assert.equal(warnings[0].message, "extern function 'process_id' is in a source for another target and not marked '@trusted'; review its contract and add '@trusted' above its declaration");
  }
  writeFiles(multi, { "MacOS/Ffi.tz": ffi("getpid", "@trusted\n"), "Windows/Ffi.tz": ffi("GetCurrentProcessId", "@trusted\n") });
  for (const target of targets) cli(["audit", multi, "--target", target, "--deny-warnings"]);
  // Under a policy that allows no ffi, the declaration for another target is a use that the policy
  // denies: `audit` reports E1036 there. `check` sees no use, as nothing that it checks calls one.
  // (`stdio` prints the result of the top-level code.)
  const manifest = readFileSync(join(multi, "Tsuzuri.toml"), "utf8");
  writeFiles(multi, { "Tsuzuri.toml": `${manifest}\n[capabilities]\nallow = ["stdio"]\n` });
  for (const [target, other] of [["aarch64-apple-darwin", "Windows"], ["x86_64-pc-windows-msvc", "MacOS"]]) {
    cli(["check", multi, "--target", target]);
    const denied = cli(["audit", multi, "--target", target, "--json"], false);
    assert.equal(denied.status, 1, denied.stderr);
    const errors = denied.stderr.trim().split("\n").map(line => JSON.parse(line));
    assert.deepEqual(errors.map(error => [error.code, error.kind]), [["E1036", "capability_denied"]], denied.stderr);
    assert.ok(errors[0].path.endsWith(join(other, "Ffi.tz")), errors[0].path);
    assert.match(errors[0].message, /may not use capability 'ffi' \('process_id'\)/);
  }
  writeFiles(multi, { "Tsuzuri.toml": manifest });
  // A source for another target that does not parse stops `audit`, which reads its declarations,
  // and not `check`, which does not read it.
  writeFiles(multi, { "Windows/Broken.tz": "def broken :: (((\n" });
  cli(["check", multi, "--target", "aarch64-apple-darwin"]);
  const broken = cli(["audit", multi, "--target", "aarch64-apple-darwin", "--json"], false);
  assert.equal(broken.status, 1, broken.stderr);
  const syntax = broken.stderr.trim().split("\n").map(line => JSON.parse(line));
  assert.deepEqual(syntax.map(error => error.code), ["E0002"], broken.stderr);
  assert.ok(syntax[0].path.endsWith(join("Windows", "Broken.tz")), syntax[0].path);
  rmSync(join(multi, "Windows", "Broken.tz"));
  cli(["fmt", "--check", multi]);
  for (const target of targets) assert.equal(cli(["check", multi, "--target", target]).stderr, checked[target], target);
  console.log("Packages: [sources] with a directory for each operating system and excluded folders, check and audit --target for other operating systems, fmt and audit over the sources of every target (W1010, E1036 and syntax errors of the sources of other targets)");

  // E32: a library whose root file chooses the backend directory of its target with `@cfg`, and
  // an application that depends on the library's `.tzlib`. Each target checks, runs and emits the
  // declarations of its own; `fmt` formats every branch and `audit` reports the extern declaration
  // of the branch of another target.
  const gui = join(directory, "cfg-gui");
  const window = [
    '@cfg(os = "macos")',
    "def backend :: unit -> i64 = \\() -> Gui::Mac::Backend.code ()",
    "",
    '@cfg(os = "windows")',
    "def backend :: unit -> i64 = \\() -> Gui::Win::Backend.code ()",
    "",
    '@cfg(not(any(os = "macos", os = "windows")))',
    "def backend :: unit -> i64 = \\() -> 3",
    "",
    '@cfg(os = "windows")',
    'extern "GetCurrentProcessId" def process_id :: unit -> i32u',
    "",
    '@cfg(os = "windows")',
    "def checked :: unit -> i64 = \\() -> (process_id ()) as i64 * 0",
    "",
    '@cfg(not(os = "windows"))',
    "def checked :: unit -> i64 = \\() -> 0",
    "",
    "def answer :: unit -> i64 = \\() -> backend () * 2 + checked ()",
    "",
  ].join("\n");
  const guiManifest = '[package]\nname = "gui"\nversion = "0.1.0"\n\n[sources]\nmacos = ["MacOS"]\nwindows = ["Windows"]\n';
  writeFiles(gui, {
    "Tsuzuri.toml": guiManifest,
    "Window.tz": window,
    "MacOS/Backend.tz": "namespace Gui::Mac\n\ndef code :: unit -> i64 = \\() -> 1\n",
    "Windows/Backend.tz": "namespace Gui::Win\n\ndef code :: unit -> i64 = \\() -> 2\n",
  });
  const guiApp = join(directory, "cfg-app");
  const guiArchive = join(guiApp, "vendor", "gui-0.1.0.tzlib");
  mkdirSync(dirname(guiArchive), { recursive: true });
  cli(["build", gui, "--emit", "tzlib", "-o", guiArchive]);
  // The archive holds the root file as it is written, with every branch.
  assert.ok(readFileSync(guiArchive).includes(Buffer.from(window)), "the .tzlib keeps Window.tz");
  writeFiles(guiApp, {
    "Tsuzuri.toml": '[package]\nname = "cfgapp"\nversion = "0.1.0"\n\n[dependencies]\ngui = { path = "vendor/gui-0.1.0.tzlib" }\n',
    "Main.tz": "export def answer :: i64 = Gui::Window.answer ()\n\nanswer()\n",
  });
  for (let round = 0; round < 2; round++) {
    for (const target of ["aarch64-apple-darwin", "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "wasm32"]) {
      cli(["check", guiApp, "--target", target]);
    }
  }
  // The backend of macOS, Windows, and the third branch (2, 4 and 6 after `* 2`).
  const guiHost = { darwin: 2n, win32: 4n, linux: 6n }[process.platform];
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(cli(["run", guiApp, optimization]).stdout, `${guiHost}\n`);
    const wasm = join(directory, `cfg-app${optimization}.wasm`);
    cli(["build", guiApp, "--target", "wasm32", optimization, "-o", wasm]);
    const { module, instance } = await WebAssembly.instantiate(readFileSync(wasm));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    assert.equal(instance.exports.tz_answer(), 6n);
  }
  for (const [target, windows] of [["x86_64-pc-windows-msvc", true], ["aarch64-apple-darwin", false]]) {
    const output = join(directory, `cfg-app-${target}.ll`);
    cli(["build", guiApp, "--emit", "llvm", "--target", target, "-o", output]);
    assert.equal(readFileSync(output, "utf8").includes("GetCurrentProcessId"), windows, target);
  }
  // `fmt` formats a branch that no target of this machine reads.
  cli(["fmt", "--check", gui]);
  writeFiles(gui, { "Window.tz": window.replace('@cfg(os = "windows")\nextern', '@cfg( os="windows" )\nextern') });
  const unformattedGui = cli(["fmt", "--check", gui], false);
  assert.equal(unformattedGui.status, 1, unformattedGui.stderr);
  assert.ok(unformattedGui.stderr.includes("Window.tz: not formatted"), unformattedGui.stderr);
  cli(["fmt", gui]);
  assert.equal(readFileSync(join(gui, "Window.tz"), "utf8"), window);
  // `audit` of the library's `.tzlib`: for macOS the extern declaration of the Windows branch is
  // one of another target, and for Windows the analysis sees its use.
  const guiAudited = join(directory, "cfg-gui.tzlib");
  const auditGui = (target, ...options) => {
    cli(["build", gui, "--emit", "tzlib", "-o", guiAudited]);
    return cli(["audit", guiAudited, "--target", target, "--json", ...options], false);
  };
  const guiAudit = auditGui("aarch64-apple-darwin", "--deny-warnings");
  assert.equal(guiAudit.status, 1, guiAudit.stderr);
  const guiRows = guiAudit.stdout.trim().split("\n").map(line => JSON.parse(line)).filter(row => row.type === "extern");
  assert.deepEqual(guiRows.map(row => [row.path, row.name, row.trusted, row.inactive ?? false]), [["Window.tz", "process_id", false, true]]);
  const guiWarnings = guiAudit.stderr.trim().split("\n").map(line => JSON.parse(line));
  assert.deepEqual(guiWarnings.map(warning => [warning.code, warning.kind]), [["W1010", "untrusted_extern"]]);
  const windowsAudit = auditGui("x86_64-pc-windows-msvc", "--deny-warnings");
  assert.equal(windowsAudit.status, 1, windowsAudit.stderr);
  assert.match(windowsAudit.stderr, /'process_id' is used but not marked '@trusted'/);
  writeFiles(gui, { "Window.tz": window.replace('@cfg(os = "windows")\nextern', '@cfg(os = "windows")\n@trusted\nextern') });
  for (const target of ["aarch64-apple-darwin", "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"]) {
    const reviewed = auditGui(target, "--deny-warnings");
    assert.equal(reviewed.status, 0, `${target}\n${reviewed.stderr}`);
  }
  // A policy that allows no ffi denies the declaration of the Windows branch for macOS too.
  writeFiles(gui, { "Tsuzuri.toml": `${guiManifest}\n[capabilities]\nallow = []\n` });
  const guiDenied = auditGui("aarch64-apple-darwin");
  assert.equal(guiDenied.status, 1, guiDenied.stderr);
  const guiErrors = guiDenied.stderr.trim().split("\n").map(line => JSON.parse(line));
  assert.deepEqual(guiErrors.map(error => [error.code, error.kind]), [["E1036", "capability_denied"]], guiDenied.stderr);
  assert.ok(guiErrors[0].path.endsWith("Window.tz"), guiErrors[0].path);
  console.log("Packages: @cfg in a library with [sources] and in its .tzlib, check --target for every operating system, native/WASM O0/O3, fmt and audit over every branch (W1010, E1036)");
} finally {
  rmSync(directory, { recursive: true, force: true });
}
