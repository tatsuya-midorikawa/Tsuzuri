// `tsuzuri serve` end to end: a command that a server runs prints what the same command alone
// prints (exit code, standard output, standard error, artifacts), whatever the state of the sources;
// a server refuses what it must not run, and a client that is refused, or that finds anything else
// than a server, runs the command itself without a word.
// usage: node tests/server.mjs [target/release/tsuzuri]
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, closeSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, realpathSync as nodeRealpathSync, renameSync, rmSync, statSync, symlinkSync, unlinkSync, utimesSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const realpathSync = nodeRealpathSync.native;

const windows = process.platform === "win32";
const exeExt = windows ? ".exe" : "";
const compiler = resolve(process.argv[2] ?? `target/release/tsuzuri${exeExt}`);
// A short name: a socket path has at most 103 bytes on macOS.
const root = realpathSync(mkdtempSync(join(tmpdir(), "tzs-")));
const srv = join(root, "s");
const env = { ...process.env, TSUZURI_CACHE_DIR: join(root, "c"), TSUZURI_SERVER_DIR: srv, TSUZURI_THREADS: "2" };
if (windows && env.Path && !env.PATH) { env.PATH = env.Path; delete env.Path; }
delete env.TSUZURI_TIME_PASSES;
const servers = new Set();
// The logs of every server that this test started, for the message of a failure.
const logs = [];
// A modification time that two writes can both be set to: the length and the time then stay the same.
const fixed = new Date(1_700_000_000_000);

const pause = (milliseconds) => new Promise((done) => setTimeout(done, milliseconds));

function run(args, options = {}) {
  const result = spawnSync(options.program ?? compiler, args, { cwd: options.cwd ?? root, env: { ...env, ...options.env }, encoding: "utf8", timeout: 180_000, maxBuffer: 64 << 20 });
  assert.ifError(result.error);
  return { status: result.status, stdout: result.stdout, stderr: result.stderr };
}

function runAsync(args, options = {}) {
  return new Promise((done, fail) => {
    const child = spawn(options.program ?? compiler, args, { cwd: options.cwd ?? root, env: { ...env, ...options.env }, stdio: ["ignore", "pipe", "pipe"] });
    let stdout = "", stderr = "";
    child.stdout.setEncoding("utf8").on("data", (chunk) => { stdout += chunk; });
    child.stderr.setEncoding("utf8").on("data", (chunk) => { stderr += chunk; });
    child.on("error", fail);
    child.on("exit", (status) => done({ status, stdout, stderr }));
  });
}

// Writes a file and sets its modification time to the fixed one.
function save(path, text) {
  writeFileSync(path, text);
  utimesSync(path, fixed, fixed);
}

const socketOf = (project) => join(srv, `${createHash("sha256").update(realpathSync(project)).digest("hex").slice(0, 16)}.sock`);

// Starts `tsuzuri serve ARGS`; `log` is what it writes to standard error. The log is a file, not a pipe: a client is run with
// spawnSync, which keeps this process from reading a pipe while it waits, and a server whose standard error is full stops in the
// middle of a write (on Linux a few hundred small writes fill a socket pair, which is what a pipe to a child is).
function startServer(args, options = {}) {
  const file = join(root, `server-${logs.length}.log`);
  const descriptor = openSync(file, "w");
  const child = spawn(options.program ?? compiler, ["serve", ...args], { cwd: options.cwd ?? root, env: { ...env, ...options.env }, stdio: ["ignore", "ignore", descriptor] });
  closeSync(descriptor);
  servers.add(child);
  const state = { child, exit: null, get log() { return readFileSync(file, "utf8"); } };
  logs.push(state);
  state.exited = new Promise((done) => child.on("close", (code, signal) => { state.exit = { code, signal }; servers.delete(child); done(state.exit); }));
  return state;
}

function status(project, options) {
  const result = run(["serve", "--status", project], options);
  assert.equal(result.status, 0, `serve --status: ${result.stderr}\n${logs.map((server) => `[${JSON.stringify(server.exit)}] ${server.log}`).join("\n")}`);
  return JSON.parse(result.stdout);
}

// Resolves with the first status when the server answers (a hang is a failure after 30 s: no time is asserted).
async function ready(server, project, options = {}) {
  const started = Date.now();
  while (Date.now() - started < 30_000) {
    if (server.exit !== null) throw new Error(`the server ended with ${JSON.stringify(server.exit)} before it was ready\n${server.log}`);
    const result = run(["serve", "--status", project], options);
    if (result.status === 0) {
      // The server's standard error arrives while the event loop runs.
      for (let waited = 0; waited < 5_000 && !server.log.includes("serve: listening"); waited += 20) await pause(20);
      return JSON.parse(result.stdout);
    }
    await pause(20);
  }
  throw new Error(`the server was not ready after 30 s\n${server.log}`);
}

async function exits(server, milliseconds = 30_000) {
  let timer;
  const late = new Promise((_, fail) => { timer = setTimeout(() => fail(new Error(`the server did not end after ${milliseconds} ms\n${server.log}`)), milliseconds); });
  try { return await Promise.race([server.exited, late]); } finally { clearTimeout(timer); }
}

async function stop(server, project, options = {}) {
  const stopped = run(["serve", "--stop", project], options);
  assert.equal(stopped.status, 0, stopped.stderr);
  assert.match(stopped.stdout, /^stopped the build server for /);
  assert.deepEqual(await exits(server), { code: 0, signal: null }, server.log);
  assert.ok(!existsSync(socketOf(project)), "the socket is gone");
}

// One connection by hand: the hello, and what follows it. The connection stays open until the server has
// answered and closed it, as a client's does: a server takes a request whose client closed its end for one
// that was abandoned (only a connection that sends nothing is closed at once).
function talk(socketPath, send) {
  return new Promise((done, fail) => {
    let target = socketPath;
    if (windows) {
      let ep;
      try { ep = JSON.parse(readFileSync(socketPath, "utf8")); } catch (error) { fail(error); return; }
      target = { host: "127.0.0.1", port: ep.port };
    }
    const socket = net.createConnection(target);
    let data = "";
    const timer = setTimeout(() => { socket.destroy(); fail(new Error("no answer after 30 s")); }, 30_000);
    socket.setEncoding("utf8");
    socket.on("data", (chunk) => { data += chunk; });
    socket.on("error", (error) => { if (error.code !== "ECONNRESET" && error.code !== "EPIPE") { clearTimeout(timer); fail(error); } });
    socket.on("close", () => { clearTimeout(timer); const [hello, ...rest] = data.split("\n"); done({ hello, reply: rest.join("\n").trim() }); });
    socket.on("connect", () => { if (send !== null) socket.write(send); else socket.end(); });
  });
}

// Something that listens where a server does, and is not one: `behave(connection)`. With `answerOnce`
// it also ends the connection with that text after the first request line.
async function impostor(project, behave, answerOnce = null) {
  mkdirSync(srv, { recursive: true, mode: 0o700 });
  if (!windows) chmodSync(srv, 0o700);
  const path = socketOf(project);
  rmSync(path, { force: true });
  const fake = { connections: 0, requests: [], answerOnce };
  fake.server = net.createServer((connection) => {
    fake.connections += 1;
    let data = "";
    connection.on("error", () => {});
    connection.on("data", (chunk) => {
      data += chunk;
      if (data.includes("\n") && fake.requests.length === 0) {
        fake.requests.push(data.split("\n")[0]);
        if (fake.answerOnce !== null) connection.end(fake.answerOnce);
      }
    });
    behave(connection, fake);
  });
  if (windows) {
    await new Promise((done) => fake.server.listen(0, "127.0.0.1", () => {
      writeFileSync(path, `${JSON.stringify({ tsuzuri_endpoint: 1, port: fake.server.address().port, pid: process.pid, token: "f".repeat(64) })}\n`);
      done();
    }));
  } else {
    await new Promise((done) => fake.server.listen(path, done));
  }
  fake.close = async () => { await new Promise((done) => fake.server.close(done)); rmSync(path, { force: true }); };
  return fake;
}

const helloOf = (project, overrides = {}) => `${JSON.stringify({ protocol: 1, server: "tsuzuri", version: "0.1.0", pid: 1, root: realpathSync(project), ...overrides })}\n`;

function copyOf(name) {
  mkdirSync(join(root, "b"), { recursive: true });
  const copy = join(root, "b", `${name}${exeExt}`);
  copyFileSync(compiler, copy);
  if (!windows) chmodSync(copy, 0o755);
  return copy;
}

// What a refusal counted since `before`.
function refusalsSince(before, after) {
  const found = {};
  for (const [name, count] of Object.entries(after.refusals)) if (count !== (before.refusals[name] ?? 0)) found[name] = count - (before.refusals[name] ?? 0);
  return found;
}

try {
  const app = join(root, "app");
  mkdirSync(app);
  const main = join(app, "Main.tz");
  save(main, "42\n");
  const out = join(root, "o");
  mkdirSync(out);

  {
    if (!windows) {
      assert.ok(socketOf(app).length < 100, `the socket path is ${socketOf(app).length} bytes: set TMPDIR to a shorter directory`);
    }

    // 0: what a client sends. An impostor takes the request of a real client and shows it.
    const spy = await impostor(app, (connection) => connection.write(helloOf(app)), "");
    // (The client runs apart from this process: an impostor of this process answers only while the event loop runs.)
    const asked = await runAsync(["check", app]);
    assert.equal(asked.status, 0);
    assert.equal(spy.requests.length, 1, "the client asked the socket that is named after the project");
    const template = JSON.parse(spy.requests[0]);
    await spy.close();
    assert.equal(template.protocol, 1);
    assert.equal(template.op, "run");
    assert.equal(template.cwd, root);
    assert.equal(template.compiler, realpathSync(compiler));
    assert.deepEqual(template.args, ["check", app]);
    if (windows) assert.equal(template.token, "f".repeat(64));
    assert.ok(template.env.some(([name, value]) => name === "TSUZURI_THREADS" && value === "2"));
    assert.ok(template.env.every((pair) => Array.isArray(pair) && pair.length === 2));
    assert.ok(!template.env.some(([name]) => name === "TERM_PROGRAM" || name === "EDITOR"), "only the variables that matter are sent");

    // 1: matching. A command that the server ran prints what the same command prints with --no-server.
    let server = startServer([app]);
    const first = await ready(server, app);
    assert.equal(first.server, "tsuzuri");
    assert.equal(first.root, realpathSync(app));
    assert.equal(first.compiler, realpathSync(compiler));
    assert.equal(first.compiler_sha256, createHash("sha256").update(readFileSync(compiler)).digest("hex"));
    if (windows) {
      const ep = JSON.parse(readFileSync(socketOf(app), "utf8"));
      assert.equal(ep.tsuzuri_endpoint, 1);
      assert.ok(ep.port > 0);
      assert.match(ep.token, /^[0-9a-f]{64}$/);
      template.token = ep.token;
    } else {
      assert.equal(statSync(srv).mode & 0o777, 0o700, "the directory is private");
      assert.equal(statSync(socketOf(app)).mode & 0o777, 0o600, "and so is the socket");
    }
    assert.match(server.log, /^serve: listening on .*\.sock for /);

    // Runs `args` and says how many requests the server ran for it, and what it refused.
    const ask = (args, options) => {
      const before = status(app);
      const result = run(args, options);
      const after = status(app);
      return { result, served: after.served - before.served, refused: refusalsSince(before, after) };
    };
    const alone = (args, options) => run([...args, "--no-server"], options);

    const commands = [
      { args: ["check", app] },
      { args: ["check", app, "--json"] },
      { args: ["check", app, "--deny-warnings"] },
      { args: ["build", app, "--emit", "llvm", "-O0", "-o", join(out, "a.ll")], artifact: join(out, "a.ll") },
      { args: ["build", app, "--target", "wasm32", "-O0", "-o", join(out, "a.wasm")], artifact: join(out, "a.wasm") },
      { args: ["build", app, "--emit", "llvm", "-O3", "--no-cache", "-o", join(out, "n.ll")], artifact: join(out, "n.ll") },
      { args: ["build", app, "-O0", "--cpu", "generic", "-o", join(out, `a${exeExt}`)], executable: join(out, `a${exeExt}`) },
    ];
    // Options that other tickets added travel in the request like any other: bitcode (PR08), an instrumented
    // build and a profile that is not there (PR07), the fast backend (PB05). The first two need what a host may not
    // have, an LLVM tool or the profile runtime of Clang, and then fail alone with E2002 (LLVM or the linker failed):
    // such a command is left out, with a line that says why. It is not when CI, LLVM_PREFIX or TSUZURI_PGO_STRICT=1
    // say that the toolchain is there on purpose, and a failure of any other kind is a failure of this test. The
    // fast backend is left out when this tsuzuri was built without it, whatever the environment says.
    const strict = Boolean(process.env.CI || process.env.LLVM_PREFIX) || process.env.TSUZURI_PGO_STRICT === "1";
    save(main, "42\n");
    for (const [label, command] of [
      ["--emit bitcode", { args: ["build", app, "--emit", "bitcode", "-O0", "-o", join(out, "a.bc")], artifact: join(out, "a.bc") }],
      ["--profile-generate", { args: ["build", app, "--profile-generate", join(out, "prof"), "-O0", "-o", join(out, `p${exeExt}`)], executable: join(out, `p${exeExt}`) }],
      ["--backend fast", { args: ["build", app, "-O0", "--backend", "fast", "-o", join(out, `f${exeExt}`)], executable: join(out, `f${exeExt}`) }],
      ["--backend fast --emit object", { args: ["build", app, "-O0", "--backend", "fast", "--emit", "object", "-o", join(out, "f.o")], artifact: join(out, "f.o") }],
      ["--backend fast --target wasm32", { args: ["build", app, "--target", "wasm32", "-O0", "--backend", "fast", "-o", join(out, "f.wasm")], artifact: join(out, "f.wasm") }],
    ]) {
      const result = alone(command.args);
      // A wasm32 module needs an entry point or an export, which the `42` of this test is not: the command fails alone
      // with E2004 like the LLVM one above, and the server must report the same error.
      const noEntry = label.endsWith("wasm32") && /error\[E2004\]/.test(result.stderr);
      if (result.status === 0 || noEntry) {
        commands.push(command);
        continue;
      }
      if (label.startsWith("--backend fast") && (/built without the fast backend/.test(result.stderr) || (windows && /--backend fast is not available on windows/.test(result.stderr)))) {
        console.log(`Server: ${label} is not tested: ${result.stderr.split("\n")[0]}`);
        continue;
      }
      if (windows && /error\[E2000\]/.test(result.stderr)) {
        console.log(`Server: ${label} is not tested on Windows (${result.stderr.split("\n")[0]})`);
        continue;
      }
      assert.ok(!strict && /error\[E2002\]/.test(result.stderr), `${label} fails alone${strict ? " where the toolchain is meant to be there" : ""}:\n${result.stderr}`);
      console.log(`Server: ${label} is not tested: it fails alone on this host (${result.stderr.split("\n")[0]})`);
    }
    if (!windows) {
      commands.push({ args: ["build", app, "--profile-use", join(out, "none.profdata"), "-O0", "-o", join(out, `q${exeExt}`)], executable: join(out, `q${exeExt}`) });
    }
    const hold = join(root, "Main.tz.hold");
    const extra = join(app, "Extra.tz");
    const states = [
      ["a valid program", () => save(main, "42\n")],
      ["an edit", () => save(main, "43\n")],
      ["a monomorphic FixedArray.init function", () => save(main, "def make :: i64 -> i64\nfn make k =\n    let a: [i64; 16] = FixedArray.init (\\i -> i + k)\n    let b: [i64; 8] = (\\i -> i * k) |> FixedArray.init\n    a[15] + b[7]\nmake 3\n")],
      ["a body edit that re-lowers FixedArray.init in place", () => save(main, "def make :: i64 -> i64\nfn make k =\n    let a: [i64; 16] = FixedArray.init (\\i -> i + k + 1)\n    let b: [i64; 8] = (\\i -> i * k + 2) |> FixedArray.init\n    a[15] + b[7]\nmake 3\n")],
      ["an unknown name", () => save(main, "missing\n")],
      ["a text of the same length with the same modification time", () => save(main, "mixxing\n")],
      ["a syntax error in a new module", () => { save(main, "42\n"); save(extra, "def broken :: i64 = \n"); }],
      ["the new module removed", () => unlinkSync(extra)],
      ["no Main.tz", () => renameSync(main, hold)],
      ["Main.tz again", () => renameSync(hold, main)],
    ];
    // What a command produced: its output, and its artifact (an executable by what it prints: two links of
    // the same program can differ in the fields of the Mach-O file that name the link).
    const outcome = (command, result) => {
      const path = command.artifact ?? command.executable;
      const produced = path && existsSync(path) ? readFileSync(path) : null;
      let ran = null;
      if (command.executable && produced) {
        const program = spawnSync(command.executable, [], { encoding: "utf8", timeout: 60_000 });
        ran = { status: program.status, stdout: program.stdout };
      }
      return { ...result, artifact: command.executable ? produced !== null : produced, ran };
    };
    for (const [state, apply] of states) {
      apply();
      for (const command of commands) {
        const path = command.artifact ?? command.executable;
        const label = `${state}: ${command.args.join(" ")}`;
        if (path) rmSync(path, { force: true });
        const through = ask(command.args);
        assert.equal(through.served, 1, `${label}: the server ran it`);
        const served = outcome(command, through.result);
        if (path) rmSync(path, { force: true });
        assert.deepEqual(served, outcome(command, alone(command.args)), label);
      }
    }
    save(main, "42\n");

    // The same project, named another way: a relative path, a file of it, a trailing slash.
    for (const args of [["check", "app"], ["check", join(app, "Main.tz")], ["check", "app/"], ["build", "app", "-O0", "--emit", "llvm", "-o", join(out, "r.ll")]]) {
      const through = ask(args);
      assert.equal(through.served, 1, args.join(" "));
      assert.deepEqual(through.result, alone(args), args.join(" "));
    }
    // A symbolic link is not a project root (E1011): the server is not asked.
    symlinkSync(app, join(root, "applink"), "dir");
    const linked = ask(["check", "applink"]);
    assert.equal(linked.served, 0);
    assert.equal(linked.result.status, 1);
    assert.match(linked.result.stderr, /E1011/);

    // 1b: what the server remembers. When the sources are older than the window of 2 s, a request
    // opens no file on Unix, and on every OS holds the incremental frontend state in memory.
    await pause(2_500);
    run(["check", app]);
    run(["check", app]);
    const before = status(app);
    run(["check", app]);
    const after = status(app);
    assert.ok(before.resident_bytes > 0, "the server holds the sources");
    if (!windows) {
      assert.ok(after.source_hits > before.source_hits, "a request was answered from memory");
      assert.equal(after.source_reads, before.source_reads, "and opened no file");
    }
    assert.equal(after.refused, 0);

    // 1c: a file that the server remembers and that then changes, in every way that leaves most of
    // its stat alone: the next request reads what is there.
    const stamp = join(app, "Main.tz.new");
    for (const [label, edit] of [
      ["the same length and modification time", () => save(main, "mixxing\n")],
      ["another length", () => save(main, "missing value\n")],
      ["a new file with the same size and time, renamed over it", () => { save(stamp, "mizzing\n"); renameSync(stamp, main); }],
      ["the first text again", () => save(main, "42\n")],
      ["gone", () => unlinkSync(main)],
      ["back", () => save(main, "42\n")],
    ]) {
      await pause(2_500);
      assert.equal(ask(["check", app]).served, 1);
      assert.equal(ask(["check", app]).served, 1);
      edit();
      const through = ask(["check", app, "--json"]);
      assert.equal(through.served, 1, label);
      assert.deepEqual(through.result, alone(["check", app, "--json"]), label);
    }
    save(main, "42\n");

    // 2: what a server refuses. The command then runs by itself, and prints what it prints alone.
    const refusedBy = (reason, args, options) => {
      const through = ask(args, options);
      assert.equal(through.served, 0, `${reason}: ${args.join(" ")}`);
      assert.deepEqual(through.refused, { [reason]: 1 }, `${args.join(" ")} (${JSON.stringify(options)})`);
      assert.deepEqual(through.result, alone(args, options), `${reason}: ${args.join(" ")}`);
    };
    // A setting that the compiler reads (TSUZURI_*, PATH, the SDK, ...) differs, or is there for one only.
    refusedBy("env", ["check", app], { env: { TSUZURI_THREADS: "3" } });
    refusedBy("env", ["check", app], { env: { PATH: `${root}${windows ? ";" : ":"}${env.PATH}` } });
    refusedBy("env", ["check", app], { env: { TSUZURI_FUTURE_SETTING: "1" } });
    refusedBy("env", ["check", app], { env: { MACOSX_DEPLOYMENT_TARGET: "10.15" } });
    refusedBy("env", ["build", app, "--emit", "llvm", "-O0", "-o", join(out, "e.ll")], { env: { LC_ALL: "de_DE.UTF-8" } });
    // One that nothing reads is not compared: the variables of a terminal differ between its windows.
    const unrelated = ask(["check", app], { env: { EXTRA_NOTHING_READS_THIS: "1", TERM_SESSION_ID: "another window" } });
    assert.equal(unrelated.served, 1);
    assert.deepEqual(unrelated.result, alone(["check", app]));
    // The working directory differs: the paths of the command line mean something else there.
    refusedBy("cwd", ["check", "."], { cwd: app });
    // Another compiler file: the server runs the one that it is.
    refusedBy("compiler", ["check", app], { program: copyOf("other") });

    // What is not asked of the server at all: other commands, --no-server, a server that is turned off.
    const counted = status(app).requests;
    for (const args of [["run", app], ["test", app], ["bench", app, "--list"], ["fmt", "--check", app], ["doc", app, "-o", join(out, "doc")], ["check", app, "--no-server"], ["build", app, "--no-server", "--emit", "llvm", "-o", join(out, "x.ll")]]) run(args);
    run(["check", app], { env: { TSUZURI_SERVER_DIR: "" } });
    run(["check", app], { env: { TSUZURI_SERVER_DIR: "relative/dir" } });
    assert.equal(status(app).requests, counted + 1, "only the status request itself was a request");

    // 3: protocol. The server answers what it cannot read, and goes on.
    const raw = async (line) => {
      const { hello, reply } = await talk(socketOf(app), line);
      const parsed = JSON.parse(hello);
      assert.deepEqual([parsed.protocol, parsed.server, parsed.root], [1, "tsuzuri", realpathSync(app)]);
      return reply === "" ? null : JSON.parse(reply);
    };
    const refusal = async (line) => { const reply = await raw(line); assert.equal(reply.ok, false, line?.slice?.(0, 80)); return reply.error; };
    const asRun = (overrides) => `${JSON.stringify({ ...template, ...overrides })}\n`;
    assert.equal(await refusal("not json\n"), "protocol");
    assert.equal(await refusal("[]\n"), "protocol");
    assert.equal(await refusal('{"protocol":2,"op":"status"}\n'), "protocol");
    assert.equal(await refusal('{"protocol":1,"op":"restart"}\n'), "protocol");
    assert.equal(await refusal(asRun({ args: [1] })), "protocol");
    assert.equal(await refusal(asRun({ env: [["A"]] })), "protocol");
    assert.equal(await refusal("x".repeat((1 << 20) + 1)), "too-large");
    assert.equal(await refusal(`${"x".repeat((1 << 20) + 1)}\n`), "too-large");
    assert.equal(await raw(null), null, "a connection that sends nothing is closed without a word");
    assert.equal(await refusal(asRun({ args: ["check", join(root, "o")] })), "root");
    assert.equal(await refusal(asRun({ compiler: "/nonexistent/tsuzuri" })), "compiler");
    assert.equal(await refusal(asRun({ cwd: app })), "cwd");
    assert.equal(await refusal(asRun({ env: [...template.env, ["TSUZURI_FUTURE_SETTING", "1"]] })), "env");
    assert.equal(await refusal(asRun({ env: [] })), "env");
    for (const args of [["run", app], ["test", app], ["fmt", app], ["lsp"], ["serve", app], ["watch", "check", app], ["check", app, "--no-server"], ["frobnicate", app], []]) {
      assert.equal(await refusal(asRun({ args })), "unsupported", JSON.stringify(args));
    }
    // `repl` is a path to the parser, which is a build of a project that is not this one.
    assert.equal(await refusal(asRun({ args: ["repl"] })), "root");
    // A request that is right is run, with the same output as the client's.
    const direct = await raw(asRun({}));
    assert.equal(direct.ok, true);
    assert.deepEqual({ status: direct.exit, stdout: direct.stdout, stderr: direct.stderr }, alone(["check", app]));
    if (windows) {
      assert.equal(await refusal(asRun({ token: "0".repeat(64) })), "protocol");
      const withoutToken = { ...template };
      delete withoutToken.token;
      assert.equal(await refusal(`${JSON.stringify(withoutToken)}\n`), "protocol");
    }
    const counters = status(app);
    assert.equal(counters.refusals.protocol, windows ? 8 : 6);
    assert.equal(counters.refusals["too-large"], 2);
    assert.equal(counters.refusals.unsupported, 9);
    assert.equal(counters.refusals.root, 2);
    assert.equal(ask(["check", app]).served, 1, "the server went on");

    // 4: concurrent clients: every command runs, one after the other.
    const racing = await Promise.all(Array.from({ length: 6 }, (_, index) => runAsync(["build", app, "-O0", "--emit", "llvm", "-o", join(out, `p${index}.ll`)])));
    for (const result of racing) assert.deepEqual(result, { status: 0, stdout: "", stderr: "" });
    const artifacts = Array.from({ length: 6 }, (_, index) => readFileSync(join(out, `p${index}.ll`)));
    for (const artifact of artifacts) assert.deepEqual(artifact, artifacts[0]);
    const racedStatus = status(app);
    assert.equal(racedStatus.refusals.busy, undefined, "six requests fit in the queue");
    assert.ok(racedStatus.served >= 6);

    await stop(server, app);
    assert.match(server.log, /serve: shutdown requested; stopping/);
    assert.match(server.log, /serve: request \d+ served \(exit 0\)/);
    assert.match(server.log, /serve: request \d+ refused: env \(TSUZURI_THREADS differs from the server environment\)/);
    assert.match(server.log, /serve: request \d+ refused: cwd \(/);
    assert.match(server.log, /serve: request \d+ refused: protocol \(/);

    // 5: something else at the place of the server. The client takes anything but a server's answer for
    // "no server", and runs the command itself.
    const expected = alone(["check", app]);
    const hello = helloOf(app);
    const impostors = [
      ["closes at once", (c) => c.destroy()],
      ["says no hello", (c) => c.end("hello there\n")],
      ["says a hello of protocol 2", (c) => c.end(helloOf(app, { protocol: 2 }))],
      ["says a hello of another root", (c) => c.end(helloOf(join(root, "o")))],
      ["says a hello of another server", (c) => c.end(helloOf(app, { server: "other" }))],
      ["says a hello and closes", (c) => c.end(hello)],
      ["refuses", (c) => c.end(`${hello}${JSON.stringify({ protocol: 1, ok: false, error: "busy", message: "full" })}\n`)],
      ["answers with a reply of another protocol", (c) => c.end(`${hello}${JSON.stringify({ protocol: 2, ok: true, exit: 0, stdout: "", stderr: "" })}\n`)],
      ["answers with an exit code beyond 255", (c) => c.end(`${hello}${JSON.stringify({ protocol: 1, ok: true, exit: 300, stdout: "", stderr: "" })}\n`)],
      ["answers with an output that is not text", (c) => c.end(`${hello}${JSON.stringify({ protocol: 1, ok: true, exit: 0, stdout: 1, stderr: "" })}\n`)],
      ["answers with a broken line", (c) => c.end(`${hello}{"protocol":1,"ok":tr`)],
      ["answers with bytes that are no text", (c) => c.end(Buffer.concat([Buffer.from(hello), Buffer.from([0xff, 0xfe, 0x0a])]))],
      ["answers with a line that is far too long", (c) => { c.write(hello); c.end("x".repeat(17 << 20)); }],
    ];
    for (const [label, behave] of impostors) {
      const fake = await impostor(app, behave);
      try {
        assert.deepEqual(await runAsync(["check", app]), expected, label);
        assert.ok(fake.connections >= 1, `${label}: the client tried the socket`);
      } finally {
        await fake.close();
      }
    }
    // An impostor that is only a file, a directory, or a link.
    mkdirSync(srv, { recursive: true });
    for (const make of [() => writeFileSync(socketOf(app), "not a socket"), () => mkdirSync(socketOf(app)), () => symlinkSync(join(root, "nowhere"), socketOf(app))]) {
      make();
      assert.deepEqual(run(["check", app]), expected);
      rmSync(socketOf(app), { recursive: true, force: true });
    }

    // 6: a server that was killed leaves its socket. Clients run by themselves, and the next server takes it.
    server = startServer([app]);
    await ready(server, app);
    assert.equal(ask(["check", app]).served, 1);
    server.child.kill("SIGKILL");
    await exits(server);
    assert.ok(existsSync(socketOf(app)), "a killed server cannot remove its socket");
    assert.deepEqual(run(["check", app]), expected);
    assert.deepEqual(run(["serve", "--status", app]).status, 1);
    server = startServer([app]);
    await ready(server, app);
    assert.equal(ask(["check", app]).served, 1);
    // 6b: a second server for the same project does not start, and does not disturb the first.
    const second = run(["serve", app]);
    assert.equal(second.status, 1);
    assert.match(second.stderr, /error\[E2001\]: a build server is already running for this project/);
    assert.equal(ask(["check", app]).served, 1);
    await stop(server, app);
    // 6c: a place that is no socket is not taken.
    writeFileSync(socketOf(app), "keep");
    const kept = run(["serve", app]);
    assert.equal(kept.status, 1);
    assert.match(kept.stderr, /E2001.*exists and is not a socket/);
    assert.equal(readFileSync(socketOf(app), "utf8"), "keep");
    rmSync(socketOf(app));

    // 7: the directory of the sockets is private, or there is no server.
    if (!windows) {
      rmSync(srv, { recursive: true, force: true });
      mkdirSync(srv, { mode: 0o755 });
      chmodSync(srv, 0o755);
      const shared = run(["serve", app]);
      assert.equal(shared.status, 1);
      assert.match(shared.stderr, /error\[E2001\].*is open to other users \(mode 755\)/);
      assert.deepEqual(run(["check", app]), expected);
      chmodSync(srv, 0o700);
      server = startServer([app]);
      await ready(server, app);
      assert.equal(ask(["check", app]).served, 1);
      // A directory that others can enter is not one to trust, even after the server started in it.
      const servedBefore = status(app).served;
      chmodSync(srv, 0o755);
      assert.deepEqual(run(["check", app]), expected);
      assert.match(run(["serve", "--status", app]).stderr, /no build server is running/);
      chmodSync(srv, 0o700);
      assert.equal(status(app).served, servedBefore, "a client does not use a socket in a shared directory");
      await stop(server, app);
    }
    rmSync(srv, { recursive: true, force: true });
    mkdirSync(join(root, "real"), { mode: 0o700 });
    symlinkSync(join(root, "real"), srv, "dir");
    const linkedDirectory = run(["serve", app]);
    assert.equal(linkedDirectory.status, 1);
    assert.match(linkedDirectory.stderr, /E2001.*not a file or a symbolic link/);
    assert.deepEqual(run(["check", app]), expected);
    if (windows) rmSync(srv, { recursive: true, force: true });
    else unlinkSync(srv);
    // The setting itself: relative, empty, and too long for a socket path.
    const relative = run(["serve", app], { env: { TSUZURI_SERVER_DIR: "relative/dir" } });
    assert.equal(relative.status, 2);
    assert.match(relative.stderr, /E2000.*TSUZURI_SERVER_DIR must be an absolute path/);
    const off = run(["serve", app], { env: { TSUZURI_SERVER_DIR: "" } });
    assert.equal(off.status, 2);
    assert.match(off.stderr, /E2000.*turned off/);
    const long = run(["serve", app], { env: { TSUZURI_SERVER_DIR: join(root, "d".repeat(windows ? 230 : 120)) } });
    assert.equal(long.status, 2);
    assert.match(long.stderr, /E2000.*too long for this system/);
    const disabled = run(["serve", "--status", app], { env: { TSUZURI_SERVER_DIR: "" } });
    assert.equal(disabled.status, 1);
    assert.match(disabled.stderr, /turned off/);

    // 8: lifetime. A server with nothing to do ends by itself, and one whose compiler was replaced ends.
    server = startServer([app, "--idle-timeout", "1"]);
    assert.deepEqual(await exits(server), { code: 0, signal: null }, server.log);
    assert.match(server.log, /serve: idle for 1 s; stopping/);
    assert.ok(!existsSync(socketOf(app)));

    const replaceable = copyOf("replaceable");
    const withCopy = { program: replaceable };
    server = startServer([app], withCopy);
    await ready(server, app, withCopy);
    const copied = ask(["check", app], withCopy);
    assert.equal(copied.served, 1);
    assert.deepEqual(copied.result, expected);
    copyFileSync(compiler, `${replaceable}.next`);
    if (windows) {
      const now = new Date();
      utimesSync(`${replaceable}.next`, now, now);
      for (let attempt = 0; attempt < 50; attempt++) {
        try { renameSync(replaceable, `${replaceable}.old`); break; } catch (error) {
          if (attempt === 49 || !["EBUSY", "EPERM"].includes(error.code)) throw error;
          await pause(20);
        }
      }
    } else {
      chmodSync(`${replaceable}.next`, 0o755);
    }
    renameSync(`${replaceable}.next`, replaceable);
    // The compiler that asks is the new file, at the same path: the server is the old one.
    assert.deepEqual(run(["check", app], withCopy), expected);
    assert.deepEqual(await exits(server), { code: 1, signal: null }, server.log);
    assert.match(server.log, /serve: the compiler binary changed; stopping \(start tsuzuri serve again\)/);
    assert.match(server.log, /refused: compiler-changed/);
    assert.ok(!existsSync(socketOf(app)));
    assert.deepEqual(run(["check", app], withCopy), expected, "and then nothing answers");

    // 8b: a server that runs a command still answers `status` and `--stop`, does not run what a client that
    // went away left in its queue, and ends when the command that runs ends. A Clang that waits for a file
    // holds a build in the middle (the identity of the tool is read on every build, so every build waits).
    const gate = join(root, "gate");
    mkdirSync(gate);
    const opened = join(gate, "open");
    const holding = join(gate, `clang${exeExt}`);
    const realClang = process.env.TSUZURI_CLANG ?? (windows
      ? spawnSync("where.exe", ["clang"], { encoding: "utf8" }).stdout.split(/\r?\n/)[0].trim()
      : spawnSync("sh", ["-c", "command -v clang"], { encoding: "utf8" }).stdout.trim());
    if (windows) {
      const holdSrc = join(gate, "holding.c");
      writeFileSync(holdSrc, `#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <wchar.h>
int wmain(void) {
    wchar_t gate_file[MAX_PATH * 4], real_clang[MAX_PATH * 4];
    if (!GetEnvironmentVariableW(L"TZ_GATE", gate_file, MAX_PATH * 4)) return 125;
    if (!GetEnvironmentVariableW(L"TZ_REAL_CLANG", real_clang, MAX_PATH * 4)) return 125;
    while (GetFileAttributesW(gate_file) == INVALID_FILE_ATTRIBUTES) Sleep(20);
    const wchar_t *cmdline = GetCommandLineW();
    int in_q = 0;
    while (*cmdline) {
        if (*cmdline == L'"') in_q = !in_q;
        else if (!in_q && (*cmdline == L' ' || *cmdline == L'\\t')) break;
        cmdline++;
    }
    wchar_t full_cmd[32768];
    swprintf(full_cmd, 32768, L"\\"%ls\\"%ls", real_clang, cmdline);
    STARTUPINFOW si = { sizeof(si) };
    PROCESS_INFORMATION pi = { 0 };
    if (!CreateProcessW(real_clang, full_cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) return 126;
    WaitForSingleObject(pi.hProcess, INFINITE);
    DWORD code = 1;
    GetExitCodeProcess(pi.hProcess, &code);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return (int)code;
}
`);
      const builtHold = spawnSync(realClang, ["-O1", holdSrc, "-o", holding], { encoding: "utf8" });
      assert.equal(builtHold.status, 0, builtHold.stderr);
    } else {
      writeFileSync(holding, `#!/bin/sh\nwhile [ ! -e "$TZ_GATE" ]; do sleep 0.05; done\nexec "$TZ_REAL_CLANG" "$@"\n`);
      chmodSync(holding, 0o755);
    }
    // Only TSUZURI_CLANG is compared; the others belong to the script, and are given to every process, so that
    // a client that runs a build itself waits at the gate too.
    const held = { env: { TSUZURI_CLANG: holding, TZ_GATE: opened, TZ_REAL_CLANG: realClang } };
    server = startServer([app], held);
    await ready(server, app, held);
    const waitFor = async (what, done) => {
      for (let waited = 0; waited < 30_000; waited += 25) {
        const current = status(app, held);
        if (done(current)) return current;
        await pause(25);
      }
      throw new Error(`${what} did not happen\n${server.log}`);
    };
    const build = (name) => runAsync(["build", app, "-O0", "--cpu", "generic", "-o", join(out, `${name}${exeExt}`)], held);
    const beforeHeld = status(app, held);
    const slowBuild = build("held");
    const running = await waitFor("a request that runs", (current) => current.running !== null);
    assert.equal(running.queued, 0);
    assert.equal(typeof running.running.request, "number");
    // One client waits and is interrupted; another waits.
    const doomed = spawn(compiler, ["check", app], { cwd: root, env: { ...env, ...held.env }, stdio: "ignore" });
    await waitFor("a request that waits", (current) => current.queued === 1);
    doomed.kill("SIGKILL");
    await new Promise((done) => doomed.on("exit", done));
    const patient = runAsync(["check", app], held);
    await waitFor("two requests that wait", (current) => current.queued === 2);
    writeFileSync(opened, "");
    assert.deepEqual(await slowBuild, { status: 0, stdout: "", stderr: "" });
    assert.deepEqual(await patient, expected);
    const afterHeld = status(app, held);
    assert.equal(afterHeld.abandoned, 1, "the request of the client that went away was not run");
    assert.equal(afterHeld.served - beforeHeld.served, 2, "the build and the check that waited");
    assert.equal(afterHeld.running, null);
    assert.equal(afterHeld.queued, 0);
    assert.match(server.log, /serve: request \d+ skipped: its client went away while it waited/);
    // `--stop` while a build runs: the answer is at once, and says what the server waits for; the build is not
    // cut off, and the server ends when it has ended.
    rmSync(opened);
    const lastBuild = build("held-again");
    await waitFor("a request that runs", (current) => current.running !== null);
    const stopping = run(["serve", "--stop", app], held);
    assert.equal(stopping.status, 1, stopping.stdout);
    assert.match(stopping.stderr, /error\[E2001\]: the build server for .* \(pid \d+\) is running request \d+ \(for \d+ s\) and stops when it ends/);
    assert.equal(server.exit, null, "the server goes on while the request runs");
    assert.notEqual(status(app, held).running, null);
    writeFileSync(opened, "");
    assert.deepEqual(await lastBuild, { status: 0, stdout: "", stderr: "" });
    assert.deepEqual(await exits(server), { code: 0, signal: null }, server.log);
    assert.match(server.log, /serve: shutdown requested; stopping/);
    assert.ok(!existsSync(socketOf(app)));
    // 9: TSUZURI_TIME_PASSES: the server's report is the report of the command, once, at the end.
    const timed = { env: { TSUZURI_TIME_PASSES: "1" } };
    server = startServer([app], timed);
    await ready(server, app, timed);
    const reportOf = (result) => {
      const lines = result.stderr.split("\n").filter((line) => line.startsWith('{"time_passes":1,'));
      assert.equal(lines.length, 1, result.stderr);
      assert.ok(result.stderr.trimEnd().endsWith(lines[0]), "the report is the last line");
      const report = JSON.parse(lines[0]);
      assert.equal(typeof report.total_ms, "number");
      return report.phases.map((phase) => phase.name);
    };
    const reported = ask(["check", app], timed);
    assert.equal(reported.served, 1);
    const phases = reportOf(reported.result);
    assert.ok(phases.includes("load") && phases.includes("check"), phases.join());
    assert.deepEqual(phases, reportOf(alone(["check", app], timed)), "the phases are the ones of the command alone");
    save(main, "missing\n");
    const failing = ask(["check", app], timed);
    assert.equal(failing.served, 1);
    assert.ok(!reportOf(failing.result).includes("specialize"), "the phases of an earlier request are not in this one");
    save(main, "42\n");
    // A client without the setting does not use a server that has it: the output would differ.
    const quiet = ask(["check", app]);
    assert.deepEqual(quiet.refused, { env: 1 });
    assert.deepEqual(quiet.result, expected);
    await stop(server, app, timed);

    // 10: the command line of serve and of --no-server.
    for (const args of [[], [app, join(root, "o")], [app, "--idle-timeout", "0"], [app, "--idle-timeout", "86401"], [app, "--idle-timeout", "x"], [app, "--idle-timeout"], [app, "--idle-timeout", "1", "--idle-timeout", "2"], [app, "-O0"], ["--status"], ["--stop", "--status", app], ["--status", app, "--idle-timeout", "5"]]) {
      const result = run(["serve", ...args]);
      assert.equal(result.status, 2, args.join(" "));
      assert.match(result.stderr, /error\[E2000\]/, args.join(" "));
    }
    const missing = run(["serve", join(root, "nowhere")]);
    assert.equal(missing.status, 1);
    assert.match(missing.stderr, /error\[E2001\]: cannot find the project of /);
    const noRoot = run(["serve", "--stop", join(root, "nowhere")]);
    assert.equal(noRoot.status, 1);
    const threads = run(["serve", app], { env: { TSUZURI_THREADS: "0" } });
    assert.equal(threads.status, 2);
    assert.match(threads.stderr, /TSUZURI_THREADS must be an integer from 1 to 32/);
    assert.match(run(["serve", "--stop", app]).stderr, /error\[E2001\]: no build server is running for /);
    for (const action of ["run", "test", "fmt", "bench"]) {
      const result = run([action, app, "--no-server"]);
      assert.equal(result.status, 2, action);
      assert.match(result.stderr, /--no-server is only valid with check or build/);
    }
    assert.match(run(["check", app, "--no-server", "--no-server"]).stderr, /no-server specified more than once/);

    // 11: the range-proof flags (PR02, PB44). `TSUZURI_RANGE_FLAGS` is read by the compiler, so the server compares it:
    // default builds use `proven`, a server with `off` makes the flag-free IR that a cold build with it makes, and a
    // client with the default mode is refused and gets the build that it asked for.
    const ranged = join(root, "ranged");
    mkdirSync(ranged);
    save(join(ranged, "Main.tz"), `export def bump :: i64 -> i64 = \\x -> if x >= 0 && x < 100 then x + 1 else 0\n`);
    const flagsOff = { env: { TSUZURI_RANGE_FLAGS: "off" } };
    const rangedBuild = (name) => ["build", ranged, "--emit", "llvm", "-O0", "-o", join(out, name)];
    const coldProven = run([...rangedBuild("ranged-proven.ll"), "--no-server"]);
    const coldOff = run([...rangedBuild("ranged-cold.ll"), "--no-server"], flagsOff);
    assert.deepEqual([coldProven.status, coldOff.status], [0, 0], `${coldProven.stderr}${coldOff.stderr}`);
    const provenIr = readFileSync(join(out, "ranged-proven.ll"), "utf8");
    const offIr = readFileSync(join(out, "ranged-cold.ll"), "utf8");
    assert.ok(provenIr.includes("add nuw nsw i64") && !offIr.includes("add nuw nsw i64"), "the mode changes the IR");
    const offServer = startServer([ranged], flagsOff);
    await ready(offServer, ranged, flagsOff);
    const requested = (options, name) => {
      const before = status(ranged, flagsOff);
      const result = run(rangedBuild(name), options);
      const after = status(ranged, flagsOff);
      return { result, served: after.served - before.served, refused: refusalsSince(before, after) };
    };
    const served = requested(flagsOff, "ranged-served.ll");
    assert.equal(served.served, 1, "the server that has the mode ran the request");
    assert.deepEqual(served.result, coldOff);
    assert.equal(readFileSync(join(out, "ranged-served.ll"), "utf8"), offIr, "and made the IR of a cold build with that mode");
    const other = requested({}, "ranged-refused.ll");
    assert.equal(other.served, 0, "a client with the default mode is not served by it");
    assert.deepEqual(other.refused, { env: 1 });
    assert.deepEqual(other.result, coldProven);
    assert.equal(readFileSync(join(out, "ranged-refused.ll"), "utf8"), provenIr, "and gets its own build");
    await stop(offServer, ranged, flagsOff);

    // 12: a standard error that nobody reads. A server writes its log from a thread of its own, one write per line, and drops
    // what does not fit, so a pipe that is full never holds a client, a status or a stop. (The thread that runs the commands
    // wrote to it itself, and then waited in `write` until the clients gave up: both Linux jobs of CI hung, at a different
    // request each time.) This server's standard error is a pipe that the test does not read until the server is gone, and
    // every wait here is one that fails after a time: the test must not hang with the server.
    const within = (promise, milliseconds, what) => {
      let timer;
      const late = new Promise((_, fail) => { timer = setTimeout(() => fail(new Error(`${what} did not finish within ${milliseconds} ms`)), milliseconds); });
      return Promise.race([promise, late]).finally(() => clearTimeout(timer));
    };
    const silent = spawn(compiler, ["serve", app], { cwd: root, env, stdio: ["ignore", "ignore", "pipe"] });
    // A listener for `readable` keeps the pipe unread, and keeps what Node holds of it: Node resumes a stream of a process
    // that has ended and has no reader, and then throws away what the stream holds.
    silent.stderr.on("readable", () => {});
    servers.add(silent);
    const quietExit = new Promise((done) => silent.on("exit", (code, signal) => { servers.delete(silent); done({ code, signal }); }));
    const quietAsk = async (line) => JSON.parse((await talk(socketOf(app), line)).reply);
    const statusLine = () => {
      const payload = { protocol: 1, op: "status" };
      if (windows) payload.token = JSON.parse(readFileSync(socketOf(app), "utf8")).token;
      return `${JSON.stringify(payload)}\n`;
    };
    let quietStatus = null;
    for (let waited = 0; waited < 30_000 && quietStatus === null; waited += 20) {
      try { quietStatus = await quietAsk(statusLine()); } catch { await pause(20); }
    }
    assert.ok(quietStatus !== null, "the server whose standard error is not read did not start");
    assert.equal(quietStatus.log_dropped, 0);
    // Three thousand refusals, a line of the log of about a kilobyte each: far more than a pipe holds (64 KiB on macOS, a few
    // hundred writes of a socket pair on Linux) and than the queue of the log does. Every client has its answer.
    const refusing = `${JSON.stringify({ protocol: 1, op: "x".repeat(1000) })}\n`;
    for (let sent = 0; sent < 3_000; sent += 30) {
      const replies = await within(Promise.all(Array.from({ length: 30 }, () => talk(socketOf(app), refusing))), 60_000, `the refusals from ${sent}`);
      for (const { reply } of replies) assert.equal(JSON.parse(reply).error, "protocol");
    }
    // The lines that did not fit are dropped and counted, and a command that is asked now is run by the server.
    const flooded = await within(quietAsk(statusLine()), 30_000, "a status after the refusals");
    assert.ok(flooded.log_dropped > 0, `the pipe was full, so lines were dropped: ${JSON.stringify(flooded)}`);
    assert.equal(flooded.refusals.protocol, 3_000);
    const quietCheck = await within(runAsync(["check", app]), 60_000, "a check after the refusals");
    assert.deepEqual(quietCheck, expected);
    assert.equal((await within(quietAsk(statusLine()), 30_000, "a status after the check")).served, flooded.served + 1, "the server ran it");
    // And it stops when it is asked to, with the pipe still full.
    const quietStop = await within(runAsync(["serve", "--stop", app]), 60_000, "serve --stop");
    assert.equal(quietStop.status, 0, quietStop.stderr);
    assert.deepEqual(await within(quietExit, 30_000, "the exit of the server"), { code: 0, signal: null });
    assert.ok(!existsSync(socketOf(app)), "the socket is gone");
    // What the pipe holds is whole lines, in the order of the requests; the last one may be cut where the writer stopped.
    const piped = await within(new Promise((done) => {
      const chunks = [];
      const drain = () => { for (let chunk; (chunk = silent.stderr.read()) !== null;) chunks.push(chunk); };
      silent.stderr.setEncoding("utf8").on("end", () => done(chunks.join(""))).on("readable", drain);
      drain();
    }), 30_000, "reading what the server wrote");
    const written = piped.split("\n").slice(0, -1);
    assert.ok(written.length > 10, `${written.length} lines in the pipe`);
    assert.match(written[0], /^serve: listening on /);
    let previous = 0;
    for (const line of written) {
      assert.match(line, /^serve: /, `a whole line: ${line.slice(0, 120)}`);
      const request = /^serve: request (\d+) /.exec(line);
      if (request) { assert.ok(Number(request[1]) > previous, `in order: ${line.slice(0, 60)}`); previous = Number(request[1]); }
    }

    console.log("Server: runs equal the commands alone for every state of the sources and the memory that changes under them, refusals (env, cwd, compiler, root, unsupported, protocol), concurrent clients, impostors, stale sockets, private directories, idle and replaced compiler, time-pass reports, the range-proof flags (TSUZURI_RANGE_FLAGS), a standard error that nobody reads and usage errors passed");
  }

  // PB27: a project with a dependency package. The server answers an edit of bodies from the analysis that it keeps (PB11), the
  // summary of the dependency (PB20) serves an edit that the kept analysis cannot answer, and the whole program is analyzed
  // otherwise. Whichever it is, the server prints what the command alone prints, and writes the same knowledge graph.
  {
    const pack = join(root, "p"), sdk = join(pack, "sdk"), dep = join(pack, "app");
    mkdirSync(sdk, { recursive: true });
    mkdirSync(dep);
    writeFileSync(join(sdk, "Tsuzuri.toml"), `[package]\nname = "sdk"\nversion = "0.1.0"\n`);
    writeFileSync(join(sdk, "Shapes.tz"), "record Pair { left: i64, right: i64 }\n\ndef swap :: Pair -> Pair = \\pair -> Pair { left: pair.right, right: pair.left }\n\ndef spare :: i64 -> i64 = \\x ->\n    let unused = 3\n    x\n\ndef other :: i64 -> i64 = \\x -> spare x + 1\n");
    writeFileSync(join(dep, "Tsuzuri.toml"), `[package]\nname = "app"\nversion = "0.1.0"\n\n[dependencies]\nsdk = { path = "../sdk" }\n`);
    const local = "\nrecord Local { value: i64 }\n";
    const shown = `${local}\ninstance Display<Local> {\n    fn display local = $"{local.value}"\n}\n`;
    const source = (value, extra = "") => `test "pair" = assert ((Sdk::Shapes.swap (Sdk::Shapes.Pair { left: 1, right: 2 })).left == 2)\n\nbench "pair" = Bench.of (\\() -> (Sdk::Shapes.swap (Sdk::Shapes.Pair { left: 1, right: 2 })).left)\n\ndef total :: i64 -> i64 = \\x ->\n    let pair = Sdk::Shapes.swap (Sdk::Shapes.Pair { left: x, right: ${value} })\n    pair.left\n${extra}\ndef main :: unit -> i32 = \\() ->\n    do! IO.puts (str (total 1))\n    0\n`;
    const states = [
      ["the first analysis", source(2)],
      ["a body, with the same length and with another", source(3)],
      ["a body again", source(31000)],
      ["an interface of the root", source(31000, local)],
      ["a body after it", source(4, local)],
      ["an error in a body", source('"four"', local)],
      ["an unresolved name", source("Sdk::Shapes.othr 1", local)],
      ["a module with an instance, whose edit of a body the kept analysis does not answer", source(5, shown)],
      ["a body of that module", source(60, shown)],
      ["a function of the dependency that nothing named before", source("Sdk::Shapes.other 7", shown)],
    ];
    const graphOf = (directory) => {
      const files = [];
      const walk = (at, prefix) => {
        for (const name of readdirSync(at).sort()) {
          if (name === ".tsuzuri-kg") continue;
          const path = join(at, name);
          if (statSync(path).isDirectory()) walk(path, `${prefix}${name}/`);
          else files.push([`${prefix}${name}`, readFileSync(path, "utf8")]);
        }
      };
      if (existsSync(directory)) walk(directory, "");
      return files;
    };
    const server = startServer([dep]);
    await ready(server, dep);
    for (const [what, text] of states) {
      writeFileSync(join(dep, "Main.tz"), text);
      for (const [name, extra] of [["diagnostics", ["--no-kg"]], ["graph", []]]) {
        const before = status(dep);
        const served = run(["check", dep, ...extra, ...(extra.length ? [] : ["--kg-dir", join(root, "kg-served")])]);
        assert.equal(status(dep).served - before.served, 1, `${what} (${name}): the server ran it\n${server.log}`);
        const alone = run(["check", dep, ...extra, ...(extra.length ? [] : ["--kg-dir", join(root, "kg-alone")]), "--no-server"]);
        assert.deepEqual(served, alone, `${what} (${name})`);
        if (!extra.length) assert.deepEqual(graphOf(join(root, "kg-served")), graphOf(join(root, "kg-alone")), `${what}: the graph`);
      }
    }
    assert.ok(graphOf(join(root, "kg-alone")).length > 3, "the last state has a complete graph");
    await stop(server, dep);
    console.log(`Server: a project with a dependency package prints and writes the same in ${states.length} states of its root passed`);
  }

  // PB28 review regression: a `serve` process that ran `check` (ContractMode::Check) on a project
  // with contracts must not reuse the `Check` snapshot when a subsequent default `build`
  // (ContractMode::Off) runs after a root-body edit; the built binary must have contracts off.
  {
    const pack = join(root, "p-contracts"), sdk = join(pack, "sdk"), dep = join(pack, "app");
    mkdirSync(sdk, { recursive: true });
    mkdirSync(dep);
    writeFileSync(join(sdk, "Tsuzuri.toml"), `[package]\nname = "sdk"\nversion = "0.1.0"\n`);
    writeFileSync(join(sdk, "Guard.tz"), "def checked :: i64 -> i64 = \\x ->\n    @requires x > 0\n    x + 10\n\ndef unused :: i64 -> i64 = \\x -> x * 2\n");
    writeFileSync(join(dep, "Tsuzuri.toml"), `[package]\nname = "app"\nversion = "0.1.0"\n\n[dependencies]\nsdk = { path = "../sdk" }\n`);
    const makeMain = (arg) => `def main :: unit -> i32 = \\() ->\n    do! IO.puts (str (Sdk::Guard.checked ${arg}))\n    0\n`;
    writeFileSync(join(dep, "Main.tz"), makeMain(1));
    const server = startServer([dep]);
    await ready(server, dep);
    const beforeCheck = status(dep);
    const checked = run(["check", dep, "--no-kg"]);
    assert.equal(checked.status, 0, checked.stderr);
    assert.equal(status(dep).served - beforeCheck.served, 1);
    // Edit only the root body to pass 0 (violates `@requires x > 0` if contract checks remained).
    writeFileSync(join(dep, "Main.tz"), makeMain(0));
    const servedExe = join(out, `served-contracts-off${exeExt}`);
    const aloneExe = join(out, `alone-contracts-off${exeExt}`);
    const beforeBuild = status(dep);
    const builtServed = run(["build", dep, "-O0", "--no-kg", "-o", servedExe]);
    assert.equal(builtServed.status, 0, builtServed.stderr);
    assert.equal(status(dep).served - beforeBuild.served, 1);
    const builtAlone = run(["build", dep, "-O0", "--no-kg", "--no-server", "--no-cache", "-o", aloneExe]);
    assert.equal(builtAlone.status, 0, builtAlone.stderr);
    const runServed = spawnSync(servedExe, [], { encoding: "utf8", timeout: 30_000 });
    const runAlone = spawnSync(aloneExe, [], { encoding: "utf8", timeout: 30_000 });
    assert.equal(runServed.status, 0, `expected contracts off without trap, got ${runServed.status}: ${runServed.stderr}`);
    assert.equal(runServed.stdout, "10\n");
    assert.equal(runServed.stdout, runAlone.stdout);
    await stop(server, dep);
    console.log("Server: served check->build with contracts off does not leak Check snapshot passed");
  }

  // E31: one server checks one project for several targets. The directories of two operating systems declare the same module
  // with another type, so the analysis that the server keeps of one target says nothing about the next one: every check prints
  // what the command alone prints.
  {
    const app = join(root, "p-targets");
    for (const directory of ["MacOS", "Windows", "Mac", "Win"]) mkdirSync(join(app, directory), { recursive: true });
    writeFileSync(join(app, "Tsuzuri.toml"), `[package]\nname = "app"\nversion = "0.1.0"\n\n[sources]\nmacos = ["MacOS", "Mac"]\nwindows = ["Windows", "Win"]\n`);
    writeFileSync(join(app, "Main.tz"), "def main :: unit -> i32 = \\() -> 0\n");
    const os = (type, value) => `namespace App::Platform\n\ndef name :: ${type}\nfn name = ${value}\n`;
    const use = (type) => `namespace App::Use\n\ndef id :: ${type}\nfn id = App::Platform::Os.name()\n`;
    writeFileSync(join(app, "MacOS", "Os.tz"), os("i64", "1"));
    writeFileSync(join(app, "Windows", "Os.tz"), os("string", '"w"'));
    writeFileSync(join(app, "Mac", "Use.tz"), use("i64"));
    writeFileSync(join(app, "Win", "Use.tz"), use("string"));
    const server = startServer([app]);
    await ready(server, app);
    const targets = ["aarch64-apple-darwin", "x86_64-pc-windows-msvc", "wasm32", "native"];
    // `expected` tells the exit status of the check for a target that takes the directories of Windows.
    const round = (expected) => {
      for (const target of targets) {
        const args = ["check", app, "--no-kg", "--target", target];
        const before = status(app).served;
        const served = run(args);
        assert.equal(status(app).served - before, 1, `${target}: ${server.log}`);
        assert.deepEqual(served, run([...args, "--no-server"]), target);
        const forWindows = target === "x86_64-pc-windows-msvc" || (target === "native" && windows);
        assert.equal(served.status, forWindows ? expected : 0, `${target}: ${served.stderr}`);
      }
    };
    round(0);
    round(0);
    // The use of the Windows directory alone stops checking; the other targets do not see it.
    writeFileSync(join(app, "Win", "Use.tz"), use("i64"));
    round(1);
    writeFileSync(join(app, "Win", "Use.tz"), use("string"));
    round(0);
    await stop(server, app);
    console.log("Server: checks of one project for several targets print what the commands alone print passed");
  }
} finally {
  for (const child of servers) child.kill("SIGKILL");
  // Windows ends a killed process after kill() returns, and a directory it still uses cannot be removed (EPERM, EBUSY).
  rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
}
