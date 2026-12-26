import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import dgram from "node:dgram";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import net from "node:net";
import os, { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

// E2E for the standard Net module (E09): address parsing and printing, blocking TCP and UDP sockets, name
// resolution, the handle table, and the runtime's allocation. Peers are Node sockets on 127.0.0.1 with ephemeral
// ports ("::1" when the machine has it); nothing leaves the machine, no port is fixed, and no pass or fail
// depends on how long something took. A child that runs for 60 seconds is killed as hung, which is not a limit
// that a test measures. Expectations come from Node's own net, dgram, URL, and os modules.
//   node tests/net.mjs target/release/tsuzuri [address|resolve|sockets|tzroutine|portable|runtime|alloc]
// It runs from the repository whatever the directory it is started in (the CI starts it in vsc/): the compiler and the
// tools that the environment names by a path are made absolute first, then the working directory moves to the repository.
// The blocks "alloc" and "runtime" also build with AddressSanitizer and UndefinedBehaviorSanitizer (and, with
// TSUZURI_TSAN=1, ThreadSanitizer); TSUZURI_NO_SANITIZERS=1 leaves them out, for a clang whose sanitizer runtime does not
// start (the Homebrew LLVM 21 of the macOS CI: an empty AddressSanitizer program hangs there). Windows runs "runtime"
// without sanitizers whatever the variable says, and of it the instrumented harness only (tests/net_runtime.c is POSIX).
const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(repository, "target/release/tsuzuri"));
for (const name of ["TSUZURI_CLANG", "TSUZURI_WASM_LD"]) {
  if (/[\\/]/.test(process.env[name] ?? "")) process.env[name] = resolve(process.env[name]);
}
process.chdir(repository);
const selected = process.argv[3];
const clang = process.env.TSUZURI_CLANG ?? "clang";
const sanitized = process.env.TSUZURI_NO_SANITIZERS !== "1";
const threadSanitized = sanitized && process.env.TSUZURI_TSAN === "1";
const root = mkdtempSync(join(tmpdir(), "tsuzuri-net-"));
// The error numbers by name: errno values, or the numbers of Winsock on Windows, which no Node module reports.
const errno = process.platform === "win32"
  ? {
    EBADF: 10009, ECONNREFUSED: 10061, ETIMEDOUT: 10060, ECONNRESET: 10054, ECONNABORTED: 10053, EPIPE: 10058, EADDRINUSE: 10048,
    EADDRNOTAVAIL: 10049, EMSGSIZE: 10040, ENETUNREACH: 10051, EHOSTUNREACH: 10065, ENETDOWN: 10050, EINVAL: 10022, EACCES: 10013, EMFILE: 10024,
  }
  : os.constants.errno;
const optimizations = ["-O0", "-O3"];
const posixOnlyBlocks = new Set(["sockets", "alloc"]);
const wanted = name => selected === undefined
  ? (process.platform !== "win32" || !posixOnlyBlocks.has(name))
  : selected === name;

const formatStream = stream => (Buffer.isBuffer(stream) ? stream.toString("utf8") : String(stream ?? ""));

function execute(program, args, options = {}, success = true, runner = spawnSync) {
  // The corpus of the address block is a 3,200-element literal: one wasm32 -O3 build of it took longer than 180 s on a macOS runner.
  const result = runner(program, args, { encoding: "utf8", timeout: 900_000, maxBuffer: 64 * 1024 * 1024, ...options });
  const report = `${[program, ...args].join(" ")}: status ${result.status}, signal ${result.signal}${result.error ? `, error ${result.error}` : ""}\n${formatStream(result.stdout)}\n${formatStream(result.stderr)}`;
  if (result.error) throw new Error(report, { cause: result.error });
  if (success) assert.equal(result.status, 0, report);
  return result;
}

/** A copy of tests/fixtures/<name> in the temporary directory, which `change` may edit. */
function fixture(name, change) {
  const directory = join(root, `fixture-${name}`);
  rmSync(directory, { recursive: true, force: true });
  cpSync(join("tests", "fixtures", name), directory, { recursive: true });
  change?.(directory);
  return directory;
}

const executables = new Map();
function build(directory, optimization, extra = []) {
  const key = `${directory}${optimization}${extra.join(" ")}`;
  if (!executables.has(key)) {
    const executable = join(directory, `program${optimization}${executables.size}${process.platform === "win32" ? ".exe" : ""}`);
    execute(compiler, ["build", directory, optimization, ...extra, "-o", executable]);
    executables.set(key, executable);
  }
  return executables.get(key);
}

/**
 * Runs a socket program: the case name, the peer's port, and the peer's host go to its standard input (`repeat`
 * times, for a program that runs the case over and over), and `onLine` sees each line it prints as it prints it, so
 * that a peer can answer.
 */
function run(executable, caseName, port = 0, host = "127.0.0.1", onLine = () => {}, { repeat = 1, env = {} } = {}) {
  return new Promise((resolveRun, reject) => {
    const child = spawn(executable, [], { stdio: ["pipe", "pipe", "pipe"], env: { ...process.env, ...env } });
    let stdout = "";
    let stderr = "";
    let pending = "";
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      reject(new Error(`${caseName} hung\n${stdout}\n${stderr}`));
    }, 60_000);
    child.stdout.on("data", chunk => {
      stdout += chunk;
      pending += chunk;
      for (let newline = pending.indexOf("\n"); newline >= 0; newline = pending.indexOf("\n")) {
        const line = pending.slice(0, newline);
        pending = pending.slice(newline + 1);
        try { onLine(line); } catch (error) { reject(error); }
      }
    });
    child.stderr.on("data", chunk => { stderr += chunk; });
    child.stdin.on("error", () => {});
    child.once("error", error => { clearTimeout(timer); reject(error); });
    child.once("close", (status, signal) => {
      clearTimeout(timer);
      resolveRun({ status, signal, stdout, stderr, lines: stdout.split("\n").slice(0, -1) });
    });
    child.stdin.end(`${caseName}\n${port}\n${host}\n`.repeat(repeat));
  });
}

function listen(handler, host = "127.0.0.1") {
  return new Promise((resolveListen, reject) => {
    const server = net.createServer(handler);
    server.once("error", reject);
    server.listen(0, host, () => resolveListen(server));
  });
}

const stop = server => new Promise(resolveStop => server.close(() => resolveStop()));
const bindDatagram = (type = "udp4", host = "127.0.0.1") => new Promise((resolveBind, reject) => {
  const socket = dgram.createSocket(type);
  socket.once("error", reject);
  socket.bind(0, host, () => resolveBind(socket));
});
const closed = socket => new Promise(resolveClosed => (socket.closed ? resolveClosed() : socket.once("close", resolveClosed)));
// The peer of the case "accept_reset": a connection that it resets at once, then a good one that says "good", then a datagram to
// the gate socket of the program, which accepts only after that: the connection is reset before the accept in every run.
async function resetThenGood(listenerPort, gatePort) {
  const doomed = net.connect({ host: "127.0.0.1", port: listenerPort });
  doomed.on("error", () => {});
  await new Promise(resolveConnect => doomed.once("connect", resolveConnect));
  const reset = closed(doomed);
  doomed.resetAndDestroy();
  await reset;
  const good = net.connect({ host: "127.0.0.1", port: listenerPort });
  good.on("error", () => {});
  await new Promise(resolveConnect => good.once("connect", resolveConnect));
  good.write("good");
  const gate = dgram.createSocket("udp4");
  await new Promise(resolveSend => gate.send("go", gatePort, "127.0.0.1", resolveSend));
  gate.close();
  return good;
}
const socketText = (host, port) => (host.includes(":") ? `[${host}]:${port}` : `${host}:${port}`);
const pattern = count => Buffer.from(Array.from({ length: count }, (_, index) => index % 256));
const patternSum = count => (count / 256) * 32640;
const ok = ["ok"];

// Failures print as "<Net.ErrorKind> <Os.ErrorKind> <errno>"; the numbers are this system's own.
const failure = (kind, osKind, code) => `${kind} ${osKind} ${code}`;
const invalid = failure("Unclassified", "InvalidInput", 0);
const stale = failure("Unclassified", "InvalidInput", errno.EBADF);

// Address text that a system's resolver reads in its own way ("127.1", "0x7f000001", "fe80::1%lo0"): `Net.resolve` decides
// such a host with the strict parser alone and never asks the system, so the answer does not depend on the system. A host
// is address text when it holds ':' or '%', a space or control character, or a character outside ASCII (a resolver that
// maps international names to ASCII reads fullwidth digits and other dots as an address), or its last label (a final dot
// aside) is all digits or starts with "0x" (the same rule as `numeric_looking` in std/Net.tz).
const looksNumeric = host => {
  if (/[:%\u0000-\u0020\u007f-\uffff]/.test(host)) return true;
  const label = host.replace(/\.$/, "").split(".").pop();
  return /^[0-9]+$/.test(label) || /^0[xX]/.test(label);
};
// The line that the program prints for such a host at port 80: the one address the strict parser reads (with Node's own
// reading of the text as the reference), or an InvalidInput.
const strictLine = host => {
  let shown;
  if (host.includes(":")) shown = !host.includes("%") && net.isIPv6(host) ? `${new URL(`http://[${host}]/`).hostname}:80` : undefined;
  else shown = net.isIPv4(host) ? `${host}:80` : undefined;
  return shown === undefined ? invalid : `1: ${shown}`;
};
// A Tsuzuri string literal for any text without a NUL: control characters and non-ASCII are escaped.
const tzString = text => JSON.stringify(text).replace(/[\u007f-\uffff]/g, symbol => `\\u${symbol.charCodeAt(0).toString(16).padStart(4, "0")}`);
// The hand-written hosts of tests/fixtures/net_resolve/Corpus.tz and a seeded sweep of forms around them: dotted numbers in
// every base `inet_aton` knows, numbers that do not fit, trailing and leading dots, IPv6 with zones and brackets and
// ports, and addresses with spaces or control characters around them. Every host of it is address text.
function resolveCorpus() {
  const written = readFileSync("tests/fixtures/net_resolve/Corpus.tz", "utf8");
  const classic = [...written.matchAll(/^\t"(.*)"[,]?$/gm)].map(match => JSON.parse(`"${match[1]}"`));
  assert.ok(classic.length >= 80, `the corpus file has ${classic.length} hosts`);
  for (const host of classic) assert.ok(looksNumeric(host), `${JSON.stringify(host)} is address text`);
  let state = 0x1f2e3d4c;
  const random = bound => {
    state = (Math.imul(state ^ (state >>> 15), 0x2c1b3c6d) + 0x297a2d39) >>> 0;
    state ^= state >>> 12;
    return (state >>> 0) % bound;
  };
  const pick = list => list[random(list.length)];
  const numbers = ["0", "1", "7", "9", "10", "100", "127", "255", "256", "0x7f", "0X7F", "0x", "0xff", "0xFFFFFFFF", "00", "01", "010", "0177", "08", "0255", "65535", "65536", "16777215", "16777216", "2130706433", "4294967295", "4294967296", "99999999999999999999", "", "1e2", "+1", "-1", "0b1", "1_0"];
  const finals = ["0", "1", "7", "127", "255", "256", "0x7f", "0X0", "0x", "0xg", "00", "010", "08", "65536", "2130706433", "4294967296", "0x7f000001"];
  const octet = () => String(random(256));
  const hex = () => Array.from({ length: 1 + random(4) }, () => pick([..."0123456789abcdefABCDEF"])).join("");
  const dotted = () => {
    const parts = Array.from({ length: random(5) }, () => pick(numbers));
    parts.push(pick(finals));
    if (random(10) === 0) parts.splice(random(parts.length), 0, "");
    return `${random(10) === 0 ? "." : ""}${parts.join(".")}${random(6) === 0 ? "." : ""}`;
  };
  const colons = () => {
    const groups = Array.from({ length: 1 + random(9) }, hex);
    const at = random(groups.length + 1);
    const text = random(3) === 0 ? groups.join(":") : `${groups.slice(0, at).join(":")}::${groups.slice(at).join(":")}`;
    const tail = random(5) === 0 ? `:${octet()}.${octet()}.${octet()}.${octet()}` : "";
    const zone = random(3) === 0 ? pick(["%eth0", "%1", "%", "%lo0", "%en0"]) : "";
    const full = `${text}${tail}${zone}`;
    return random(8) === 0 ? pick([`[${full}]`, `[${full}]:80`, `${full}:80`]) : full;
  };
  const spaced = () => {
    const base = `${octet()}.${octet()}.${octet()}.${octet()}`;
    const edge = pick(["", " ", "\t", "\n", "\r", "\u0001", "\u007f", "\u000b", " x", " 80", "\r\n"]);
    return random(3) === 0 ? `${edge}${base}` : `${base}${edge}`;
  };
  // A dotted quad or a number, with fullwidth digits, the dots of other scripts, and characters that map to nothing.
  const wide = () => {
    const base = random(3) === 0 ? String(random(2 ** 32)) : `${octet()}.${octet()}.${octet()}.${octet()}`;
    const dots = pick([".", "\u3002", "\uff0e", "\uff61"]);
    return [...base].map(symbol => {
      if (symbol === ".") return random(2) === 0 ? dots : symbol;
      return random(3) === 0 ? String.fromCharCode(0xff10 + Number(symbol)) : symbol;
    }).join("") + pick(["", "", "\u00ad", "\u200b", "\ufeff", "\u00e9", "\u3002"]) + (random(4) === 0 ? "\u200b" : "");
  };
  const generated = new Set(classic);
  while (generated.size < classic.length + 800) {
    const host = pick([dotted, dotted, dotted, colons, colons, spaced, wide, wide])();
    if (host.length > 0 && host.length <= 253 && looksNumeric(host)) generated.add(host);
  }
  return [...generated];
}
// The net_resolve project with that corpus, the lines that it must print, and how to write the corpus into another copy.
function resolveLiterals() {
  const hosts = resolveCorpus();
  const literalLines = hosts.map(strictLine);
  assert.ok(literalLines.filter(line => line !== invalid).length >= 25, "the corpus has addresses that the strict parser reads");
  assert.ok(literalLines.filter(line => line === invalid).length >= 600, "the corpus has address text that it refuses");
  for (const text of ["127.1", "0x7f.1", "0x7f000001", "2130706433", "1.2.3", "0177.0.0.1", "010.0.0.1", "0", "0x0", "4294967296", "fe80::1%lo0"]) {
    assert.equal(strictLine(text), invalid, text);
    assert.ok(hosts.includes(text), `the corpus has ${text}`);
  }
  const write = directory => writeFileSync(join(directory, "Corpus.tz"), `def hosts :: unit -> [string]\nfn hosts _unit = [\n${hosts.map(text => `\t${tzString(text)}`).join(",\n")}\n]\n`);
  return { literals: fixture("net_resolve", write), literalLines, write };
}

try {
  if (wanted("address")) {
    // A1: the parser and the printer, on every target, against Node's own reading of the same text.
    const classic = readFileSync("tests/fixtures/net_address/Corpus.tz", "utf8");
    const inputs = [...classic.matchAll(/^\t"(.*)"[,]?$/gm)].map(match => JSON.parse(`"${match[1]}"`));
    assert.equal(inputs.length, 22);
    const expectedTable = [
      "127.0.0.1:80", "0.0.0.0:0", "[::1]:443", "[2001:db8::1]:8080", "[2001:db8::1:0:0:1]:1", "[2001:db8:0:1:1:1:1:1]:1",
      "[::ffff:c000:201]:53", "[::]:65535", ...Array(14).fill("none"),
    ];
    // What Node's net module and URL serializer say about an address: the reference the corpus is compared with.
    const reference = text => {
      let host;
      let portText;
      let v6;
      if (text.startsWith("[")) {
        const close = text.indexOf("]");
        if (close < 0 || text[close + 1] !== ":") return "none";
        host = text.slice(1, close);
        portText = text.slice(close + 2);
        v6 = true;
      } else {
        const parts = text.split(":");
        if (parts.length !== 2) return "none";
        [host, portText] = parts;
        v6 = false;
      }
      if (!/^(0|[1-9][0-9]{0,4})$/.test(portText) || Number(portText) > 65535) return "none";
      if (v6) {
        if (host.includes("%") || !net.isIPv6(host)) return "none";
        return `${new URL(`http://[${host}]/`).hostname}:${portText}`;
      }
      return net.isIPv4(host) ? `${host}:${portText}` : "none";
    };
    for (const [index, input] of inputs.entries()) assert.equal(reference(input), expectedTable[index], `the reference reads ${JSON.stringify(input)}`);

    // A deterministic corpus of near misses and near hits, from a seeded generator.
    let state = 0x9e3779b9;
    const random = bound => {
      state = (Math.imul(state ^ (state >>> 15), 0x2c1b3c6d) + 0x297a2d39) >>> 0;
      state ^= state >>> 12;
      return (state >>> 0) % bound;
    };
    const pick = list => list[random(list.length)];
    const hex = () => Array.from({ length: 1 + random(4) }, () => pick([..."0123456789abcdefABCDEF"])).join("");
    const ports = ["0", "1", "80", "443", "8080", "65535", "22", "1024", "9", "65535", "65536", "99999", "100000", "080", "00", "+80", "8 0", "", "x", "5e3", "-1"];
    const decimal = () => (random(12) === 0 ? pick(["256", "01", "1a", "", "300", "0255", "00", "-1"]) : String(random(256)));
    const v4 = () => Array.from({ length: random(14) === 0 ? pick([3, 5]) : 4 }, decimal).join(".");
    const v6 = () => {
      const tail = random(5) === 0;
      const total = tail ? 6 : 8;
      const written = pick([total, total, random(total), random(total), total - 1]);
      const groups = Array.from({ length: written }, hex);
      let text;
      if (written === total && random(8) !== 0) text = groups.join(":");
      else {
        const at = random(written + 1);
        text = `${groups.slice(0, at).join(":")}::${groups.slice(at).join(":")}`;
      }
      return tail ? `${text}${text.endsWith(":") ? "" : ":"}${v4()}` : text;
    };
    const generated = new Set(inputs);
    while (generated.size < 3200) {
      let text;
      switch (random(5)) {
        case 0: text = `${v4()}:${pick(ports)}`; break;
        case 1: case 2: text = `[${v6()}]:${pick(ports)}`; break;
        case 3: text = random(2) ? `[${v6()}${pick(["%eth0", "%1", "%"])}]:${pick(ports)}` : `${v6()}:${pick(ports)}`; break;
        default: {
          const base = pick([`${v4()}:80`, `[${v6()}]:80`, "[::1]:80", "127.0.0.1:80"]);
          const characters = [...base];
          for (let edit = 1 + random(3); edit > 0; edit--) {
            const at = random(characters.length + 1);
            const operation = random(3);
            const symbol = pick([..."0123456789abcfABCF:.[]% x\u00e9-+"]);
            if (operation === 0) characters.splice(at, 0, symbol);
            else if (operation === 1) characters.splice(at, 1);
            else characters.splice(at, 1, symbol);
          }
          text = characters.join("");
        }
      }
      if (!text.includes("\0")) generated.add(text);
    }
    const corpus = [...generated];
    const escape = text => JSON.stringify(text).replace(/[\u007f-\uffff]/g, symbol => `\\u${symbol.charCodeAt(0).toString(16).padStart(4, "0")}`);
    const expected = corpus.map(reference);
    assert.ok(expected.filter(line => line !== "none").length > 300, "the corpus has accepted addresses");
    assert.ok(expected.filter(line => line === "none").length > 1000, "the corpus has rejected addresses");
    const project = fixture("net_address", directory => writeFileSync(join(directory, "Corpus.tz"), `def inputs :: unit -> [string]\nfn inputs _unit = [\n${corpus.map(text => `\t${escape(text)}`).join(",\n")}\n]\n`));
    const facts = ["192.0.2.7|8080|false|192.0.2.7:8080", "2001:db8::7|0|true|[2001:db8::7]:0", "none", "none", "none", "none", "255.255.255.255|65535|false|255.255.255.255:65535", "true false"];
    const wanted_output = `${expected.join("\n")}\n${facts.join("\n")}\n`;
    for (const optimization of optimizations) {
      const native = execute(build(project, optimization), []);
      assert.equal(native.stdout, wanted_output, `native ${optimization}`);
      const wasmPath = join(root, `address${optimization}.wasm`);
      execute(compiler, ["build", project, "--target", "wasm32", optimization, "-o", wasmPath]);
      const module = new WebAssembly.Module(readFileSync(wasmPath));
      // The address functions are plain Tsuzuri: all the import is the standard output.
      assert.deepEqual(WebAssembly.Module.imports(module).map(({ module, name }) => `${module}.${name}`), ["tsuzuri_io.write"]);
      const chunks = [];
      let instance;
      instance = new WebAssembly.Instance(module, { tsuzuri_io: {
        write(destination, pointer, length) {
          assert.equal(destination, 1);
          chunks.push(Buffer.from(new Uint8Array(instance.exports.memory.buffer, pointer, Number(length))));
          return 0;
        },
      } });
      assert.equal(instance.exports.tsuzuri_main(), 0);
      assert.equal(Buffer.concat(chunks).toString(), wanted_output, `wasm32 ${optimization}`);
    }
    console.log(`Net addresses: ${corpus.length} inputs agree with Node on native and wasm32 at -O0 and -O3`);
  }

  if (wanted("resolve")) {
    // T9b: a host that a system's resolver would read as an address in its own way is decided by the strict parser alone
    // ("127.1" is not 127.0.0.1): the same answer on every system, and none of these asks a resolver. Nothing here needs
    // a socket, so this block runs on every platform of the CI.
    const { literals, literalLines } = resolveLiterals();
    for (const optimization of optimizations) {
      const outcome = execute(build(literals, optimization), []);
      assert.equal(outcome.stdout, `${literalLines.join("\n")}\n`, `net_resolve ${optimization}`);
    }
    console.log(`Net resolve: ${literalLines.length} address texts that a system's resolver reads in its own ways are decided by the strict parser alone at -O0 and -O3`);
  }

  if (wanted("sockets")) {
    const project = fixture("net_sockets");
    const v6Server = await listen(() => {}, "::1").then(server => server, () => undefined);
    if (v6Server) await stop(v6Server);
    else console.log("Net: skip: ::1 (this machine has no IPv6 loopback)");

    // The default wasm32 output has no host to open a socket with: it is refused outright, while `check` is fine.
    const connecting = join(root, "connecting");
    mkdirSync(connecting, { recursive: true });
    writeFileSync(join(connecting, "Main.tz"), `def main :: unit -> i32 = \\() ->
    let address = Maybe.get (Net.parse_address (ref "127.0.0.1:9"))
    let! connected = Net.connect address Maybe.None
    do! IO.puts (Result.is_ok (ref connected))
    0
`);
    for (const optimization of optimizations) {
      for (const extra of [[], ["--wasm-host", "wasi"], ["--wasm-feature", "simd128"]]) {
        const refused = execute(compiler, ["build", connecting, "--target", "wasm32", optimization, ...extra, "-o", join(root, "sockets.wasm")], {}, false);
        assert.equal(refused.status, 1, refused.stderr);
        assert.match(refused.stderr, /error\[E2000\]/);
        assert.match(refused.stderr, /wasm32 output cannot use the Net socket API because the default wasm32 target has no host imports/);
      }
      const llvm = execute(compiler, ["build", connecting, "--target", "wasm32", "--emit", "llvm", optimization, "-o", join(root, "sockets.ll")], {}, false);
      assert.match(llvm.stderr, /error\[E2000\]/);
    }
    execute(compiler, ["check", connecting]);
    execute(compiler, ["check", project]);

    for (const optimization of optimizations) {
      const exe = build(project, optimization);

      // T1 and T10: the echo of 1024 bytes over IPv4 and IPv6.
      for (const host of ["127.0.0.1", "::1"]) {
        if (host === "::1" && !v6Server) continue;
        const received = [];
        const peers = [];
        const remotePorts = [];
        const server = await listen(socket => {
          peers.push(socket);
          remotePorts.push(socket.remotePort);
          socket.on("data", data => { received.push(data); socket.write(data); });
          socket.on("error", () => {});
        }, host);
        const port = server.address().port;
        const result = await run(exe, "echo", port, host);
        assert.equal(result.status, 0, result.stderr);
        assert.equal(result.signal, null);
        assert.deepEqual(result.lines, [`local=${socketText(host, remotePorts[0])}`, `peer=${socketText(host, port)}`, "ok", `1024 ${patternSum(1024)}`, "ok"]);
        assert.deepEqual(Buffer.concat(received), pattern(1024));
        await closed(peers[0]);
        await stop(server);
      }

      // T2: the program is the server; its peer address is the Node client's, and the end of its sending reaches Node.
      {
        let client;
        let clientPort;
        let reply = "";
        let ended = false;
        const result = await run(exe, "server", 0, "127.0.0.1", line => {
          const found = /^port=(\d+)$/.exec(line);
          if (!found) return;
          client = net.connect({ host: "127.0.0.1", port: Number(found[1]) }, () => {
            clientPort = client.localPort;
            client.write("hello\n");
          });
          client.on("data", data => { reply += data; });
          client.on("end", () => { ended = true; });
          client.on("error", () => {});
        });
        await closed(client);
        assert.equal(result.status, 0, result.stderr);
        assert.equal(reply, "HELLO\n");
        assert.ok(ended, "shutdown of the write side reached the peer as the end of the stream");
        const port = /^port=(\d+)$/.exec(result.lines[0])[1];
        assert.deepEqual(result.lines, [`port=${port}`, `peer=127.0.0.1:${clientPort}`, `local=127.0.0.1:${port}`, "got=6 542", "ok ok", "rest=0 0", "ok ok"]);
      }

      // T3: the peer sends three bytes and ends.
      {
        const server = await listen(socket => { socket.on("error", () => {}); socket.end("abc"); });
        const result = await run(exe, "eof", server.address().port);
        assert.deepEqual(result.lines, ["abc", "eof", "again:0", "ok"]);
        await stop(server);
      }

      // T4: a port that nothing listens on.
      {
        const server = await listen(() => {});
        const port = server.address().port;
        await stop(server);
        const result = await run(exe, "refused", port);
        assert.deepEqual(result.lines, [failure("ConnectionRefused", "Other", errno.ECONNREFUSED)]);
      }

      // T5: a read that times out leaves the stream good, so the same handle writes next.
      {
        let data = "";
        let peer;
        const server = await listen(socket => { peer = socket; socket.on("data", chunk => { data += chunk; }); socket.on("error", () => {}); });
        const result = await run(exe, "timeout", server.address().port);
        assert.deepEqual(result.lines, [failure("TimedOut", "Other", errno.ETIMEDOUT), "ok", "ok"]);
        await closed(peer);
        assert.equal(data, "x");
        await stop(server);
      }

      // T6: a peer that resets the connection is an error, and no signal ends the program.
      {
        const server = await listen(socket => { socket.on("error", () => {}); socket.resetAndDestroy(); });
        const result = await run(exe, "reset", server.address().port);
        assert.equal(result.status, 0, result.stderr);
        assert.equal(result.signal, null, "SIGPIPE does not end the program");
        assert.equal(result.lines.length, 2);
        assert.match(result.lines[0], new RegExp(`^ConnectionReset Other (${errno.ECONNRESET}|${errno.EPIPE})$`));
        assert.equal(result.lines[1], "ok");
        await stop(server);
      }

      // T6 for a connection that the program accepted.
      {
        let client;
        const result = await run(exe, "server_reset", 0, "127.0.0.1", line => {
          const found = /^port=(\d+)$/.exec(line);
          if (!found) return;
          // The reset comes after the program has accepted and written, which is the first thing that reaches the client.
          client = net.connect({ host: "127.0.0.1", port: Number(found[1]) });
          client.once("data", () => client.resetAndDestroy());
          client.on("error", () => {});
        });
        assert.equal(result.status, 0, result.stderr);
        assert.equal(result.signal, null, "SIGPIPE does not end the program");
        assert.match(result.lines[1], new RegExp(`^ConnectionReset Other (${errno.ECONNRESET}|${errno.EPIPE})$`));
        assert.deepEqual([result.lines[2], result.lines[3]], ["ok", "ok"]);
      }

      // T7: a datagram comes in with its source, and its bytes go back reversed to that source.
      {
        const udp = await bindDatagram();
        const reply = new Promise(resolveReply => udp.once("message", message => resolveReply(message)));
        const payload = Buffer.from(Array.from({ length: 100 }, (_, index) => index + 1));
        const result = await run(exe, "udp", 0, "127.0.0.1", line => {
          const found = /^port=(\d+)$/.exec(line);
          if (found) udp.send(payload, Number(found[1]), "127.0.0.1");
        });
        const back = await reply;
        const port = /^port=(\d+)$/.exec(result.lines[0])[1];
        assert.deepEqual([...back], [...payload].reverse());
        assert.deepEqual(result.lines, [`port=${port}`, `from=127.0.0.1:${udp.address().port} bytes=100`, "ok", "ok"]);
        udp.close();
      }

      // T8: a datagram longer than the request is an error and is gone; the next one is whole.
      {
        const udp = await bindDatagram();
        const result = await run(exe, "truncate", 0, "127.0.0.1", line => {
          const found = /^port=(\d+)$/.exec(line);
          if (!found) return;
          udp.send(Buffer.alloc(100, 7), Number(found[1]), "127.0.0.1", () => udp.send("ok", Number(found[1]), "127.0.0.1"));
        });
        const port = /^port=(\d+)$/.exec(result.lines[0])[1];
        assert.deepEqual(result.lines, [`port=${port}`, failure("Unclassified", "InvalidInput", errno.EMSGSIZE), "next:ok", "ok"]);
        udp.close();
      }

      // T9: name resolution.
      {
        const result = await run(exe, "resolve");
        assert.equal(result.lines.length, 10, result.stdout);
        assert.equal(result.lines[0], "1: 127.0.0.1:8");
        assert.equal(result.lines[1], "1: [::1]:9");
        const local = result.lines[2].split(": ")[1].split(" ").slice(0);
        assert.match(result.lines[2], /^localhost \d+:/);
        assert.ok(result.lines[2].includes("127.0.0.1:80") || result.lines[2].includes("[::1]:80"), result.lines[2]);
        assert.ok(local.length >= 1);
        assert.deepEqual(result.lines.slice(3, 8), Array(5).fill(invalid));
        assert.equal(result.lines[8], failure("Unclassified", "InvalidEncoding", 0));
        assert.equal(result.lines[9], "1: 127.0.0.1:0");
      }

      // T9b is the block "resolve" above: the address texts that a system's resolver reads in its own ways.

      // T12: an address that is taken, and one that no interface has.
      {
        const server = await listen(() => {});
        const result = await run(exe, "inuse", server.address().port);
        assert.deepEqual(result.lines, [failure("AddressInUse", "AlreadyExists", errno.EADDRINUSE), failure("AddressNotAvailable", "InvalidInput", errno.EADDRNOTAVAIL)]);
        await stop(server);
      }

      // The waits that nothing ends but the timeout.
      {
        const result = await run(exe, "waits");
        const timedOut = failure("TimedOut", "Other", errno.ETIMEDOUT);
        assert.deepEqual(result.lines, [timedOut, "ok", timedOut, "ok"]);
      }

      // V1: what the API refuses before asking the system.
      {
        const server = await listen(socket => { socket.on("error", () => {}); socket.on("data", () => {}); });
        const result = await run(exe, "validate", server.address().port);
        assert.deepEqual(result.lines, [...Array(5).fill(invalid), invalid, invalid, invalid, "ok", invalid, invalid, "ok", "ok"]);
        await stop(server);
      }

      // T11: closing is final; a stale handle is refused even after its slot has a new owner; brackets close.
      {
        const connections = [];
        const server = await listen(socket => {
          // `socket.closed` turns true a tick before "close" is emitted, so wait for the event itself.
          const entry = { socket, closes: 0 };
          entry.done = new Promise(resolveDone => socket.on("close", () => { entry.closes++; resolveDone(); }));
          connections.push(entry);
          socket.on("error", () => {});
          socket.write("G");
        });
        const result = await run(exe, "lifecycle", server.address().port);
        assert.equal(result.status, 0, result.stderr);
        assert.deepEqual(result.lines, ["ok", stale, stale, stale, stale, "greeting:G", stale, "ok", `bracket ${stale}`, "with=true", "leaked"]);
        // Five connections; the program closed four of them, and the process end closed the one it kept.
        assert.equal(connections.length, 5);
        await Promise.all(connections.map(entry => entry.done));
        assert.deepEqual(connections.map(entry => entry.closes), [1, 1, 1, 1, 1]);
        await stop(server);
      }

      // A big write waits for room while the peer reads slowly; the peer gets every byte of it.
      {
        let total = 0;
        let sum = 0;
        let finished;
        const everything = new Promise(resolveAll => { finished = resolveAll; });
        const server = await listen(socket => {
          socket.pause();
          socket.on("data", chunk => { total += chunk.length; for (const byte of chunk) sum += byte; if (total === 8388608) finished(); });
          socket.on("error", () => {});
          setTimeout(() => socket.resume(), 200);
        });
        const result = await run(exe, "bigwrite", server.address().port);
        assert.deepEqual(result.lines, ["ok", "ok", "ok"]);
        await everything;
        assert.equal(total, 8388608);
        assert.equal(sum, patternSum(8388608));
        await stop(server);
      }

      // A read that asks for more than the stack buffer takes.
      {
        const server = await listen(socket => { socket.on("error", () => {}); socket.end(pattern(3145728)); });
        const result = await run(exe, "bigread", server.address().port);
        assert.deepEqual(result.lines, [`3145728 ${patternSum(3145728)}`, "ok"]);
        await stop(server);
      }

      // Both ends in one process: the whole round trip, the error kinds, and a UDP exchange, with no peer.
      {
        const result = await run(exe, "self");
        assert.deepEqual(result.lines, [
          "pattern: ok 1024 130560", "addresses: true true", "reply: ok ok done", "end: read:0",
          `closed: ok ok then ${stale}`, `taken: ${failure("AddressInUse", "AlreadyExists", errno.EADDRINUSE)}`,
          `unavailable: ${failure("AddressNotAvailable", "InvalidInput", errno.EADDRNOTAVAIL)}`,
          `closed listener: ok, connect: ${failure("ConnectionRefused", "Other", errno.ECONNREFUSED)}`, "rebound: bound",
          `udp: ok udp@true ok empty:0 ${failure("TimedOut", "Other", errno.ETIMEDOUT)}`, "resolve: 1: 127.0.0.1:7",
        ]);
      }

      // The listener's SO_REUSEADDR, IPV6_V6ONLY, and FD_CLOEXEC.
      {
        const result = await run(exe, "reuse");
        assert.deepEqual(result.lines, ["ok ok", "ok", "rebound ok"]);
        const cloexec = await run(exe, "cloexec");
        assert.deepEqual(cloexec.lines, ["same", "connected"]);
        if (v6Server) {
          const dual = await run(exe, "dual");
          assert.deepEqual(dual.lines, ["both ok", "ok"]);
        }
      }
    }
    console.log("Net sockets: blocking TCP and UDP, timeouts, resets, resolution, and the handle lifecycle passed at -O0 and -O3");
  }

  // TZ08 & PR26: a tzroutine that waits for its socket waits alone (the netpoller), so a server with a tzroutine per
  // connection serves 100 clients at once with one P, a read's timeout leaves the other tzroutines running, and a
  // read that waits ends when another tzroutine closes its stream; Keep-Alive pipelining, timeouts, and half-close
  // work reliably under edge-triggered polling and per-P socket deadline timers.
  if (wanted("tzroutine")) {
    const project = fixture("net_tzroutine");
    for (const optimization of optimizations) {
      const exe = build(project, optimization);
      for (const procs of ["1", "4"]) {
        const outcome = execute(exe, [], { env: { ...process.env, TSUZURI_MAXPROCS: procs } });
        assert.equal(outcome.stdout.replace(/\r\n/g, "\n"), "echoes: 100\nread: TimedOut, others ran: true\nread across a close: closed\n", `${optimization} ${procs}`);
      }
    }
    // A trap of the program says nothing (G87), so a call that fails names itself on the standard error before
    // Result.get traps on it, or before the program goes on where it does not use the result: the side, the client's
    // port (one number for both ends of a connection, 0 before there is one), the call, a count (the index of the
    // connection for accept and connect, the round or the bytes so far for the others), and the error. A read that
    // fails also says what a read that does not wait finds then: bytes, or the end of the stream (0 bytes), had
    // arrived and the wait was not woken; error 0 (nothing to read) means that nothing arrived. A handler names its
    // connection when it has closed it, so the output of a failed run tells a client that waits for a close that its
    // handler has made from one whose handler still waits. A run that passes prints nothing but those 32 lines.
    const pr26Project = join(root, "pr26-keepalive");
    mkdirSync(pr26Project, { recursive: true });
    writeFileSync(join(pr26Project, "Main.tz"), `def pr26_note :: ref string -> own i64 -> ref string -> own i64 -> ref (Result<'a, Os.Error>) -> unit
fn pr26_note side port call count result =
    match result with
    | Result.Ok _ -> ()
    | Result.Error failure -> Debug.print (ref $"pr26: {side} port {port}: {call} {count}: error {failure.code} ({Net.error_kind failure})")

def pr26_read_note :: ref string -> own i64 -> ref string -> own i64 -> own Net.TcpStream -> ref (Result<[ubyte], Os.Error>) -> unit
fn pr26_read_note side port call count stream result =
    pr26_note side port call count result
    if Result.is_err result then
        let mut found = [0ubyte, 0ubyte, 0ubyte, 0ubyte]
        match Net.read_into stream (ref mut found[0..]) (Maybe.Some 0) with
        | Result.Ok length -> Debug.print (ref $"pr26: {side} port {port}: a read without waiting finds {length} bytes")
        | Result.Error failure -> Debug.print (ref $"pr26: {side} port {port}: a read without waiting fails with error {failure.code}")

def main :: unit -> i32 = \\() ->
    let! bound = Net.bind (Maybe.get (Net.parse_address (ref "127.0.0.1:0")))
    let listener = Result.get bound
    let address = Net.local_addr listener
    let done: Channel<i64> = Channel.make 32
    tzroutine {
        for c in 0 ..< 32 do
            let! acc = Net.accept listener (Maybe.Some 5000)
            pr26_note "server" 0 "accept" c (ref acc)
            let s = Result.get acc
            tzroutine {
                let port = Net.port (Net.peer_addr s)
                let mut total = 0
                let mut alive = true
                while alive do
                    let! chunk = Net.read s 4 (Maybe.Some 5000)
                    pr26_read_note "server" port "read" total s (ref chunk)
                    match chunk with
                    | Result.Ok bytes ->
                        if bytes.length == 0 then
                            alive = false
                        else
                            total = total + bytes.length
                            let! w = Net.write s bytes (Maybe.Some 5000)
                            pr26_note "server" port "write" total (ref w)
                    | Result.Error _ -> alive = false
                let! cl = Net.close s
                pr26_note "server" port "close" total (ref cl)
                Debug.print (ref $"pr26: server port {port}: closed after {total} bytes")
            }
        let! _cl = Net.close_listener listener
        ()
    }
    for i in 0 ..< 32 do
        let out = Channel.share done
        tzroutine {
            let! conn = Net.connect address (Maybe.Some 5000)
            pr26_note "client" 0 "connect" i (ref conn)
            let s = Result.get conn
            let port = Net.port (Net.stream_local_addr s)
            let mut echoed = 0
            // 2 pipelined 4-byte requests in one write + 10 Keep-Alive ping-pongs with timeout
            let pipe = Utf8String.to_bytes u8"12345678"
            let! w0 = Net.write s pipe (Maybe.Some 5000)
            pr26_note "client" port "pipelined write" 0 (ref w0)
            while echoed < 8 do
                let! r0 = Net.read s 8 (Maybe.Some 5000)
                pr26_read_note "client" port "pipelined read" echoed s (ref r0)
                let b0 = Result.get r0
                // The end of the stream here would be read again for ever: the handler gave up.
                if b0.length == 0 then Debug.print (ref $"pr26: client port {port}: pipelined read {echoed}: end of the stream")
                assert (b0.length > 0)
                echoed = echoed + b0.length
            let ping = Utf8String.to_bytes u8"PING"
            for r in 0 ..< 10 do
                let! w = Net.write s ping (Maybe.Some 5000)
                pr26_note "client" port "ping write" r (ref w)
                let mut got = 0
                while got < 4 do
                    let! rr = Net.read s 4 (Maybe.Some 5000)
                    pr26_read_note "client" port "ping read" r s (ref rr)
                    let b = Result.get rr
                    if b.length == 0 then Debug.print (ref $"pr26: client port {port}: ping read {r}: end of the stream")
                    assert (b.length > 0)
                    got = got + b.length
                echoed = echoed + got
            let! sh = Net.shutdown s Net.Write
            pr26_note "client" port "shutdown" echoed (ref sh)
            let! eof = Net.read s 4 (Maybe.Some 5000)
            pr26_read_note "client" port "end read" echoed s (ref eof)
            let last = Result.get eof
            if last.length != 0 then Debug.print (ref $"pr26: client port {port}: end read {echoed}: {last.length} bytes, not the end of the stream")
            assert (last.length == 0)
            let! _cl = Net.close s
            Channel.send out echoed
        }
    let mut sum = 0
    for _i in 0 ..< 32 do
        match Channel.recv done with
        | Maybe.Some n -> sum = sum + n
        | Maybe.None -> ()
    do! IO.puts $"keepalive-bytes: {sum}"
    0
`);
    // A failed run reports the build, the Ps and the netpoller, how the program ended (a trap is the signal SIGILL or
    // SIGTRAP; on Windows a status), and the standard error with the names above.
    const keepalive = (optimization, env) => {
      const outcome = execute(build(pr26Project, optimization), [], { env: { ...process.env, ...env } }, false);
      const report = `pr26 ${optimization} ${JSON.stringify(env)}: status ${outcome.status}, signal ${outcome.signal}\n${outcome.stdout}\n${outcome.stderr}`;
      assert.equal(outcome.status, 0, report);
      assert.equal(outcome.stdout.replace(/\r\n/g, "\n"), `keepalive-bytes: ${32 * 48}\n`, report);
    };
    for (const optimization of optimizations) {
      for (const procs of ["1", "4"]) keepalive(optimization, { TSUZURI_MAXPROCS: procs });
    }
    // PR21: full socket matrix on tzroutines (TCP accept/connect/refused/backpressure-write/concurrent-close + UDP recv/send/timeout)
    // exercising Windows IOCP (AFD poll) and Linux io_uring + epoll fallback.
    const pr21Project = join(root, "pr21-matrix");
    mkdirSync(pr21Project, { recursive: true });
    writeFileSync(join(pr21Project, "Main.tz"), `def main :: unit -> i32 = \\() ->
    // 1. TCP refused connect on a tzroutine (AFD_POLL_CONNECT_FAIL on Windows IOCP)
    let! dead_l = Net.bind (Maybe.get (Net.parse_address (ref "127.0.0.1:0")))
    let dead_listener = Result.get dead_l
    let dead_addr = Net.local_addr dead_listener
    let! _cl_dead = Net.close_listener dead_listener
    let refused_ch: Channel<string> = Channel.make 1
    let refused_out = Channel.share refused_ch
    tzroutine {
        let! res = Net.connect dead_addr (Maybe.Some 10000)
        Channel.send refused_out (match res with
            | Result.Ok s ->
                let! _c = Net.close s
                "connected"
            | Result.Error err -> str (Net.error_kind err))
    }
    let refused_kind = Maybe.get (Channel.recv refused_ch)
    assert (refused_kind == "ConnectionRefused")

    // 2. UDP send_to / recv_from + timeout on tzroutines
    let any_udp = Maybe.get (Net.parse_address (ref "127.0.0.1:0"))
    let! ua_res = Net.bind_udp any_udp
    let ua = Result.get ua_res
    let! ub_res = Net.bind_udp any_udp
    let ub = Result.get ub_res
    let ua_addr = Net.udp_local_addr ua
    let ub_addr = Net.udp_local_addr ub
    let udp_ch: Channel<i64> = Channel.make 1
    let udp_out = Channel.share udp_ch
    tzroutine {
        let! got = Net.recv_from ub 64 (Maybe.Some 5000)
        match got with
        | Result.Ok (bytes, from) ->
            let! _sent = Net.send_to ub bytes from
            Channel.send udp_out bytes.length
        | Result.Error _ -> Channel.send udp_out (-1)
    }
    Time.sleep (5 * Time.millisecond())
    let! _us = Net.send_to ua (Utf8String.to_bytes u8"hello-udp") ub_addr
    let! ureply = Net.recv_from ua 64 (Maybe.Some 5000)
    let ureply_len = match ureply with
        | Result.Ok (bytes, _) -> bytes.length
        | Result.Error _ -> -1
    assert (Maybe.get (Channel.recv udp_ch) == 9 && ureply_len == 9)
    let! uquiet = Net.recv_from ua 64 (Maybe.Some 25)
    match uquiet with
    | Result.Error err -> assert (str (Net.error_kind err) == "TimedOut")
    | Result.Ok _ -> assert false
    let! _cu1 = Net.close_udp ua
    let! _cu2 = Net.close_udp ub

    // 3. Large stream write backpressure on tzroutines (1 MiB) + 64 concurrent echo clients + 16 concurrent closes
    let! b_res = Net.bind (Maybe.get (Net.parse_address (ref "127.0.0.1:0")))
    let listener = Result.get b_res
    let addr = Net.local_addr listener
    let big_ch: Channel<i64> = Channel.make 1
    let big_out = Channel.share big_ch
    tzroutine {
        let! acc = Net.accept listener (Maybe.Some 5000)
        let s = Result.get acc
        let mut got = 0
        while got < 1048576 do
            let! r = Net.read s 16384 (Maybe.Some 5000)
            let b = Result.get r
            assert (b.length > 0)
            got = got + b.length
        let! _c = Net.close s
        Channel.send big_out got
    }
    tzroutine {
        let! conn = Net.connect addr (Maybe.Some 5000)
        let s = Result.get conn
        for _k in 0 ..< 16 do
            let chunk = Array.init 65536 (\\i -> (i % 251) as ubyte)
            let! w = Net.write s chunk (Maybe.Some 5000)
            assert (Result.is_ok (ref w))
        let! _c = Net.close s
    }
    assert (Maybe.get (Channel.recv big_ch) == 1048576)

    // 4. 16 concurrent close-while-waiting streams (keep peer handles open until every reader reports closed)
    let cl_ch: Channel<i64> = Channel.make 16
    let mut cl_peers: Vec<Net.TcpStream> = Vec.with_cap 16
    let mut cl_servers: Vec<Net.TcpStream> = Vec.with_cap 16
    for _i in 0 ..< 16 do
        let! c_res = Net.connect addr (Maybe.Some 5000)
        let c = Result.get c_res
        let! a_res = Net.accept listener (Maybe.Some 5000)
        let s = Result.get a_res
        Vec.push_mut c (ref mut cl_peers)
        Vec.push_mut s (ref mut cl_servers)
        let out = Channel.share cl_ch
        tzroutine {
            let! r = Net.read s 16 (Maybe.Some 5000)
            Channel.send out (match r with
                | Result.Error err -> match err.kind with
                    | Os.InvalidInput -> 1
                    | _ -> 0
                | Result.Ok _ -> 0)
        }
    Time.sleep (15 * Time.millisecond())
    for i in 0 ..< 16 do
        let! _cs = Net.close cl_servers[i]
    let mut closed_ok = 0
    for _i in 0 ..< 16 do
        closed_ok = closed_ok + Maybe.get (Channel.recv cl_ch)
    for i in 0 ..< 16 do
        let! _cc = Net.close cl_peers[i]
    assert (closed_ok == 16)
    let! _cl = Net.close_listener listener
    do! IO.puts "pr21-matrix-ok"
    0
`);
    const netpollModes = process.platform === "linux" ? [{}, { TSUZURI_NETPOLL: "epoll" }] : [{}];
    for (const optimization of optimizations) {
      const mExe = build(pr21Project, optimization);
      for (const extraEnv of netpollModes) {
        for (const procs of ["1", "4"]) {
          const outcome = execute(mExe, [], { env: { ...process.env, TSUZURI_MAXPROCS: procs, ...extraEnv } });
          assert.equal(outcome.stdout.replace(/\r\n/g, "\n"), "pr21-matrix-ok\n", `pr21 ${optimization} ${procs} ${JSON.stringify(extraEnv)}`);
        }
      }
    }
    // G83: two tzroutines read one stream without a time limit. The netpoller takes one wait for a direction of a
    // socket, so the second read waits in poll (on its thread, whose P goes to others), and the close ends both. A
    // runtime whose close does not end the poll never prints, and the run is killed after a minute.
    const g83Project = join(root, "g83-second-waiter");
    mkdirSync(g83Project, { recursive: true });
    writeFileSync(join(g83Project, "Main.tz"), `def main :: unit -> i32 = \\() ->
    let! bound = Net.bind (Maybe.get (Net.parse_address (ref "127.0.0.1:0")))
    let listener = Result.get bound
    let! connected = Net.connect (Net.local_addr listener) (Maybe.Some 5000)
    let peer = Result.get connected
    let! accepted = Net.accept listener (Maybe.Some 5000)
    let stream = Result.get accepted
    let closed: Channel<i64> = Channel.make 2
    for _i in 0 ..< 2 do
        let out = Channel.share closed
        tzroutine {
            let! got = Net.read stream 16 Maybe.None
            Channel.send out (match got with
                | Result.Error err -> match err.kind with
                    | Os.InvalidInput -> 1
                    | _ -> 0
                | Result.Ok _ -> 0)
        }
    Time.sleep (50 * Time.millisecond())
    let! _cs = Net.close stream
    let mut ended = 0
    for _i in 0 ..< 2 do
        ended = ended + Maybe.get (Channel.recv closed)
    let! _cp = Net.close peer
    let! _cl = Net.close_listener listener
    do! IO.puts $"reads that the close ended: {ended}"
    0
`);
    for (const optimization of optimizations) {
      const waitersExe = build(g83Project, optimization);
      for (const extraEnv of netpollModes) {
        for (const procs of ["1", "4"]) {
          const outcome = execute(waitersExe, [], { timeout: 60_000, env: { ...process.env, TSUZURI_MAXPROCS: procs, ...extraEnv } });
          assert.equal(outcome.stdout.replace(/\r\n/g, "\n"), "reads that the close ended: 2\n", `g83 ${optimization} ${procs} ${JSON.stringify(extraEnv)}`);
        }
      }
    }
    console.log("Net tzroutines: a close ends two reads of one stream, one in the netpoller and one in poll, with 1 and 4 Ps at -O0 and -O3");
    // G82: a close waits for the calls that are inside a system call on its socket. Forty times, a tzroutine sends a
    // file on a stream (its system call is one that gives the P away), another writes to the stream, a third reads
    // what arrives at the peer, and the main tzroutine closes the stream in the middle. With one P the close must
    // let its P go while it waits, and the send_file must leave its count without a P: a runtime that does neither
    // stops here, and the run is killed after two minutes.
    const g82Project = join(root, "g82-close-during-calls");
    const g82Files = join(root, "g82-files");
    mkdirSync(g82Project, { recursive: true });
    mkdirSync(g82Files, { recursive: true });
    writeFileSync(join(g82Files, "data.bin"), Buffer.alloc(1048576, 7));
    writeFileSync(join(g82Project, "Main.tz"), `def main :: Array<string> -> i32 = \\args ->
    let size = 1048576
    let! bound = Net.bind (Maybe.get (Net.parse_address (ref "127.0.0.1:0")))
    let listener = Result.get bound
    let! opened = File.open $"{args[0]}/data.bin" File.Read
    let file = Result.get opened
    let ended: Channel<i64> = Channel.make 3
    let mut total = 0
    for _round in 0 ..< 40 do
        let! connected = Net.connect (Net.local_addr listener) (Maybe.Some 5000)
        let peer = Result.get connected
        let! accepted = Net.accept listener (Maybe.Some 5000)
        let stream = Result.get accepted
        let sent_out = Channel.share ended
        tzroutine {
            let mut sends = 0
            while Result.is_ok (ref (Net.send_file stream file 0 size Maybe.None)) do
                sends = sends + 1
            Channel.send sent_out 1
        }
        let written_out = Channel.share ended
        tzroutine {
            let chunk = Array.init 4096 (\\at -> (at % 251) as ubyte)
            let mut writes = 0
            while Result.is_ok (ref (Net.write_slice stream (ref chunk) Maybe.None)) do
                writes = writes + 1
            Channel.send written_out 1
        }
        let drained_out = Channel.share ended
        tzroutine {
            let mut buffer = Array.init 65536 (\\_ -> 0ubyte)
            let mut open = true
            while open do
                match Net.read_into peer (ref mut buffer[0..]) Maybe.None with
                | Result.Ok count -> open = count > 0
                | Result.Error _ -> open = false
            Channel.send drained_out 1
        }
        Time.sleep (Time.millisecond())
        let! _closed = Net.close stream
        for _call in 0 ..< 3 do
            total = total + Maybe.get (Channel.recv ended)
        let! _closed_peer = Net.close peer
    let! _closed_file = File.close file
    let! _closed_listener = Net.close_listener listener
    do! IO.puts $"calls that a close of their stream ended: {total}"
    0
`);
    for (const optimization of optimizations) {
      const closesExe = build(g82Project, optimization);
      for (const extraEnv of netpollModes) {
        for (const procs of ["1", "4"]) {
          const outcome = execute(closesExe, [g82Files.replace(/\\/g, "/")], { timeout: 120_000, env: { ...process.env, TSUZURI_MAXPROCS: procs, ...extraEnv } });
          assert.equal(outcome.stdout.replace(/\r\n/g, "\n"), "calls that a close of their stream ended: 120\n", `g82 ${optimization} ${procs} ${JSON.stringify(extraEnv)}`);
        }
      }
    }
    console.log("Net tzroutines: forty closes of a stream in the middle of a send_file, a write and a read end all three, with 1 and 4 Ps at -O0 and -O3");
    // GC22: two tzroutines wait on the same socket and direction (TCP read, UDP recv_from, Unix accept).
    // Each must observe its own byte/datagram/connection rather than stranding on a consumed edge.
    const gc22Project = join(root, "gc22-shared-socket");
    mkdirSync(gc22Project, { recursive: true });
    writeFileSync(join(gc22Project, "Main.tz"), `def main :: Array<string> -> i32 = \\args ->
    let rounds = 20000
    // 1. Two TCP readers reading 1 byte each while peer writes 2 bytes at once.
    let! bound = Net.bind (Maybe.get (Net.parse_address (ref "127.0.0.1:0")))
    let listener = Result.get bound
    let! connected = Net.connect (Net.local_addr listener) Maybe.None
    let! accepted = Net.accept listener Maybe.None
    let peer = Result.get connected
    let stream = Result.get accepted
    let results: Channel<bool> = Channel.make 2
    let mut tcp_good = true
    let mut r = 0
    while tcp_good && r < rounds do
        r = r + 1
        for _k in 0 ..< 2 do
            let mine = Channel.share results
            tzroutine {
                let! byte = Net.read stream 1 (Maybe.Some 3000)
                Channel.send mine (Result.is_ok (ref byte))
            }
        let! _sent = Net.write peer [1ubyte, 2ubyte] Maybe.None
        for _k in 0 ..< 2 do
            tcp_good = Maybe.or false (Channel.recv results) && tcp_good
    let! _cs = Net.close stream
    let! _cp = Net.close peer
    let! _cl = Net.close_listener listener

    // 2. Two UDP receivers while peer sends 2 datagrams.
    let any_udp = Maybe.get (Net.parse_address (ref "127.0.0.1:0"))
    let! rx_res = Net.bind_udp any_udp
    let! tx_res = Net.bind_udp any_udp
    let rx = Result.get rx_res
    let tx = Result.get tx_res
    let rx_addr = Net.udp_local_addr rx
    let mut udp_good = true
    r = 0
    while udp_good && r < rounds do
        r = r + 1
        for _k in 0 ..< 2 do
            let mine = Channel.share results
            tzroutine {
                let! dgram = Net.recv_from rx 16 (Maybe.Some 3000)
                Channel.send mine (Result.is_ok (ref dgram))
            }
        let! _s1 = Net.send_to tx [1ubyte] rx_addr
        let! _s2 = Net.send_to tx [2ubyte] rx_addr
        for _k in 0 ..< 2 do
            udp_good = Maybe.or false (Channel.recv results) && udp_good
    let! _crx = Net.close_udp rx
    let! _ctx = Net.close_udp tx

    // 3. Two accept_unix waiters while two connectors connect concurrently.
    let! _rm0 = File.rm $"{args[0]}"
    let! ul_res = Net.bind_unix $"{args[0]}"
    let ul = Result.get ul_res
    let mut unix_good = true
    r = 0
    while unix_good && r < rounds do
        r = r + 1
        let ready_acc: Channel<bool> = Channel.make 2
        for _k in 0 ..< 2 do
            let mine = Channel.share ready_acc
            tzroutine {
                let! acc = Net.accept_unix ul (Maybe.Some 3000)
                match acc with
                | Result.Ok s ->
                    let! _c = Net.close_unix s
                    Channel.send mine true
                | Result.Error _ -> Channel.send mine false
            }
        let ready_conn: Channel<bool> = Channel.make 2
        let done_gate: Channel<unit> = Channel.make 0
        for _k in 0 ..< 2 do
            let mine = Channel.share ready_conn
            let gate = Channel.share done_gate
            let p = $"{args[0]}"
            tzroutine {
                let! conn = Net.connect_unix p (Maybe.Some 3000)
                match conn with
                | Result.Ok s ->
                    let _ = Channel.recv gate
                    let! _c = Net.close_unix s
                    Channel.send mine true
                | Result.Error _ -> Channel.send mine false
            }
        for _k in 0 ..< 2 do
            unix_good = Maybe.or false (Channel.recv ready_acc) && unix_good
        Channel.close done_gate
        for _k in 0 ..< 2 do
            unix_good = Maybe.or false (Channel.recv ready_conn) && unix_good
    let! _cul = Net.close_unix_listener ul
    let! _rm1 = File.rm $"{args[0]}"
    do! IO.puts $"gc22: tcp={tcp_good} udp={udp_good} unix={unix_good}"
    if tcp_good && udp_good && unix_good then 0 else 1
`);
    for (const optimization of optimizations) {
      const gc22Exe = build(gc22Project, optimization);
      for (const extraEnv of netpollModes) {
        for (const procs of ["1", "4"]) {
          const sock = join(root, `gc22-${optimization === "-O0" ? "0" : "3"}-${procs}.s`);
          rmSync(sock, { force: true });
          const outcome = execute(gc22Exe, [sock], { timeout: 180_000, env: { ...process.env, TSUZURI_MAXPROCS: procs, ...extraEnv } });
          rmSync(sock, { force: true });
          assert.equal(outcome.stdout.replace(/\r\n/g, "\n"), "gc22: tcp=true udp=true unix=true\n", `gc22 ${optimization} ${procs} ${JSON.stringify(extraEnv)}`);
        }
      }
    }
    console.log("Net tzroutines: shared TCP read, UDP recv_from, and Unix accept keep readiness for every waiter (20,000 rounds each)");
    if (process.platform === "linux") {
      // Also run net_tzroutine and pr26-keepalive under explicit TSUZURI_NETPOLL=epoll fallback on Linux.
      const tzExe = build(project, "-O3");
      const outTz = execute(tzExe, [], { env: { ...process.env, TSUZURI_MAXPROCS: "4", TSUZURI_NETPOLL: "epoll" } });
      assert.equal(outTz.stdout.replace(/\r\n/g, "\n"), "echoes: 100\nread: TimedOut, others ran: true\nread across a close: closed\n");
      keepalive("-O3", { TSUZURI_MAXPROCS: "4", TSUZURI_NETPOLL: "epoll" });
    }
    console.log("Net tzroutines: an echo server with a tzroutine per connection and 100 clients, a read timeout, PR26 Keep-Alive/pipelined/half-close, and PR21 IOCP/io_uring matrix passed with 1 and 4 Ps at -O0 and -O3");
  }

  // The socket cases that run on every platform, Windows too, whose runtime skips a connection reset before the accept and
  // turns off the report of a datagram sent to a closed port (the block "sockets" needs POSIX descriptors).
  if (wanted("portable")) {
    const project = fixture("net_portable");
    const v6Server = await listen(() => {}, "::1").then(server => server, () => undefined);
    if (v6Server) await stop(v6Server);
    // E26: the file that `send_file` sends, 16 MiB and 123 bytes of a pattern that the receiving side checks.
    const e26Files = join(root, "e26-files");
    mkdirSync(e26Files, { recursive: true });
    const e26Size = 16777216 + 123;
    const e26Data = Buffer.alloc(e26Size);
    for (let index = 0; index < e26Size; index++) e26Data[index] = (index * 31 + Math.floor(index / 256) * 7 + Math.floor(index / 65536)) % 251;
    writeFileSync(join(e26Files, "data.bin"), e26Data);
    writeFileSync(join(e26Files, "empty.bin"), "");
    writeFileSync(join(e26Files, "other.bin"), Buffer.alloc(e26Size, 255));
    const e26Directory = e26Files.replace(/\\/g, "/");
    const e26Sum = (from, count) => e26Data.subarray(from, from + count).reduce((total, byte) => total + byte, 0);

    for (const optimization of optimizations) {
      const exe = build(project, optimization);

      // The echo of 1024 bytes over IPv4 and IPv6: the addresses, the half-close, the end of the stream, and the stale handle.
      for (const host of ["127.0.0.1", "::1"]) {
        if (host === "::1" && !v6Server) continue;
        const received = [];
        const server = await listen(socket => {
          socket.on("data", data => { received.push(data); socket.write(data); });
          socket.on("end", () => socket.end());
          socket.on("error", () => {});
        }, host);
        const result = await run(exe, "echo", server.address().port, host);
        assert.equal(result.status, 0, result.stderr);
        assert.equal(result.signal, null);
        assert.deepEqual(result.lines, ["peer=true local_port=true", "ok", `1024 ${patternSum(1024)}`, "ok rest=0 0", `ok stale=${stale}`]);
        assert.deepEqual(Buffer.concat(received), pattern(1024));
        await stop(server);
      }

      // The program accepts a connection of the Node client, answers, and both sides end.
      {
        let client;
        let reply = "";
        let ended = false;
        const result = await run(exe, "server", 0, "127.0.0.1", line => {
          const found = /^port=(\d+)$/.exec(line);
          if (!found) return;
          client = net.connect({ host: "127.0.0.1", port: Number(found[1]) }, () => client.write("hello\n"));
          client.on("data", data => { reply += data; });
          client.on("end", () => { ended = true; });
          client.on("error", () => {});
        });
        await closed(client);
        assert.equal(result.status, 0, result.stderr);
        assert.equal(reply, "HELLO\n");
        assert.ok(ended, "the shutdown of the write side reached the peer as the end of the stream");
        const port = /^port=(\d+)$/.exec(result.lines[0])[1];
        assert.deepEqual(result.lines, [`port=${port}`, "got=6 542", "ok ok", "rest=0 0", "ok ok"]);
      }

      // A connection that its peer resets before the accept takes it is no failure of the accept (Windows reports it from accept as
      // WSAECONNRESET, macOS drops it, Linux hands it over and fails its first read): the next connection is accepted. The peer makes
      // a connection and resets it, makes a good one, and only then sends a datagram to the gate socket that the program waits on
      // before it accepts, so the connection is reset before the accept in every run.
      {
        let peer;
        const result = await run(exe, "accept_reset", 0, "127.0.0.1", line => {
          const found = /^ports=(\d+) (\d+)$/.exec(line);
          if (found) peer = resetThenGood(Number(found[1]), Number(found[2]));
        });
        const good = await peer;
        good.destroy();
        assert.equal(result.status, 0, result.stderr);
        assert.match(result.lines[0], /^ports=\d+ \d+$/);
        assert.deepEqual(result.lines.slice(1), ["gate: datagram:2", "accept: ok read:4"]);
      }

      // Timeouts are for the whole operation and leave the socket good.
      const timedOut = failure("TimedOut", "Other", errno.ETIMEDOUT);
      assert.deepEqual((await run(exe, "timeouts")).lines, [`read: ${timedOut}`, `accept: ${timedOut}`, "late: 7 1", "closed"]);
      assert.deepEqual((await run(exe, "validate")).lines, [...Array(7).fill(invalid), "ok", invalid, "closed"]);

      // The peer sends three bytes and ends.
      {
        const server = await listen(socket => { socket.on("error", () => {}); socket.end("abc"); });
        const result = await run(exe, "eof", server.address().port);
        assert.deepEqual(result.lines, ["3 294", "again: read:0 read:0", "ok"]);
        await stop(server);
      }

      // A port that nothing listens on.
      {
        const server = await listen(() => {});
        const port = server.address().port;
        await stop(server);
        const result = await run(exe, "refused", port);
        assert.deepEqual(result.lines, [failure("ConnectionRefused", "Other", errno.ECONNREFUSED)]);
      }

      // A big write waits for room again and again while the peer reads slowly; the peer gets every byte of it.
      {
        let total = 0;
        let sum = 0;
        let finished;
        const everything = new Promise(resolveAll => { finished = resolveAll; });
        const server = await listen(socket => {
          socket.pause();
          socket.on("data", chunk => { total += chunk.length; for (const byte of chunk) sum += byte; if (total === 8388608) finished(); });
          socket.on("error", () => {});
          setTimeout(() => socket.resume(), 200);
        });
        const result = await run(exe, "bigwrite", server.address().port);
        assert.deepEqual(result.lines, ["write: ok ok"]);
        await everything;
        assert.equal(total, 8388608);
        assert.equal(sum, patternSum(8388608));
        await stop(server);
      }

      // A read in pieces of 64 KiB.
      {
        const server = await listen(socket => { socket.on("error", () => {}); socket.end(pattern(3145728)); });
        const result = await run(exe, "bigread", server.address().port);
        assert.deepEqual(result.lines, [`read: 3145728 ${patternSum(3145728)} ok`]);
        await stop(server);
      }

      // Datagrams, a half-close, and every operation on a closed handle: no peer is needed.
      assert.deepEqual((await run(exe, "udp")).lines, [
        "exchange: 31 1", `quiet: ${timedOut}`, `vanished: ${timedOut}`, `truncated: ${failure("Unclassified", "InvalidInput", errno.EMSGSIZE)} then datagram:2 then datagram:0`, `closed: ok ok ${stale}`,
      ]);
      assert.deepEqual((await run(exe, "shutdown")).lines, [`ok read:0 ok read:3 ${failure("ConnectionReset", "Other", errno.EPIPE)}`, "closed"]);
      assert.deepEqual((await run(exe, "stale")).lines, Array(9).fill(stale));
      assert.deepEqual((await run(exe, "buffer_io")).lines, [
        "nodelay: ok true ok false",
        `io: count:0 ok ok 128 ${128 * 127 / 2} ${timedOut} ok count:0`,
        `${stale} | ${stale} | ${stale} | ${stale} | ${stale}`,
      ]);
      const interrupted = failure("Unclassified", "Interrupted", 0);
      assert.deepEqual((await run(exe, "e25")).lines, [
        `backlog: 1024 false true | ${invalid} | ${invalid}`,
        `keepalive: ok ok ok | ${invalid} | ${invalid} | ${stale}`,
        `ctx: ${interrupted} | ${interrupted} | ${interrupted} | ok 2 ok count:2 ${timedOut} ok 2`,
      ]);
      const unixSockPath = join(root, `u${optimization === "-O0" ? "0" : "3"}.s`);
      rmSync(unixSockPath, { force: true });
      assert.deepEqual((await run(exe, "e23", 0, unixSockPath)).lines, [
        "vec: ok ok ok ok 10 300",
        `unix-err: ${invalid} | ${invalid} | ${invalid} | ${invalid} | ${invalid} | true | true`,
        `unix-ok: AddressInUse ${interrupted} ok 6 ok ok ok ok ok 54 ok count:0 77`,
      ]);
      rmSync(unixSockPath, { force: true });
      assert.deepEqual((await run(exe, "e26", 0, e26Directory)).lines, [
        `tcp: count:400 400 ${e26Sum(100, 400)} ${stale}`,
        `unix: count:300 300 ${e26Sum(70000, 300)} InvalidInput`,
      ]);
    }

    // E23: scatter-gather `write_vectored` (> IOV_MAX = 1200 chunks, 4 MiB multi-chunk partial-write saturation,
    // and peer-disconnect SIGPIPE suppression -> ConnectionReset) + AF_UNIX concurrent TZ08 wait/close.
    let e23Portable = join(root, "e23-portable");
    mkdirSync(e23Portable, { recursive: true });
    writeFileSync(join(e23Portable, "Main.tz"), `def main :: Array<string> -> i32 = \\args ->
    let loopback = Maybe.get (Net.parse_address "127.0.0.1:0")

    // 1. > IOV_MAX (1200 chunks, mixed with empty slices)
    let! bound = Net.bind loopback
    let listener = Result.get bound
    let! c_res = Net.connect (Net.local_addr listener) (Maybe.Some 5000)
    let client = Result.get c_res
    let! s_res = Net.accept listener (Maybe.Some 5000)
    let server = Result.get s_res
    let unit_a = [3ubyte, 5ubyte]
    let unit_empty: [ubyte] = []
    let mut expected_bytes = 0
    let mut many_vec: Vec<ref [ubyte]> = Vec.with_cap 1200
    for i in 0 ..< 1200 do
        if i % 5 == 0 then Vec.push_mut (ref unit_empty) (ref mut many_vec)
        else
            Vec.push_mut (ref unit_a) (ref mut many_vec)
            expected_bytes = expected_bytes + 2
    let wg_many = WaitGroup.create ()
    let many_sum = Arc.new (Atomic.create 0)
    let sum_ref = Arc.share (ref many_sum)
    WaitGroup.go (ref wg_many) (Owned.function (\\() ->
        let mut buf = Array.init 512 (\\_ -> 0ubyte)
        let mut total = 0
        let mut acc = 0
        while total < expected_bytes do
            match Net.read_into server (ref mut buf[0..]) (Maybe.Some 10000) with
            | Result.Ok n ->
                assert (n > 0)
                for k in 0 ..< n do acc = acc + (buf[k] as i64)
                total = total + n
            | Result.Error _ -> assert false
        Atomic.store (Arc.get (ref sum_ref)) acc))
    assert (Result.is_ok (ref (Net.write_vectored client (Vec.as_slice (ref many_vec)) (Maybe.Some 10000))))
    WaitGroup.wait (ref wg_many)
    assert (Atomic.load (Arc.get (ref many_sum)) == (expected_bytes / 2) * 8)

    // 2. 4 MiB across 8 * 512 KiB chunks with slow reader (forces kernel send-buffer saturation & partial resume)
    let half_mib = Array.init 524288 (\\i -> ((i % 251) + 1) as ubyte)
    let mut one_sum = 0
    for i in 0 ..< 524288 do one_sum = one_sum + (half_mib[i] as i64)
    let big_chunks = [ref half_mib, ref half_mib, ref half_mib, ref half_mib, ref half_mib, ref half_mib, ref half_mib, ref half_mib]
    let wg_big = WaitGroup.create ()
    let big_got = Arc.new (Atomic.create 0)
    let big_ref = Arc.share (ref big_got)
    WaitGroup.go (ref wg_big) (Owned.function (\\() ->
        Time.sleep (30 * Time.millisecond())
        let mut rbuf = Array.init 65536 (\\_ -> 0ubyte)
        let mut rem = 4194304
        let mut acc = 0
        while rem > 0 do
            match Net.read_into server (ref mut rbuf[0..]) (Maybe.Some 15000) with
            | Result.Ok n ->
                assert (n > 0)
                for k in 0 ..< n do acc = acc + (rbuf[k] as i64)
                rem = rem - n
            | Result.Error _ -> assert false
        Atomic.store (Arc.get (ref big_ref)) acc))
    assert (Result.is_ok (ref (Net.write_vectored client (ref big_chunks) (Maybe.Some 15000))))
    WaitGroup.wait (ref wg_big)
    assert (Atomic.load (Arc.get (ref big_got)) == one_sum * 8)

    // 3. Disconnected peer: write_vectored must NEVER trigger SIGPIPE and must return ConnectionReset!
    let! _ = Net.close server
    let mut reset_seen = false
    let mut tries = 0
    while !reset_seen && tries < 64 do
        match Net.write_vectored client (ref big_chunks) (Maybe.Some 5000) with
        | Result.Error e ->
            assert (Net.error_kind e == Net.ConnectionReset)
            reset_seen = true
        | Result.Ok _ -> tries = tries + 1
    assert reset_seen
    let! _ = Net.close client
    let! _ = Net.close_listener listener

    // 4. AF_UNIX TZ08 concurrent close wakeup + stale socket ConnectionRefused
    let! _ = File.rm $"{args[0]}"
    let! ul_res = Net.bind_unix $"{args[0]}"
    let ul = Result.get ul_res
    let! uc_res = Net.connect_unix $"{args[0]}" (Maybe.Some 5000)
    let uc = Result.get uc_res
    let! us_res = Net.accept_unix ul (Maybe.Some 5000)
    let us = Result.get us_res
    let u_ready: Channel<unit> = Channel.make 1
    let u_ready_tx = Channel.share u_ready
    let u_closed: Channel<bool> = Channel.make 1
    let u_closed_tx = Channel.share u_closed
    tzroutine {
        let mut b = [0ubyte, 0ubyte, 0ubyte, 0ubyte]
        Channel.send u_ready_tx ()
        match Net.read_into_unix us (ref mut b[0..]) (Maybe.Some 5000) with
        | Result.Error e ->
            match e.kind with
            | Os.InvalidInput -> Channel.send u_closed_tx (e.code != 0i32)
            | _ -> Channel.send u_closed_tx false
        | Result.Ok _ -> Channel.send u_closed_tx false
    }
    let _ = Channel.recv u_ready
    Time.sleep (15 * Time.millisecond())
    let! _ = Net.close_unix us
    assert (Maybe.get (Channel.recv u_closed))
    let! _ = Net.close_unix uc
    let! _ = Net.close_unix_listener ul
    // Stale socket file still on disk -> ConnectionRefused!
    let! stale_conn = Net.connect_unix $"{args[0]}" (Maybe.Some 1000)
    match stale_conn with
    | Result.Error e -> assert (Net.error_kind e == Net.ConnectionRefused)
    | Result.Ok _ -> assert false
    let! _ = File.rm $"{args[0]}"
    do! IO.puts "e23-portable-ok"
    0
`);
    for (const optimization of optimizations) {
      const e23Exe = build(e23Portable, optimization);
      const sock = join(root, `p${optimization === "-O0" ? "0" : "3"}.s`);
      rmSync(sock, { force: true });
      const outcome = execute(e23Exe, [sock]);
      rmSync(sock, { force: true });
      assert.equal(outcome.stdout.replace(/\r\n/g, "\n"), "e23-portable-ok\n", `e23 portable ${optimization}: ${outcome.stdout}\n${outcome.stderr}`);
    }

    // E26: `send_file` moves a file to a stream inside the system (sendfile, TransmitFile) or through the runtime's buffer.
    // The program checks the file that Node wrote above byte by byte on the receiving side: nothing to send (an empty file, a count of 0, an offset at the end), a range from the middle 50 times with no
    // heap allocation and with the position of the handle unmoved, a count past the end, the whole file to a late reader,
    // eight tzroutines that send eight ranges of one handle at once, the refused arguments and handles, a deadline, a close
    // by another tzroutine, a File.close and the open of another file during a send (the pattern never has the byte 255 that
    // fills that file), a peer that is gone (ConnectionReset, never SIGPIPE), a Unix stream, and on POSIX a device that
    // the system does not send by itself and the pipe that is this child's standard input.
    // A trap of the program says nothing, so every stage names itself on the standard error before it runs, and a
    // result that is not the expected one is written there too: the failure message below carries both.
    const e26Portable = join(root, "e26-portable");
    mkdirSync(e26Portable, { recursive: true });
    writeFileSync(join(e26Portable, "Main.tz"), `def pat :: own i64 -> ubyte
fn pat i = ((i * 31 + (i / 256) * 7 + (i / 65536)) % 251) as ubyte

def is_invalid :: own Os.Error -> bool
fn is_invalid err =
    match err.kind with
    | Os.InvalidInput -> true
    | _ ->
        Debug.print (ref $"e26: error {err.code} is not InvalidInput")
        false

def sent_is :: own Result<i64, Os.Error> -> own i64 -> bool
fn sent_is result expected =
    match result with
    | Result.Ok sent ->
        if sent != expected then Debug.print (ref $"e26: sent {sent} of {expected}")
        sent == expected
    | Result.Error err ->
        Debug.print (ref $"e26: error {err.code} for {expected}")
        false

// Reads exactly count bytes and compares each with the byte of the file from offset onwards.
def expect_range :: own Net.TcpStream -> own i64 -> own i64 -> bool
fn expect_range stream offset count =
    let mut buffer = Array.init 65536 (\\_ -> 0ubyte)
    let mut got = 0
    let mut good = true
    while good && got < count do
        let room = if count - got < 65536 then count - got else 65536
        match Net.read_into stream (ref mut buffer[0..<room]) (Maybe.Some 30000) with
        | Result.Ok n ->
            if n == 0 then good = false
            else
                for k in 0 ..< n do
                    if buffer[k] != pat (offset + got + k) then good = false
                got = got + n
        | Result.Error _ -> good = false
    good

def main :: Array<string> -> i32 = \\args ->
    let is_windows = args[1] == "win32"
    let size = 16777216 + 123
    let loopback = Maybe.get (Net.parse_address "127.0.0.1:0")
    let! bound = Net.bind loopback
    let listener = Result.get bound
    let! c_res = Net.connect (Net.local_addr listener) (Maybe.Some 5000)
    let client = Result.get c_res
    let! s_res = Net.accept listener (Maybe.Some 5000)
    let server = Result.get s_res
    let! opened = File.open $"{args[0]}/data.bin" File.Read
    let file = Result.get opened
    let! opened_empty = File.open $"{args[0]}/empty.bin" File.Read
    let empty = Result.get opened_empty

    Debug.print (ref "e26: stage 1")
    // 1. Nothing to send: an empty file, a count of 0, and an offset at and past the end.
    assert (sent_is (Net.send_file client empty 0 100 (Maybe.Some 5000)) 0)
    assert (sent_is (Net.send_file client file 0 0 (Maybe.Some 5000)) 0)
    assert (sent_is (Net.send_file client file size 10 (Maybe.Some 5000)) 0)
    assert (sent_is (Net.send_file client file (size + 1000) 10 Maybe.None) 0)

    Debug.print (ref "e26: stage 2")
    // 2. A range from the middle (bytes 100 to 499), 50 times, without a heap allocation; the position of the
    //    handle stays at the start of the file all the while.
    let mut check = Array.init 4096 (\\_ -> 0ubyte)
    let snap = Alloc.snapshot ()
    for _round in 0 ..< 50 do
        assert (sent_is (Net.send_file client file 100 400 (Maybe.Some 5000)) 400)
        let mut got = 0
        while got < 400 do
            match Net.read_into server (ref mut check[got..<400]) (Maybe.Some 5000) with
            | Result.Ok n ->
                assert (n > 0)
                got = got + n
            | Result.Error _ -> assert false
        for k in 0 ..< 400 do assert (check[k] == pat (100 + k))
    let used = Alloc.since snap
    assert (used.allocs == 0 && used.bytes == 0)
    match File.read_into file (ref mut check[0..<1000]) with
    | Result.Ok n ->
        assert (n > 0)
        for k in 0 ..< n do assert (check[k] == pat k)
    | Result.Error _ -> assert false
    assert (sent_is (Net.send_file client file 100 400 (Maybe.Some 5000)) 400)
    assert (expect_range server 100 400)

    Debug.print (ref "e26: stage 3")
    // 3. A count past the end of the file sends what the file has.
    assert (sent_is (Net.send_file client file (size - 1000) 1099511627776 (Maybe.Some 5000)) 1000)
    assert (expect_range server (size - 1000) 1000)
    assert (sent_is (Net.send_file client file (size - 7) 9223372036854775807 Maybe.None) 7)
    assert (expect_range server (size - 7) 7)

    Debug.print (ref "e26: stage 4")
    // 4. The whole file (16 MiB and 123 bytes) to a reader that starts late: the socket fills again and again.
    let wg_all = WaitGroup.create ()
    let all_good = Arc.new (Atomic.create 0)
    let all_ref = Arc.share (ref all_good)
    WaitGroup.go (ref wg_all) (Owned.function (\\() ->
        Time.sleep (30 * Time.millisecond())
        if expect_range server 0 size then Atomic.store (Arc.get (ref all_ref)) 1))
    assert (sent_is (Net.send_file client file 0 size (Maybe.Some 60000)) size)
    WaitGroup.wait (ref wg_all)
    assert (Atomic.load (Arc.get (ref all_good)) == 1)

    Debug.print (ref "e26: stage 5")
    // 5. Eight tzroutines send eight different ranges of the one handle at once, each on a connection of its own.
    let wg = WaitGroup.create ()
    let good = Arc.new (Atomic.create 0)
    for i in 0 ..< 8 do
        let! pc = Net.connect (Net.local_addr listener) (Maybe.Some 5000)
        let! ps = Net.accept listener (Maybe.Some 5000)
        let out = Result.get pc
        let into = Result.get ps
        let offset = i * 1048576 + i * 37
        let count = 3145728 + i
        let sender_good = Arc.share (ref good)
        let reader_good = Arc.share (ref good)
        WaitGroup.go (ref wg) (Owned.function (\\() ->
            if sent_is (Net.send_file out file offset count (Maybe.Some 60000)) count then
                let _ = Atomic.fetch_add (Arc.get (ref sender_good)) 1
                ()
            let! _ = Net.close out
            ()))
        WaitGroup.go (ref wg) (Owned.function (\\() ->
            if expect_range into offset count then
                let _ = Atomic.fetch_add (Arc.get (ref reader_good)) 1
                ()
            let! _ = Net.close into
            ()))
    WaitGroup.wait (ref wg)
    assert (Atomic.load (Arc.get (ref good)) == 16)

    Debug.print (ref "e26: stage 6")
    // 6. The arguments and the handles that are refused before anything is sent.
    match Net.send_file client file (-1) 10 (Maybe.Some 5000) with | Result.Error e -> assert (is_invalid e && e.code == 0i32) | Result.Ok _ -> assert false
    match Net.send_file client file 0 (-1) (Maybe.Some 5000) with | Result.Error e -> assert (is_invalid e && e.code == 0i32) | Result.Ok _ -> assert false
    match Net.send_file client file 0 10 (Maybe.Some 0) with | Result.Error e -> assert (is_invalid e && e.code == 0i32) | Result.Ok _ -> assert false
    let! w_opened = File.open $"{args[0]}/out.bin" File.Write
    let write_only = Result.get w_opened
    match Net.send_file client write_only 0 10 (Maybe.Some 5000) with | Result.Error e -> assert (is_invalid e) | Result.Ok _ -> assert false
    match Net.send_file client write_only 0 0 (Maybe.Some 5000) with | Result.Error e -> assert (is_invalid e) | Result.Ok _ -> assert false
    let! _ = File.close write_only
    match Net.send_file client write_only 0 10 (Maybe.Some 5000) with | Result.Error e -> assert (is_invalid e) | Result.Ok _ -> assert false
    let! _ = File.close empty
    match Net.send_file client empty 0 10 (Maybe.Some 5000) with | Result.Error e -> assert (is_invalid e) | Result.Ok _ -> assert false

    Debug.print (ref "e26: stage 7")
    // 7. A peer that does not read: the timeout of the whole call passes, and the stream is still there to close.
    //    On Windows the request that the deadline cancelled has aborted the connection, and a later send says so.
    let! tc = Net.connect (Net.local_addr listener) (Maybe.Some 5000)
    let! ts = Net.accept listener (Maybe.Some 5000)
    let stuck = Result.get tc
    let idle = Result.get ts
    match Net.send_file stuck file 0 size (Maybe.Some 200) with
    | Result.Error e ->
        if Net.error_kind e != Net.TimedOut then Debug.print (ref $"e26: error {e.code} is not TimedOut")
        assert (Net.error_kind e == Net.TimedOut)
    | Result.Ok _ -> assert false
    if is_windows then
        match Net.send_file stuck file 0 10 (Maybe.Some 5000) with
        | Result.Error e ->
            if Net.error_kind e != Net.ConnectionReset then Debug.print (ref $"e26: error {e.code} is not ConnectionReset")
            assert (Net.error_kind e == Net.ConnectionReset)
        | Result.Ok _ -> assert false
    let! _ = Net.close stuck
    let! _ = Net.close idle

    Debug.print (ref "e26: stage 8")
    // 8. Another tzroutine closes the stream while the send waits for room: the send reports the closed handle.
    let! bc = Net.connect (Net.local_addr listener) (Maybe.Some 5000)
    let! bs = Net.accept listener (Maybe.Some 5000)
    let blocked = Result.get bc
    let unread = Result.get bs
    let ready: Channel<unit> = Channel.make 1
    let ready_tx = Channel.share ready
    let closed: Channel<bool> = Channel.make 1
    let closed_tx = Channel.share closed
    tzroutine {
        Channel.send ready_tx ()
        match Net.send_file blocked file 0 size (Maybe.Some 30000) with
        | Result.Error e -> Channel.send closed_tx (is_invalid e && e.code != 0i32)
        | Result.Ok _ -> Channel.send closed_tx false
    }
    let _ = Channel.recv ready
    Time.sleep (30 * Time.millisecond())
    let! _ = Net.close blocked
    assert (Maybe.get (Channel.recv closed))
    match Net.send_file blocked file 0 10 (Maybe.Some 5000) with | Result.Error e -> assert (is_invalid e && e.code != 0i32) | Result.Ok _ -> assert false
    let! _ = Net.close unread

    Debug.print (ref "e26: stage 9")
    // 9. The handle is closed during a send, and another file is opened: the send goes on with the file that it
    //    began with. The first bytes have arrived, so the send has begun and holds a reference of its own to the
    //    file; then the handle is closed and a file of other bytes is opened (the system gives it the number that
    //    the closed file had); every byte that arrives is still the first file's. After that the closed handle is
    //    refused, whatever was opened since.
    let! held_c = Net.connect (Net.local_addr listener) (Maybe.Some 5000)
    let! held_s = Net.accept listener (Maybe.Some 5000)
    let held_out = Result.get held_c
    let held_in = Result.get held_s
    let! victim_opened = File.open $"{args[0]}/data.bin" File.Read
    let victim = Result.get victim_opened
    let wg_held = WaitGroup.create ()
    let held_good = Arc.new (Atomic.create 0)
    let held_ref = Arc.share (ref held_good)
    WaitGroup.go (ref wg_held) (Owned.function (\\() ->
        if sent_is (Net.send_file held_out victim 0 size (Maybe.Some 60000)) size then Atomic.store (Arc.get (ref held_ref)) 1))
    assert (expect_range held_in 0 4096)
    let! _ = File.close victim
    let! other_opened = File.open $"{args[0]}/other.bin" File.Read
    let other = Result.get other_opened
    assert (expect_range held_in 4096 (size - 4096))
    WaitGroup.wait (ref wg_held)
    assert (Atomic.load (Arc.get (ref held_good)) == 1)
    assert (Result.is_err (ref (Net.send_file held_out victim 0 10 (Maybe.Some 5000))))
    let! _ = File.close other
    let! _ = Net.close held_out
    let! _ = Net.close held_in

    Debug.print (ref "e26: stage 10")
    // 10. A peer that is gone: an error (never SIGPIPE), which is a reset connection.
    let! _ = Net.close server
    let mut reset_seen = false
    let mut tries = 0
    while !reset_seen && tries < 64 do
        match Net.send_file client file 0 size (Maybe.Some 5000) with
        | Result.Error e ->
            if Net.error_kind e != Net.ConnectionReset then Debug.print (ref $"e26: error {e.code} is not ConnectionReset")
            assert (Net.error_kind e == Net.ConnectionReset)
            reset_seen = true
        | Result.Ok _ -> tries = tries + 1
    assert reset_seen
    let! _ = Net.close client
    let! _ = Net.close_listener listener

    Debug.print (ref "e26: stage 11")
    // 11. A Unix stream sends the same bytes.
    let! _ = File.rm $"{args[0]}/e26.sock"
    let! ul_res = Net.bind_unix $"{args[0]}/e26.sock"
    let ul = Result.get ul_res
    let! uc_res = Net.connect_unix $"{args[0]}/e26.sock" (Maybe.Some 5000)
    let uc = Result.get uc_res
    let! us_res = Net.accept_unix ul (Maybe.Some 5000)
    let us = Result.get us_res
    assert (sent_is (Net.send_file_unix uc file 70000 3000 (Maybe.Some 5000)) 3000)
    let mut got = 0
    while got < 3000 do
        match Net.read_into_unix us (ref mut check[got..<3000]) (Maybe.Some 5000) with
        | Result.Ok n ->
            assert (n > 0)
            got = got + n
        | Result.Error _ -> assert false
    for k in 0 ..< 3000 do assert (check[k] == pat (70000 + k))

    Debug.print (ref "e26: stage 12")
    // 12. A file that the system does not send by itself goes through the buffer with the same result: a device
    //     of zeros (POSIX), where a count of 100,000 bytes is 100,000 zeros.
    if !is_windows then
        let! z_opened = File.open "/dev/zero" File.Read
        let zero = Result.get z_opened
        let wg_zero = WaitGroup.create ()
        let zero_good = Arc.new (Atomic.create 0)
        let zero_ref = Arc.share (ref zero_good)
        WaitGroup.go (ref wg_zero) (Owned.function (\\() ->
            let mut buffer = Array.init 4096 (\\_ -> 1ubyte)
            let mut total = 0
            let mut clean = true
            while clean && total < 100000 do
                match Net.read_into_unix us (ref mut buffer[0..]) (Maybe.Some 30000) with
                | Result.Ok n ->
                    if n == 0 then clean = false
                    for k in 0 ..< n do
                        if buffer[k] != 0ubyte then clean = false
                    total = total + n
                | Result.Error _ -> clean = false
            if clean && total == 100000 then Atomic.store (Arc.get (ref zero_ref)) 1))
        assert (sent_is (Net.send_file_unix uc zero 12345 100000 (Maybe.Some 30000)) 100000)
        WaitGroup.wait (ref wg_zero)
        assert (Atomic.load (Arc.get (ref zero_good)) == 1)
        let! _ = File.close zero
        // The standard input of this run is a pipe, which has no offsets to read at.
        assert (Result.is_err (ref (Net.send_file_unix uc (File.stdin ()) 0 10 (Maybe.Some 5000))))
    let! _ = Net.close_unix uc
    let! _ = Net.close_unix us
    let! _ = Net.close_unix_listener ul
    let! _ = File.rm $"{args[0]}/e26.sock"
    let! _ = File.close file
    do! IO.puts "e26-portable-ok"
    0
`);
    for (const optimization of optimizations) {
      const e26Exe = build(e26Portable, optimization, ["--allocator", "counting"]);
      for (const procs of ["1", "4"]) {
        const outcome = execute(e26Exe, [e26Directory, process.platform], { env: { ...process.env, TSUZURI_MAXPROCS: procs } });
        assert.equal(outcome.stdout.replace(/\r\n/g, "\n"), "e26-portable-ok\n", `e26 portable ${optimization} with ${procs} Ps: ${outcome.stdout}\n${outcome.stderr}`);
        assert.ok(readFileSync(join(e26Files, "data.bin")).equals(e26Data), "the file that was sent is as it was written");
      }
    }

    // E25: 512 simultaneous burst connections against backlog 2048 that the listener answers one by one, SO_REUSEPORT
    // contract (dual bind on Linux/macOS; deterministic InvalidInput without SO_REUSEADDR hijacking on Windows),
    // and sub-100ms wakeup of blocked accept_ctx / read_into_ctx on Context.cancel without socket destruction.
    //
    // The burst counts a connection when its client has read the listener's answer, and a client whose connection is
    // gone connects again (G78). A system cuts the backlog down to its own limit (macOS: kern.ipc.somaxconn, 128 unless
    // it is raised), and a full accept queue there resets connections whose connect and write had succeeded: of 512
    // clients that only wrote and closed, the listener saw 268 to 467. The listener cannot count either, because a
    // few of the reset connections still reach accept with their byte. So the listener answers until every client has
    // its answer, and no deadline decides the result: one that passes only starts another attempt or another look.
    const e25Portable = join(root, "e25-portable");
    mkdirSync(e25Portable, { recursive: true });
    writeFileSync(join(e25Portable, "Main.tz"), `// Whether a client of the burst tries again after this failure: its connection is gone, or the call's deadline passed.
def e25_retries :: Os.Error -> bool = \\failure ->
    let code = failure.code
    match Net.error_kind failure with
    | Net.ConnectionReset -> true
    | Net.ConnectionRefused -> true
    | Net.TimedOut -> true
    | _ ->
        Debug.print (ref $"e25: burst: unexpected error {code}")
        false

def main :: Array<string> -> i32 = \\args ->
    let is_windows = args.length > 0 && args[0] == "win32"
    let loopback = Maybe.get (Net.parse_address "127.0.0.1:0")

    // 1. 512 simultaneous connect burst against backlog 2048
    let! bound = Net.bind_with (Net.ListenOptions { backlog: 2048, reuse_port: false }) loopback
    let listener = Result.get bound
    let addr = Net.local_addr listener
    let wg = WaitGroup.create ()
    let ok_count = Arc.new (Atomic.create 0)
    for _i in 0 ..< 512 do
        let ok_ref = Arc.share (ref ok_count)
        WaitGroup.go (ref wg) (Owned.function (\\() ->
            let mut answered = false
            let mut answer = [0ubyte]
            while not answered do
                let! c = Net.connect addr (Maybe.Some 15000)
                match c with
                | Result.Ok stream ->
                    let! w = Net.write stream [42ubyte] (Maybe.Some 15000)
                    match w with
                    | Result.Ok _ ->
                        match Net.read_into stream (ref mut answer[0..]) (Maybe.Some 15000) with
                        | Result.Ok 1 ->
                            assert (answer[0] == 7ubyte)
                            answered = true
                        | Result.Ok _ -> ()
                        | Result.Error failure -> assert (e25_retries failure)
                    | Result.Error failure -> assert (e25_retries failure)
                    let! _cl = Net.close stream
                    ()
                | Result.Error failure -> assert (e25_retries failure)
            let _ = Atomic.fetch_add (Arc.get (ref ok_ref)) 1
            ()))
    let mut byte_buf = [0ubyte]
    while Atomic.load (Arc.get (ref ok_count)) < 512 do
        let! s_res = Net.accept listener (Maybe.Some 100)
        match s_res with
        | Result.Ok s ->
            match Net.read_into s (ref mut byte_buf[0..]) (Maybe.Some 5000) with
            | Result.Ok 1 ->
                assert (byte_buf[0] == 42ubyte)
                let! _w = Net.write s [7ubyte] (Maybe.Some 5000)
                ()
            | _ -> ()
            let! _cl = Net.close s
            ()
        | Result.Error failure ->
            let code = failure.code
            match Net.error_kind failure with
            | Net.TimedOut -> ()
            | _ ->
                Debug.print (ref $"e25: burst: accept failed with {code}")
                assert false
    WaitGroup.wait (ref wg)
    let! _cl_l = Net.close_listener listener
    assert (Atomic.load (Arc.get (ref ok_count)) == 512)

    // 2. reuse_port contract: allowed on Linux/macOS, rejected with InvalidInput (never SO_REUSEADDR) on Windows
    if is_windows then
        let! rp = Net.bind_with (Net.ListenOptions { backlog: 128, reuse_port: true }) loopback
        match rp with
        | Result.Error e ->
            match e.kind with
            | Os.InvalidInput -> assert (e.code != 0i32)
            | _ -> assert false
        | Result.Ok _ -> assert false
        // Also verify exclusive bind prevents port hijacking by a second bind on the same port
        let! excl1 = Net.bind_with (Net.ListenOptions { backlog: 128, reuse_port: false }) loopback
        let l1 = Result.get excl1
        let! excl2 = Net.bind_with (Net.ListenOptions { backlog: 128, reuse_port: false }) (Net.local_addr l1)
        assert (Result.is_err (ref excl2))
        let! _ = Net.close_listener l1
        ()
    else
        let! rp1 = Net.bind_with (Net.ListenOptions { backlog: 128, reuse_port: true }) loopback
        let l1 = Result.get rp1
        let! rp2 = Net.bind_with (Net.ListenOptions { backlog: 128, reuse_port: true }) (Net.local_addr l1)
        let l2 = Result.get rp2
        let! _ = Net.close_listener l2
        let! _ = Net.close_listener l1
        ()

    // 3. Context.cancel wakes blocked accept_ctx & read_into_ctx promptly without destroying sockets
    let! bound2 = Net.bind loopback
    let l_ctx = Result.get bound2
    let root = Context.background ()
    let parent_ctx = Context.with_cancel root
    let child_ctx = Context.with_cancel parent_ctx
    let cancel_handle = Context.share parent_ctx
    let started: Channel<unit> = Channel.make 1
    let started_tx = Channel.share started
    let woke_ns: Channel<i64> = Channel.make 1
    let woke_tx = Channel.share woke_ns
    tzroutine {
        Channel.send started_tx ()
        let res = Net.accept_ctx l_ctx child_ctx
        let! after_res = Time.mono ()
        let after = Result.get after_res
        match res with
        | Result.Error e ->
            match e.kind with
            | Os.Interrupted -> Channel.send woke_tx after
            | _ -> Channel.send woke_tx (-1)
        | Result.Ok _ -> Channel.send woke_tx (-2)
    }
    let _ = Channel.recv started
    Time.sleep (15 * Time.millisecond())
    let! cancel_res = Time.mono ()
    let cancel_at = Result.get cancel_res
    Context.cancel cancel_handle
    let woke_at = Maybe.get (Channel.recv woke_ns)
    assert (woke_at >= cancel_at && woke_at - cancel_at < 2000 * Time.millisecond())
    // Listener is still intact after accept_ctx cancellation!
    let! c_after = Net.connect (Net.local_addr l_ctx) (Maybe.Some 5000)
    let client2 = Result.get c_after
    let! s_after = Net.accept l_ctx (Maybe.Some 5000)
    let server2 = Result.get s_after

    let read_ctx_h = Context.with_cancel root
    let read_cancel = Context.share read_ctx_h
    let r_started: Channel<unit> = Channel.make 1
    let r_started_tx = Channel.share r_started
    let r_done: Channel<bool> = Channel.make 1
    let r_done_tx = Channel.share r_done
    tzroutine {
        let mut buf = [0ubyte, 0ubyte, 0ubyte, 0ubyte]
        Channel.send r_started_tx ()
        let r = Net.read_into_ctx server2 (ref mut buf[0..]) read_ctx_h
        let ok = match r with
            | Result.Error e ->
                match e.kind with
                | Os.Interrupted -> true
                | _ -> false
            | Result.Ok _ -> false
        Channel.send r_done_tx ok
    }
    let _ = Channel.recv r_started
    Time.sleep (15 * Time.millisecond())
    Context.cancel read_cancel
    assert (Maybe.get (Channel.recv r_done))
    // Stream is still intact after read_into_ctx cancellation!
    let! _ = Net.write client2 [9ubyte, 8ubyte] (Maybe.Some 5000)
    let mut final_buf = [0ubyte, 0ubyte]
    let mut final_got = 0
    while final_got < 2 do
        match Net.read_into server2 (ref mut final_buf[final_got..<2]) (Maybe.Some 5000) with
        | Result.Ok n ->
            assert (n > 0)
            final_got = final_got + n
        | Result.Error _ -> assert false
    assert (final_buf[0] == 9ubyte && final_buf[1] == 8ubyte)
    let! _ = Net.close client2
    let! _ = Net.close server2
    let! _ = Net.close_listener l_ctx
    do! IO.puts "e25-portable-ok"
    0
`);
    for (const optimization of optimizations) {
      const e25Exe = build(e25Portable, optimization);
      const outcome = process.platform === "win32"
        ? execute(e25Exe, ["win32"])
        : execute("/bin/sh", [
            "-c",
            'ulimit -n 4096 2>/dev/null || ulimit -n "$(ulimit -Hn)" 2>/dev/null || true; exec "$1" posix',
            "--",
            e25Exe,
          ]);
      assert.equal(outcome.stdout.replace(/\r\n/g, "\n"), "e25-portable-ok\n", `e25 portable ${optimization}: ${outcome.stdout}\n${outcome.stderr}`);
    }

    // PR11: multi-chunk socket table (> 256 concurrent sockets) and concurrent tzroutine I/O + close.
    const pr11Portable = join(root, "pr11-portable");
    mkdirSync(pr11Portable, { recursive: true });
    writeFileSync(join(pr11Portable, "Main.tz"), `def main :: unit -> i32 = \\() ->
    let any_udp = Maybe.get (Net.parse_address "127.0.0.1:0")
    let mut list: Vec<Net.UdpSocket> = Vec.with_cap 270
    for _i in 0 .. 269 do
        let! opened = Net.bind_udp any_udp
        Vec.push_mut (Result.get opened) (ref mut list)
    let payload = Utf8String.to_bytes u8"ping"
    let! sent = Net.send_to list[0] payload (Net.udp_local_addr list[269])
    assert (Result.is_ok (ref sent))
    let! got = Net.recv_from list[269] 16 (Maybe.Some 5000)
    match got with
    | Result.Ok (bytes, _) -> assert (bytes.length == 4)
    | Result.Error _ -> assert false
    for k in 0 .. 269 do
        let! closed = Net.close_udp list[k]
        assert (Result.is_ok (ref closed))
    let! dead = Net.recv_from list[269] 16 (Maybe.Some 5000)
    match dead with
    | Result.Error err ->
        match err.kind with
        | Os.InvalidInput -> ()
        | _ -> assert false
    | Result.Ok _ -> assert false
    do! IO.puts "pr11-chunks-ok"
    0
`);
    for (const optimization of optimizations) {
      const pr11Exe = build(pr11Portable, optimization);
      const outcome = process.platform === "win32"
        ? execute(pr11Exe, [])
        : execute("/bin/sh", [
            "-c",
            'ulimit -n 2048 2>/dev/null || ulimit -n "$(ulimit -Hn)" 2>/dev/null || true; cur=$(ulimit -n); if [ "$cur" != "unlimited" ] && [ "$cur" -lt 340 ]; then echo pr11-chunks-skipped; exit 0; fi; exec "$1"',
            "--",
            pr11Exe,
          ]);
      const text = outcome.stdout.replace(/\r\n/g, "\n");
      assert.ok(text === "pr11-chunks-ok\n" || text === "pr11-chunks-skipped\n", `pr11 portable ${optimization}: ${text}`);
    }

    // E24: BufIo.BufReader / BufIo.BufWriter over loopback TCP (split CRLF chunks, large line > cap,
    // read_exact, coalesced 100-command write with 0 steady-state allocs, and TcpTimeout mid-frame
    // timeout preserving buffered bytes before completing the frame).
    const e24NetDir = join(root, "e24-net-bufio");
    mkdirSync(e24NetDir, { recursive: true });
    writeFileSync(join(e24NetDir, "Main.tz"), `def main :: unit -> i32 = \\() ->
    let! addr_line = IO.gets ()
    let addr_text = Maybe.get addr_line
    let addr = Maybe.get (Net.parse_address (ref addr_text))
    let! connected = Net.connect addr (Maybe.Some 5000)
    let stream = Result.get connected
    let! _nd = Net.set_nodelay stream true

    // Coalesce 100 6-byte commands in one 1024-byte BufWriter with zero steady-state allocations.
    let mut bw = BufIo.writer_cap 1024 stream
    let cmd = Utf8String.to_bytes u8"PING\\r\\n"
    let w_snap = Alloc.snapshot ()
    for _i in 0 ..< 100 do
        let _ = BufIo.write_bytes (ref cmd) (ref mut bw)
    let _ = BufIo.flush (ref mut bw)
    let w_delta = Alloc.since w_snap
    let _ = Result.get (BufIo.into_winner bw)

    // Read trickled responses with a generous setup deadline, then switch to 30 ms for the deliberate timeout probe.
    let mut br = BufIo.reader_cap 16 (BufIo.tcp_with_timeout (Maybe.Some 5000) stream)
    let mut line: Vec<ubyte> = Vec.with_cap 128
    assert (Result.get (BufIo.read_line 64 (ref mut line) (ref mut br)) == true)
    assert (Vec.to_array line == [43ubyte, 80ubyte, 79ubyte, 78ubyte, 71ubyte])
    line = Vec.with_cap 128
    // Large line (90 bytes > 16-byte buffer capacity) with CRLF split across trickled chunks.
    assert (Result.get (BufIo.read_line 128 (ref mut line) (ref mut br)) == true)
    assert (Vec.len (ref line) == 90)

    // Accumulate both "PA" bytes safely across possible short TCP reads before arming the 30 ms timeout.
    while (BufIo.buffered (ref br)).length < 2 do
        let got = Result.get (BufIo.fill_more (ref mut br))
        assert (got > 0)
    let peek1 = BufIo.buffered (ref br)
    assert (peek1.length == 2 && peek1[0] == 80ubyte && peek1[1] == 65ubyte)
    let raw_stream = BufIo.tcp_stream (deref (BufIo.rinner (ref br)))
    deref (BufIo.rinner_mut (ref mut br)) = BufIo.tcp_with_timeout (Maybe.Some 30) raw_stream
    let timed = BufIo.fill_more (ref mut br)
    match timed with
    | Result.Error err ->
        let os_err = Maybe.get (BufIo.os_error (ref err))
        assert (Net.error_kind os_err == Net.TimedOut)
    | Result.Ok _ -> assert false
    let peek2 = BufIo.buffered (ref br)
    assert (peek2.length == 2 && peek2[0] == 80ubyte && peek2[1] == 65ubyte)

    // Switch inner timeout back to 5000 ms, signal peer to send "RT\\r\\n" + 4 binary bytes, and finish cleanly.
    let go_msg = u8"GO\\n"
    let _ = Net.write_slice raw_stream (Utf8String.as_bytes (ref go_msg)) (Maybe.Some 5000)
    let deref_inner = BufIo.rinner_mut (ref mut br)
    deref deref_inner = BufIo.tcp_with_timeout (Maybe.Some 5000) raw_stream
    Vec.clear_mut (ref mut line)
    assert (Result.get (BufIo.read_line 32 (ref mut line) (ref mut br)) == true)
    assert (Vec.to_array line == [80ubyte, 65ubyte, 82ubyte, 84ubyte])
    line = Vec.with_cap 32
    let mut exact4 = [0ubyte, 0ubyte, 0ubyte, 0ubyte]
    let ex_res = BufIo.read_exact (ref mut exact4[0 ..< 4]) (ref mut br)
    assert (Result.is_ok (ref ex_res))
    assert (exact4 == [1ubyte, 2ubyte, 3ubyte, 4ubyte])
    assert (Result.get (BufIo.read_line 32 (ref mut line) (ref mut br)) == false)
    let! _ = Net.close raw_stream
    do! IO.puts $"e24-net:{w_delta.allocs}:{w_delta.bytes}"
    0
`);
    for (const optimization of optimizations) {
      const e24Exe = build(e24NetDir, optimization, ["--allocator", "counting"]);
      let inbound = Buffer.alloc(0);
      let replied = false;
      const server = await listen(socket => {
        socket.setNoDelay(true);
        socket.on("data", chunk => {
          inbound = Buffer.concat([inbound, chunk]);
          if (!replied && inbound.length >= 600) {
            replied = true;
            assert.equal(inbound.subarray(0, 600).toString("utf8"), "PING\r\n".repeat(100));
            const payload = Buffer.from(`+PONG\r\n${"x".repeat(90)}\r\n`, "utf8");
            let idx = 0;
            const trickle = () => {
              if (idx < payload.length) {
                const step = idx % 3 === 0 ? 1 : 2;
                const slice = payload.subarray(idx, Math.min(idx + step, payload.length));
                idx += slice.length;
                socket.write(slice, () => setTimeout(trickle, 1));
              } else {
                socket.write(Buffer.from("PA", "utf8"));
              }
            };
            trickle();
          } else if (replied && inbound.subarray(600).toString("utf8").includes("GO\n")) {
            socket.end(Buffer.from([0x52, 0x54, 0x0d, 0x0a, 1, 2, 3, 4]));
          }
        });
        socket.on("error", () => {});
      });
      const outcome = await new Promise((resolveRun, rejectRun) => {
        const child = spawn(e24Exe, [], { stdio: ["pipe", "pipe", "pipe"] });
        let stdout = "";
        let stderr = "";
        child.stdout.on("data", d => { stdout += d; });
        child.stderr.on("data", d => { stderr += d; });
        child.once("error", rejectRun);
        child.once("close", status => resolveRun({ status, stdout, stderr }));
        child.stdin.end(`127.0.0.1:${server.address().port}\n`);
      });
      await stop(server);
      assert.equal(outcome.status, 0, outcome.stderr);
      assert.equal(outcome.stdout.replace(/\r\n/g, "\n"), "e24-net:0:0\n", `e24 net ${optimization}`);
    }

    // G93: execute reports command, status, signal, error, stdout, and stderr when spawnSync fails or times out,
    // without relying on wall-clock child startup scheduling under CI load.
    const g93Dir = join(root, "g93-timeout");
    mkdirSync(g93Dir, { recursive: true });
    writeFileSync(join(g93Dir, "Main.tz"), `def main :: Array<string> -> i32 = \\args ->
    do! IO.puts "g93-fail-stdout"
    Debug.print (ref "g93-fail-stderr")
    1
`);
    const g93Exe = build(g93Dir, "-O0");
    assert.throws(
      () => execute(g93Exe, ["fail"], { encoding: "buffer" }),
      error => {
        assert.match(error.message, /status 1, signal null/);
        assert.match(error.message, /g93-fail-stdout/);
        assert.match(error.message, /g93-fail-stderr/);
        return true;
      },
    );
    const missingExe = join(root, "g93-missing-executable");
    assert.throws(
      () => execute(missingExe, ["arg1"]),
      error => {
        assert.equal(error.cause?.code, "ENOENT");
        assert.ok(error.message.includes(`${missingExe} arg1`), error.message);
        assert.match(error.message, /status null, signal null, error .*ENOENT/);
        return true;
      },
    );
    for (const [label, stdout, stderr] of [
      ["utf8", "g93-timeout-stdout\n", "g93-stderr-stage:waiting-accept\n"],
      ["buffer", Buffer.from("g93-timeout-stdout-buf\n", "utf8"), Buffer.from("g93-stderr-stage:waiting-buf\n", "utf8")],
    ]) {
      const timedOutErr = Object.assign(new Error("spawnSync ETIMEDOUT"), { code: "ETIMEDOUT" });
      assert.throws(
        () => execute(
          g93Exe,
          ["hang", label],
          { timeout: 1_000 },
          true,
          (_cmd, _argv, opts) => {
            assert.equal(opts.timeout, 1_000);
            return { status: null, signal: "SIGTERM", stdout, stderr, error: timedOutErr };
          },
        ),
        error => {
          assert.equal(error.cause, timedOutErr);
          assert.ok(error.message.includes(`${g93Exe} hang ${label}`), error.message);
          assert.match(error.message, /status null, signal SIGTERM, error Error: spawnSync ETIMEDOUT/);
          assert.ok(error.message.includes(formatStream(stdout).trim()), error.message);
          assert.ok(error.message.includes(formatStream(stderr).trim()), error.message);
          return true;
        },
      );
    }

    // GD02: on POSIX, closing stdout before launch must not let the first Net.connect socket reuse fd 1.
    if (process.platform !== "win32") {
      const gd02NetDir = mkdtempSync(join(tmpdir(), "tsuzuri-net-gd02-"));
      try {
        const gd02NetSrc = join(gd02NetDir, "Main.tz");
        const gd02NetExe = join(gd02NetDir, "app");
        writeFileSync(gd02NetSrc, `def main :: Array<string> -> i32 = \\args ->
    let address = Maybe.get (Net.parse_address (ref args[0]))
    let! connected = Net.connect address (Maybe.Some 5000)
    let stream = Result.get connected
    let! logged = IO.try_puts "log: started"
    let! _ = Net.write stream "HELLO"B (Maybe.Some 5000)
    let! _ = Net.close stream
    do! IO.eputs (match logged with
        | Result.Ok _ -> "logged"
        | Result.Error IO.Unavailable -> "no standard output"
        | Result.Error _ -> "failed")
    0
`);
        execute(compiler, ["build", gd02NetSrc, "-O3", "-o", gd02NetExe]);
        let received = "";
        let doneReceiving;
        const allReceived = new Promise(r => { doneReceiving = r; });
        const sockets = new Set();
        const server = await listen(socket => {
          sockets.add(socket);
          socket.on("data", chunk => { received += chunk.toString("utf8"); });
          socket.once("close", () => { sockets.delete(socket); doneReceiving(); });
          socket.on("error", () => {});
        });
        const port = server.address().port;
        let child;
        try {
          const netClosed = await new Promise((resolvePromise, rejectPromise) => {
            child = spawn("sh", ["-c", 'exec "$1" "$2" >&-', "sh", gd02NetExe, `127.0.0.1:${port}`], {
              stdio: ["ignore", "ignore", "pipe"],
            });
            let stderr = "";
            const timer = setTimeout(() => {
              child.kill("SIGKILL");
              rejectPromise(new Error(`GD02 net child timed out; stderr=${stderr}`));
            }, 15_000);
            child.stderr.on("data", c => { stderr += c.toString("utf8"); });
            child.on("error", err => { clearTimeout(timer); rejectPromise(err); });
            child.on("close", (code, signal) => { clearTimeout(timer); resolvePromise({ code, signal, stderr }); });
          });
          assert.equal(netClosed.code, 0, `signal=${netClosed.signal} ${netClosed.stderr}`);
          let receiveTimer;
          await Promise.race([
            allReceived,
            new Promise((_, reject) => {
              receiveTimer = setTimeout(() => reject(new Error("GD02 net server timed out waiting for socket close")), 5_000);
            }),
          ]).finally(() => clearTimeout(receiveTimer));
          assert.equal(netClosed.stderr, "no standard output\n");
          assert.equal(received, "HELLO");
        } finally {
          if (child && child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
          for (const socket of sockets) socket.destroy();
          await stop(server).catch(() => {});
        }
      } finally {
        rmSync(gd02NetDir, { recursive: true, force: true });
      }
      console.log("Net portable: GD02 closed stdout does not capture Net.connect traffic");

      // GB44: Unix socket clients that write and close before accept must not be dropped on macOS.
      const gb44Dir = mkdtempSync(join(tmpdir(), "tsuzuri-net-gb44-"));
      try {
        const onceDir = join(gb44Dir, "once");
        mkdirSync(onceDir, { recursive: true });
        const onceSrc = join(onceDir, "Main.tz");
        const onceExe = join(onceDir, "once");
        writeFileSync(onceSrc, `def main :: unit -> i32 = \\() ->
    let! bound = Net.bind_unix "once.sock"
    let listener = Result.get bound
    let! sent = Net.with_unix_connection "once.sock" (Maybe.Some 1000) (\\client -> Net.write_unix client "hello"B (Maybe.Some 1000))
    do! IO.puts $"client sent: {Result.is_ok (ref (Result.get sent))}"
    let! got = Net.with_unix_accepted listener (Maybe.Some 500) (\\server -> Net.read_unix server 64 (Maybe.Some 500))
    match got with
    | Result.Ok (Result.Ok bytes) -> do! IO.puts $"server read: {bytes.length} bytes"
    | Result.Ok (Result.Error e) -> do! IO.puts $"read failed: {Net.error_kind e}"
    | Result.Error e -> do! IO.puts $"accept failed: {Net.error_kind e}"
    0
`);
        execute(compiler, ["build", onceSrc, "-O3", "-o", onceExe]);
        assert.deepEqual(
          execute(onceExe, [], { cwd: onceDir }).stdout.trimEnd().split("\n"),
          ["client sent: true", "server read: 5 bytes"],
        );

        const burstDir = join(gb44Dir, "burst");
        mkdirSync(burstDir, { recursive: true });
        const burstSrc = join(burstDir, "Main.tz");
        const burstExe = join(burstDir, "burst");
        writeFileSync(burstSrc, `def main :: unit -> i32 = \\() ->
    let! bound = Net.bind_unix "log.sock"
    let listener = Result.get bound
    let count: Channel<i64> = Channel.make 1
    let out = Channel.share count
    tzroutine {
        let mut received = 0
        let mut running = true
        while running do
            let! got = Net.with_unix_accepted listener (Maybe.Some 1000) (\\server -> Net.read_unix server 64 (Maybe.Some 1000))
            match got with
            | Result.Ok _ -> received = received + 1
            | Result.Error _ -> running = false
        Channel.send out received
    }
    for _ in 0 ..< 100 do
        let! sent = Net.with_unix_connection "log.sock" (Maybe.Some 1000) (\\client -> Net.write_unix client "hello"B (Maybe.Some 1000))
        assert (Result.is_ok (ref (Result.get sent)))
    do! IO.puts $"received {Maybe.get (Channel.recv count)} of 100"
    0
`);
        execute(compiler, ["build", burstSrc, "-O3", "-o", burstExe]);
        for (let round = 0; round < 3; round++) {
          rmSync(join(burstDir, "log.sock"), { force: true });
          assert.equal(execute(burstExe, [], { cwd: burstDir }).stdout, "received 100 of 100\n");
        }
      } finally {
        rmSync(gb44Dir, { recursive: true, force: true });
      }
      console.log("Net portable: GB44 Unix accept keeps closed-client data");
    }

    console.log("Net portable: connect, accept (after a reset too), read, write, datagrams (to a closed port too), timeouts, closing, E24 BufIo, and E26 send_file passed at -O0 and -O3");
  }

  if (wanted("alloc")) {
    // The error classes by this system's errno, which only the runtime knows (Net.error_kind asks it).
    const classify = join(root, "classify.c");
    writeFileSync(classify, `#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
extern int64_t tsuzuri_net_classify(int32_t);
void *tsuzuri_alloc(int64_t size) { return malloc((size_t)size); }
void tsuzuri_free(void *pointer) { free(pointer); }
int main(int argc, char **argv) {
    for (int index = 1; index + 1 < argc; index += 2) {
        int64_t got = tsuzuri_net_classify((int32_t)atoi(argv[index]));
        if (got != atoi(argv[index + 1])) {
            printf("code %s: %lld, expected %s\\n", argv[index], (long long)got, argv[index + 1]);
            return 1;
        }
    }
    return 0;
}
`);
    const classes = [
      ["ETIMEDOUT", 0], ["ECONNREFUSED", 1], ["ECONNRESET", 2], ["ECONNABORTED", 2], ["EPIPE", 2], ["EADDRINUSE", 3], ["EADDRNOTAVAIL", 4],
      ["ENETUNREACH", 5], ["EHOSTUNREACH", 5], ["ENETDOWN", 5], ["EINVAL", 6], ["EACCES", 6], ["EBADF", 6], ["ENOENT", 6], ["EINTR", 6], ["EMFILE", 6],
    ];
    const pairs = [["0", 6], ["-1", 6], ["100000", 6], ...classes.map(([name, value]) => [String(errno[name]), value])].flat().map(String);
    const classifier = join(root, "classify");
    execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-pthread", "src/runtime/net.c", classify, "-o", classifier]);
    execute(classifier, pairs);

    // Allocation tracking plus ASan and UBSan: every owned result is freed on every path. The runtime's handle table
    // allocates nothing here: its first 256 slots are static, and a chunk that it adds is never moved or freed (PR11).
    const trackedIr = (name, instrument = "", change = undefined) => {
      const irPath = join(root, `tracked-${name}${instrument}.ll`);
      execute(compiler, ["build", fixture(name, change), "--emit", "llvm", "-o", irPath]);
      let text = readFileSync(irPath, "utf8").replaceAll("@malloc", "@tracked_alloc").replaceAll("@calloc", "@tracked_calloc").replaceAll("@free", "@tracked_free").replaceAll("@realloc", "@tracked_realloc");
      // The functions of the IR carry the attribute that makes a sanitizer look at them.
      if (instrument) text = text.replace(/ nounwind(?=[^{}\n]* \{)/g, ` nounwind sanitize_${instrument}`);
      writeFileSync(irPath, text);
      return irPath;
    };
    const harness = join(root, "tracked-host.c");
    writeFileSync(harness, `#undef NDEBUG
#include <assert.h>
#include <netdb.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
extern int32_t tsuzuri_main(void);
static _Atomic uint64_t live;
void *tracked_alloc(uint64_t size) {
    uint64_t *value = malloc((size_t)size + 16);
    assert(value);
    value[0] = size;
    value[1] = UINT64_C(0x51a110ca7e);
    atomic_fetch_add(&live, size);
    return value + 2;
}
void *tracked_calloc(uint64_t count, uint64_t size) { uint64_t total = count * size; void *p = tracked_alloc(total); if (p) memset(p, 0, (size_t)total); return p; }
void tracked_free(void *pointer) {
    if (!pointer) return;
    uint64_t *value = (uint64_t *)pointer - 2;
    assert(value[1] == UINT64_C(0x51a110ca7e) && atomic_load(&live) >= value[0]);
    atomic_fetch_sub(&live, value[0]);
    value[1] = 0;
    free(value);
}
void *tracked_realloc(void *pointer, uint64_t size) {
    if (!pointer) return tracked_alloc(size);
    uint64_t previous = ((uint64_t *)pointer)[-2];
    void *next = tracked_alloc(size);
    memcpy(next, pointer, (size_t)(previous < size ? previous : size));
    tracked_free(pointer);
    return next;
}
// The runtime's own memory is counted as well: net.c is compiled with these in place of the C library's.
static _Atomic int64_t temporaries;
void *tz_test_malloc(size_t size) { void *value = malloc(size); if (value) atomic_fetch_add(&temporaries, 1); return value; }
void *tz_test_realloc(void *pointer, size_t size) {
    void *value = realloc(pointer, size);
    if (value && !pointer) atomic_fetch_add(&temporaries, 1);
    return value;
}
void tz_test_free(void *pointer) { if (pointer) atomic_fetch_sub(&temporaries, 1); free(pointer); }
// Every call that net.c makes to getaddrinfo is counted, and so is every one that the system answered as a numeric
// address: a host that got past Net.resolve as address text (the checks of std/Net.tz come before the runtime's).
static _Atomic int64_t resolver_calls;
static _Atomic int64_t numeric_hits;
int tz_test_getaddrinfo(const char *node, const char *service, const struct addrinfo *hints, struct addrinfo **result) {
    atomic_fetch_add(&resolver_calls, 1);
    int status = getaddrinfo(node, service, hints, result);
    if (status == 0 && hints != NULL && (hints->ai_flags & AI_NUMERICHOST) != 0) atomic_fetch_add(&numeric_hits, 1);
    return status;
}
// What the runtime holds after a run: nothing.
static void settle(void) {
    for (int attempt = 0; attempt < 2000; attempt++) {
        if (atomic_load(&temporaries) == 0) return;
        struct timespec pause = {0, 5 * 1000000L};
        nanosleep(&pause, NULL);
    }
    fprintf(stderr, "runtime memory left: %lld\\n", (long long)atomic_load(&temporaries));
    abort();
}
int main(void) {
    const char *text = getenv("TZ_ITERATIONS");
    int iterations = text ? atoi(text) : 1;
    for (int index = 0; index < iterations; index++) {
        assert(tsuzuri_main() == 0);
        assert(atomic_load(&live) == 0);
        settle();
    }
    if (atomic_load(&numeric_hits) != 0) {
        fprintf(stderr, "the system read %lld hosts as addresses that the checks of Net.resolve let through\\n", (long long)atomic_load(&numeric_hits));
        abort();
    }
    const char *calls = getenv("TZ_RESOLVER_CALLS");
    if (calls && atomic_load(&resolver_calls) != (int64_t)atoi(calls) * iterations) {
        fprintf(stderr, "calls to getaddrinfo: %lld, expected %lld\\n", (long long)atomic_load(&resolver_calls), (long long)atoi(calls) * iterations);
        abort();
    }
    return 0;
}
`);
    const runtime = join(root, "net-tracked.c");
    const original = readFileSync("src/runtime/net.c", "utf8");
    const marker = "#include <arpa/inet.h>";
    assert.ok(original.includes(marker));
    writeFileSync(runtime, original.replace(marker, `#include <stdlib.h>
#include <string.h>
#define malloc tz_test_malloc
#define realloc tz_test_realloc
#define free tz_test_free
#define getaddrinfo tz_test_getaddrinfo
void *tz_test_malloc(size_t);
void *tz_test_realloc(void *, size_t);
void tz_test_free(void *);
${marker}`));
    const iterations = 12;
    const looping = (optimization, ir, sanitizers = sanitized ? "address,undefined" : "") => {
      const executable = join(root, `tracked-${sanitizers.replace(",", "-") || "plain"}-${basename(ir)}${optimization}`);
      execute(clang, [optimization, ...(sanitizers ? [`-fsanitize=${sanitizers}`] : []), "-fno-omit-frame-pointer", "-Wno-override-module", ir, runtime, "src/runtime/os.c", "src/runtime/io.c", harness, "-lm", "-pthread", "-o", executable]);
      return executable;
    };
    const irPath = trackedIr("net_sockets");
    const resolving = resolveLiterals();
    const resolveIr = trackedIr("net_resolve", "", resolving.write);
    const sanitizerEnv = { ASAN_OPTIONS: "detect_stack_use_after_return=1", TSAN_OPTIONS: "halt_on_error=1" };
    const track = async (executable, caseName, port, lines, onLine, env = {}) => {
      const result = await run(executable, caseName, port, "127.0.0.1", onLine, { repeat: iterations, env: { TZ_ITERATIONS: String(iterations), ...sanitizerEnv, ...env } });
      assert.equal(result.status, 0, `${caseName}\n${result.stderr}\n${result.stdout.slice(-400)}`);
      assert.equal(result.lines.length, lines * iterations, `${caseName}\n${result.stdout.slice(-400)}`);
      return result;
    };
    for (const optimization of optimizations) {
      const executable = looping(optimization, irPath);
      // T1: an echo server that lives through all the runs.
      {
        const server = await listen(socket => { socket.on("data", data => socket.write(data)); socket.on("error", () => {}); });
        await track(executable, "echo", server.address().port, 5);
        await stop(server);
      }
      // T2: a new client for the port that each run prints.
      {
        const clients = [];
        await track(executable, "server", 0, 7, line => {
          const found = /^port=(\d+)$/.exec(line);
          if (!found) return;
          const client = net.connect({ host: "127.0.0.1", port: Number(found[1]) }, () => client.write("hello\n"));
          client.on("data", () => {});
          client.on("error", () => {});
          clients.push(client);
        });
        await Promise.all(clients.map(closed));
        assert.equal(clients.length, iterations);
      }
      // T7 and T8: datagrams for the port that each run prints.
      {
        const udp = await bindDatagram();
        udp.on("message", () => {});
        await track(executable, "udp", 0, 4, line => {
          const found = /^port=(\d+)$/.exec(line);
          if (found) udp.send(Buffer.alloc(300, 1), Number(found[1]), "127.0.0.1");
        });
        await track(executable, "truncate", 0, 4, line => {
          const found = /^port=(\d+)$/.exec(line);
          if (found) udp.send(Buffer.alloc(100, 7), Number(found[1]), "127.0.0.1", () => udp.send("ok", Number(found[1]), "127.0.0.1"));
        });
        udp.close();
      }
      // The paths that fail, wait, or end: refused, timed out, end of stream, validation, resolution, and a big read.
      {
        const quiet = await listen(socket => { socket.on("error", () => {}); socket.on("data", () => {}); });
        const ending = await listen(socket => { socket.on("error", () => {}); socket.end("abc"); });
        const big = await listen(socket => { socket.on("error", () => {}); socket.end(pattern(3145728)); });
        const gone = await listen(() => {});
        const gonePort = gone.address().port;
        await stop(gone);
        await track(executable, "refused", gonePort, 1);
        await track(executable, "timeout", quiet.address().port, 3);
        await track(executable, "eof", ending.address().port, 4);
        await track(executable, "bigread", big.address().port, 2);
        await track(executable, "validate", quiet.address().port, 13);
        // "localhost" is the only host of this case that asks the system (a probe for an address, then the lookup); the
        // numeric ones, which the strict parser decides, do not. Nor does any of the corpus of address text.
        await track(executable, "resolve", 0, 10, undefined, { TZ_RESOLVER_CALLS: "2" });
        await track(looping(optimization, resolveIr), "resolve", 0, resolving.literalLines.length, undefined, { TZ_RESOLVER_CALLS: "0" });
        await track(executable, "waits", 0, 4);
        await track(executable, "reuse", 0, 3);
        await Promise.all([quiet, ending, big].map(stop));
      }
    }
    console.log(`Net allocation: ${iterations} runs of each case ${sanitized ? "with ASan and UBSan" : "without sanitizers"} at -O0 and -O3 freed every result`);
  }

  if (wanted("runtime")) {
    // The calls that try once, timeouts, stale handles, and threads that churn sockets, without the compiler
    // (tests/net_runtime.c): plain, with ASan and UBSan, and (TSUZURI_TSAN=1) with ThreadSanitizer (none of them with
    // TSUZURI_NO_SANITIZERS=1).
    const configurations = [["", []]];
    if (sanitized && process.platform !== "win32") configurations.push(["address-undefined", ["-fsanitize=address,undefined"]]);
    if (threadSanitized && process.platform !== "win32") configurations.push(["thread", ["-fsanitize=thread"]]);
    if (process.platform !== "win32") {
      // The test acts in the middle of send_file (E26): net.c is built with the read of its buffer path and, on Linux,
      // its sendfile under the test's names, whose functions call the system's. The system's own declarations come first.
      const hooked = join(root, "net-hooked.c");
      const hookMarker = "#include <arpa/inet.h>";
      const hookSource = readFileSync("src/runtime/net.c", "utf8");
      assert.equal(hookSource.split(hookMarker).length - 1, 1);
      writeFileSync(hooked, hookSource.replace(hookMarker, `#include <sys/types.h>
#include <unistd.h>
#define pread tz_test_pread
ssize_t tz_test_pread(int, void *, size_t, off_t);
#if defined(__linux__)
#include <sys/sendfile.h>
#define sendfile tz_test_sendfile
ssize_t tz_test_sendfile(int, int, off_t *, size_t);
#endif
${hookMarker}`));
      for (const [name, flags] of configurations) {
        for (const optimization of ["-O1", "-O3"]) {
          const executable = join(root, `net-runtime-${name}${optimization}`);
          execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", optimization, "-g", "-fno-omit-frame-pointer", ...flags, "-pthread", "tests/net_runtime.c", hooked, "-o", executable]);
          const result = execute(executable, [], { env: { ...process.env, ASAN_OPTIONS: "detect_stack_use_after_return=1", TSAN_OPTIONS: "halt_on_error=1" } });
          assert.match(result.stdout, /net runtime: tries once, timeouts, stale handles, and threads that churn sockets passed/);
        }
      }
    }

    // PR11: verify zero clock syscalls and zero table mutex locks on immediate sync I/O, single-sample
    // lazy deadline initialization on wait, and lock-free multi-chunk concurrent churn (POSIX + Windows).
    // G80: a handle that is closed between a call's look at it and the call's system call, with another socket
    // opened at once, never gives that call the other socket, and its descriptor is closed once: the harness acts at
    // three points of tz_net_pin and before the compare-exchange of tz_net_close_slot, and counts the closes of
    // descriptors.
    // G82: a close waits for the calls that are counted in the slot of its handle and closes the descriptor itself, so
    // the descriptor is closed when the close returns (the port of a listener can be listened on again), and a
    // send_file ends its count before TZ_BLOCKING_EXIT: the harness is told each time a close is about to wait, and
    // it is the exit hook of a send_file. The lock that such a close and the call it waits for take is counted with
    // the table's, so the checks of PR11 say that an immediate call takes neither.
    // G83: a wait that polls ends when another thread closes its handle: the harness is told before each poll of a
    // wait, and when a wait that polled leaves the list of its slot, which is before TZ_BLOCKING_EXIT. The close
    // waits until the waits that it woke have left (G82), so no other socket has the number of the descriptor while
    // a wait polls it, and the address of a listener is free when its close returns.
    const fastpathNet = join(root, "net-pr11-instrumented.c");
    // Some of the places span lines, and a checkout may have turned the line ends of the runtime into CRLF.
    const netText = readFileSync("src/runtime/net.c", "utf8").replace(/\r\n/g, "\n");
    const clockTarget = "static int64_t tz_net_now(void) {";
    const lockTarget = "tz_net_mutex_lock(&tz_net_table_lock);";
    assert.equal(netText.split(clockTarget).length - 1, 2);
    assert.ok(netText.includes(lockTarget));
    const sendStreamTarget = "static int64_t tz_net_send_stream(tz_net_fd descriptor, const unsigned char *data, size_t length) {";
    assert.ok(netText.includes(sendStreamTarget));
    const pinnedTarget = "    found->generation = (int64_t)generation;\n    return 1;";
    const countTarget = "    atomic_fetch_add(&entry->pins, 1);\n    found->slot = entry;\n    if (atomic_load(&entry->state) != s1) {";
    const finishTarget = "    uint32_t closing = TZ_NET_PIN_CLOSING;\n    int counted = !atomic_compare_exchange_strong(&entry->pins, &closing, 0);";
    const waitTarget = "            tz_net_cond_wait(&tz_net_close_idle, &tz_net_close_lock);";
    const closeLockTarget = "tz_net_mutex_lock(&tz_net_close_lock);";
    const closeTarget = "static int tz_net_close_fd(tz_net_fd descriptor) { return ";
    const pollTarget = "        TZ_BLOCKING_ENTER();\n        int ready = tz_net_poll(";
    const leaveTarget = "    tz_net_mutex_lock(&tz_net_wait_lock);\n    int woken = waiter->woken;";
    for (const target of [pinnedTarget, countTarget, finishTarget, waitTarget, pollTarget, leaveTarget]) assert.equal(netText.split(target).length - 1, 1, target);
    assert.equal(netText.split(closeTarget).length - 1, 2);
    assert.equal(netText.split(closeLockTarget).length - 1, 2);
    const instrumentedBody = netText
      .replaceAll(closeLockTarget, `atomic_fetch_add_explicit(&tz_pr11_lock_calls, 1, memory_order_relaxed);\n    ${closeLockTarget}`)
      .replaceAll(clockTarget, `${clockTarget}\n    atomic_fetch_add_explicit(&tz_pr11_clock_calls, 1, memory_order_relaxed);`)
      .replace(lockTarget, `atomic_fetch_add_explicit(&tz_pr11_lock_calls, 1, memory_order_relaxed);\n    ${lockTarget}`)
      .replace(pinnedTarget, pinnedTarget.replace("return 1;", "tz_g80_at(2, handle);\n    return 1;"))
      .replace(countTarget, `    tz_g80_at(0, handle);\n${countTarget.replace("\n", "\n    tz_g80_at(1, handle);\n")}`)
      .replace(finishTarget, `    tz_g80_at(3, 0);\n${finishTarget}`)
      .replace(waitTarget, `            tz_g82_at();\n${waitTarget}`)
      .replace(pollTarget, `        tz_g83_at(handle);\n${pollTarget}`)
      .replace(leaveTarget, `    tz_g83_leaving();\n${leaveTarget}`)
      .replaceAll(closeTarget, closeTarget.replace("return ", "atomic_fetch_add_explicit(&tz_g80_closes, 1, memory_order_relaxed); return "))
      .replace(
        sendStreamTarget,
        `${sendStreamTarget}\n    int pr11_mode = atomic_load_explicit(&tz_pr11_partial_mode, memory_order_acquire);\n    if (pr11_mode == 1 && length > 4) { length = 4; atomic_store_explicit(&tz_pr11_partial_mode, 2, memory_order_release); }\n    else if (pr11_mode == 2) {\n        atomic_store_explicit(&tz_pr11_partial_mode, 0, memory_order_release);\n#if defined(_WIN32)\n        Sleep(40);\n        WSASetLastError(WSAEWOULDBLOCK);\n#else\n        struct timespec ts = {0, 40 * 1000 * 1000};\n        nanosleep(&ts, NULL);\n        errno = EAGAIN;\n#endif\n        return -1;\n    }`,
      );
    const atomicInclude = "#include <stdatomic.h>";
    assert.ok(instrumentedBody.includes(atomicInclude));
    // The harness waits on a listener's own descriptor (G77), which the handle hides: the instrumented unit hands it out.
    writeFileSync(fastpathNet, `${instrumentedBody.replace(
      atomicInclude,
      `${atomicInclude}\n#include <stdint.h>\nextern _Atomic int64_t tz_pr11_clock_calls;\nextern _Atomic int64_t tz_pr11_lock_calls;\nextern _Atomic int tz_pr11_partial_mode;\nextern void tz_g80_at(int, int64_t);\nextern _Atomic int64_t tz_g80_closes;\nextern void tz_g82_at(void);\nextern void tz_g83_at(int64_t);\nextern void tz_g83_leaving(void);`,
    )}
intptr_t tz_pr11_descriptor(int64_t handle) {
    struct tz_net_socket found;
    return tz_net_find(handle, 0, &found) ? (intptr_t)found.descriptor : (intptr_t)-1;
}
`);
    const fastpathHarness = join(root, "net-pr11-harness.c");
    writeFileSync(fastpathHarness, `#undef NDEBUG
#if !defined(_WIN32)
#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <sched.h>
#include <sys/resource.h>
#include <time.h>
#include <unistd.h>
typedef pthread_t tz_thread;
static void tz_yield_os(void) { sched_yield(); }
static void tz_sleep_ms(int milliseconds) {
    struct timespec ts = {milliseconds / 1000, (milliseconds % 1000) * 1000000L};
    nanosleep(&ts, NULL);
}
static int tz_ensure_nofile(unsigned int needed) {
    struct rlimit rl;
    if (getrlimit(RLIMIT_NOFILE, &rl) != 0) return 0;
    if (rl.rlim_cur != RLIM_INFINITY && rl.rlim_cur < (rlim_t)needed) {
        rlim_t target = 2048;
        if (rl.rlim_max != RLIM_INFINITY && rl.rlim_max < target) target = rl.rlim_max;
        rl.rlim_cur = target;
        (void)setrlimit(RLIMIT_NOFILE, &rl);
        if (getrlimit(RLIMIT_NOFILE, &rl) != 0) return 0;
    }
    return rl.rlim_cur == RLIM_INFINITY || rl.rlim_cur >= (rlim_t)needed;
}
#define TZ_TIMED_OUT_CODE ETIMEDOUT
#define TZ_BAD_HANDLE_CODE EBADF
#define TZ_RESET_CODE ECONNRESET
#else
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <winsock2.h>
#include <windows.h>
typedef HANDLE tz_thread;
static void tz_yield_os(void) { SwitchToThread(); }
static void tz_sleep_ms(int milliseconds) { Sleep((DWORD)milliseconds); }
static int tz_ensure_nofile(unsigned int needed) { (void)needed; return 1; }
#define TZ_TIMED_OUT_CODE WSAETIMEDOUT
#define TZ_BAD_HANDLE_CODE WSAEBADF
#define TZ_RESET_CODE WSAECONNRESET
#endif
#include <assert.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

struct tz_net_buffer { unsigned char *data; int64_t length; };
extern int64_t tsuzuri_net_open(struct tz_net_buffer *, int32_t, int64_t, int64_t, int64_t, int64_t);
extern int64_t tsuzuri_net_accept(struct tz_net_buffer *, int64_t, int64_t);
extern int64_t tsuzuri_net_read(struct tz_net_buffer *, int32_t, int64_t, int64_t, int64_t);
extern int64_t tsuzuri_net_read_into(int64_t, unsigned char *, int64_t, int64_t);
extern int64_t tsuzuri_net_write(int32_t, int64_t, const unsigned char *, int64_t, int64_t, int64_t, int64_t, int64_t);
extern int64_t tsuzuri_net_write_vectored(int32_t, int64_t, const struct tz_net_buffer *, int64_t, int64_t);
extern int64_t tsuzuri_net_close(int32_t, int64_t);
extern int64_t tsuzuri_net_option(int32_t, int64_t, int64_t);
extern int64_t tsuzuri_net_send_file(int32_t, int64_t, int64_t, int64_t, int64_t, int64_t);
extern void (*_Atomic tsuzuri_blocking_enter_hook)(void);
extern void (*_Atomic tsuzuri_blocking_exit_hook)(void);
extern intptr_t tz_pr11_descriptor(int64_t);

_Atomic int64_t tz_pr11_clock_calls = 0;
_Atomic int64_t tz_pr11_lock_calls = 0;
_Atomic int tz_pr11_partial_mode = 0;
_Atomic int64_t tz_g80_closes = 0; // the descriptors that the runtime closed
void *tsuzuri_alloc(int64_t size) { return malloc((size_t)size); }
void tsuzuri_free(void *pointer) { free(pointer); }

#define LOOPBACK INT64_C(0x7f000001)
#define PENDING (INT64_C(7) << 32)
#define TIMED_OUT ((INT64_C(7) << 32) | TZ_TIMED_OUT_CODE)
#define BAD_HANDLE ((INT64_C(4) << 32) | TZ_BAD_HANDLE_CODE)
#define RESET ((INT64_C(7) << 32) | TZ_RESET_CODE)

struct reader_ctx { _Atomic int64_t *slot; _Atomic int *stop; };

// Every byte of the churn's connections is the tag of the connection's accepted handle, in both directions, so a
// byte that reaches another connection is seen: the generation's low byte, which differs between a connection and
// the ones opened around it.
static unsigned char tz_tag(int64_t handle) { return (unsigned char)((uint64_t)handle >> 32); }

#if defined(_WIN32)
static DWORD WINAPI reader_thread(LPVOID arg) {
#else
static void *reader_thread(void *arg) {
#endif
    struct reader_ctx *ctx = (struct reader_ctx *)arg;
    while (!atomic_load_explicit(ctx->stop, memory_order_acquire)) {
        int64_t h = atomic_load_explicit(ctx->slot, memory_order_acquire);
        if (h > 0) {
            struct tz_net_buffer buf;
            int64_t st = tsuzuri_net_read(&buf, 0, h, 16, 0);
            if (st == 0) {
                for (int64_t i = 0; i < buf.length; i++) assert(buf.data[i] == tz_tag(h) && "a read took another connection's bytes");
                tsuzuri_free(buf.data);
            }
        }
        tz_yield_os();
    }
    return 0;
}

#if defined(_WIN32)
static DWORD WINAPI writer_thread(LPVOID arg) {
#else
static void *writer_thread(void *arg) {
#endif
    struct reader_ctx *ctx = (struct reader_ctx *)arg;
    while (!atomic_load_explicit(ctx->stop, memory_order_acquire)) {
        int64_t h = atomic_load_explicit(ctx->slot, memory_order_acquire);
        if (h > 0) {
            unsigned char tag = tz_tag(h);
            (void)tsuzuri_net_write(0, h, &tag, 1, 0, 0, 0, 0);
        }
        tz_yield_os();
    }
    return 0;
}

// Returns when a connection is in the accept queue of a listener, or bytes are there to read on a stream, however
// long that takes. A connect returns when the client's half of the handshake is done; the listener's half takes the
// connection a moment later (on a loaded macOS, after most connects over loopback), and an accept before that
// waits, which reads the clock (G77).
static void tz_wait_readable(int64_t handle) {
    intptr_t descriptor = tz_pr11_descriptor(handle);
    assert(descriptor != (intptr_t)-1);
    int ready;
#if defined(_WIN32)
    WSAPOLLFD entry = {(SOCKET)descriptor, POLLRDNORM, 0};
    do { ready = WSAPoll(&entry, 1, -1); } while (ready == 0);
#else
    struct pollfd entry = {(int)descriptor, POLLIN, 0};
    do { ready = poll(&entry, 1, -1); } while (ready < 0 && errno == EINTR);
#endif
    assert(ready == 1);
}

static int64_t tz_connect(int port) {
    struct tz_net_buffer names;
    int64_t handle = tsuzuri_net_open(&names, 0, port, 0, LOOPBACK, 5000);
    assert(handle > 0);
    tsuzuri_free(names.data);
    return handle;
}

static int64_t tz_accept(int64_t listener) {
    struct tz_net_buffer names;
    int64_t handle = tsuzuri_net_accept(&names, listener, 5000);
    assert(handle > 0);
    tsuzuri_free(names.data);
    return handle;
}

// G82: a close waits for the calls that are counted in the slot of its handle, so a close that comes while the
// harness holds a call at its count is another thread's. The instrumented runtime calls tz_g82_at each time a close
// is about to wait. In order 4 of tz_g80_orders below, that is what lets the counted call go on (step 4 to 5).
// The harness is also the scheduler's hooks around the calls that may wait for the system (TZ08), and counts how
// deep the calling thread is in them: a close waits inside such a section, where a tzroutine has let its P go, so
// that the call it waits for can go on with one P.
struct tz_g82_close { int64_t handle, status, closes, listener; int port; _Atomic int done; tz_thread thread; };
static struct tz_g82_close tz_g82_closer;
static _Atomic int tz_g82_waits;
static _Atomic int tz_g80_step;
static _Thread_local int tz_g82_blocking;

static void tz_g82_enter_hook(void) { tz_g82_blocking++; }

void tz_g82_at(void) {
    assert(tz_g82_blocking > 0 && "a close waits inside TZ_BLOCKING_ENTER and TZ_BLOCKING_EXIT");
    int counted = 4;
    atomic_compare_exchange_strong(&tz_g80_step, &counted, 5);
    atomic_fetch_add(&tz_g82_waits, 1);
}

// Closes the handle, says how many descriptors were closed by the time the close returned, and, for a listener
// (port not 0), listens on its port again at once: the port is free when the descriptor is closed.
#if defined(_WIN32)
static DWORD WINAPI tz_g82_close_thread(LPVOID arg) {
#else
static void *tz_g82_close_thread(void *arg) {
#endif
    struct tz_g82_close *closer = (struct tz_g82_close *)arg;
    closer->status = tsuzuri_net_close(0, closer->handle);
    closer->closes = atomic_load(&tz_g80_closes) - closer->closes;
    if (closer->port != 0) {
        struct tz_net_buffer names;
        closer->listener = tsuzuri_net_open(&names, 1, closer->port, 0, LOOPBACK, -1);
        if (closer->listener > 0) tsuzuri_free(names.data);
    }
    atomic_store(&closer->done, 1);
    return 0;
}

static void tz_g82_close_start(int64_t handle, int port) {
    struct tz_g82_close *closer = &tz_g82_closer;
    closer->handle = handle;
    closer->port = port;
    closer->listener = 0;
    closer->closes = atomic_load(&tz_g80_closes);
    atomic_store(&closer->done, 0);
#if defined(_WIN32)
    closer->thread = CreateThread(NULL, 0, tz_g82_close_thread, closer, 0, NULL);
    assert(closer->thread != NULL);
#else
    assert(pthread_create(&closer->thread, NULL, tz_g82_close_thread, closer) == 0);
#endif
}

// The close that tz_g82_close_start started has returned: it succeeded, its descriptor (and no other) was closed by
// the time it returned, and the port of a listener could be listened on again.
static void tz_g82_close_end(void) {
    struct tz_g82_close *closer = &tz_g82_closer;
#if defined(_WIN32)
    assert(WaitForSingleObject(closer->thread, INFINITE) == WAIT_OBJECT_0);
    CloseHandle(closer->thread);
#else
    assert(pthread_join(closer->thread, NULL) == 0);
#endif
    if (closer->status != 0 || closer->closes != 1 || closer->listener < 0) {
        fprintf(stderr, "g82: a close during a call: status %lld, %lld closes when it returned, listening again %lld\\n",
                (long long)closer->status, (long long)closer->closes, (long long)closer->listener);
    }
    assert(closer->status == 0 && closer->closes == 1 && "the descriptor is closed when the close returns");
    if (closer->port != 0) {
        assert(closer->listener > 0 && "the port of a closed listener is free");
        assert(tsuzuri_net_close(0, closer->listener) == 0);
    }
}

// Closes the handle from another thread while the calling thread is counted in its slot, and returns when that close
// waits for the count: it has not returned, and the descriptor is open. tz_g82_close_end comes after the call.
static void tz_g82_close_behind(int64_t handle, int port) {
    int waits = atomic_load(&tz_g82_waits);
    int64_t closes = atomic_load(&tz_g80_closes);
    tz_g82_close_start(handle, port);
    while (atomic_load(&tz_g82_waits) == waits) {
        assert(!atomic_load(&tz_g82_closer.done) && "a close does not return while a call is counted in its slot");
        tz_yield_os();
    }
    assert(atomic_load(&tz_g80_closes) == closes && "the descriptor stays open while a call is counted");
}

// G80: what the next call on tz_g80_victim finds done after it has looked its handle up and before its system call
// (once). The handle is closed (by a thread that waits for the call, G82), and a socket of the same kind is open and
// has something to take: a connection (stranger_peer connects, stranger accepts, and a byte 'S' waits at
// stranger_peer), or a listener with a connection in its queue. The descriptor of the victim is open until the call
// has left, so the new socket cannot get its number.
static int64_t tz_g80_victim, tz_g80_listener, tz_g80_stranger, tz_g80_stranger_peer;
static int tz_g80_port, tz_g80_listens, tz_g80_victim_port;

static void tz_g80_pinned(int64_t handle) {
    if (handle == 0 || handle != tz_g80_victim) return;
    tz_g80_victim = 0;
    tz_g82_close_behind(handle, tz_g80_listens ? tz_g80_victim_port : 0);
    if (tz_g80_listens) {
        struct tz_net_buffer names;
        tz_g80_stranger = tsuzuri_net_open(&names, 1, 0, 0, LOOPBACK, -1);
        assert(tz_g80_stranger > 0);
        tz_g80_stranger_peer = tz_connect((names.data[2] << 8) | names.data[3]);
        tsuzuri_free(names.data);
    } else {
        tz_g80_stranger_peer = tz_connect(tz_g80_port);
        tz_g80_stranger = tz_accept(tz_g80_listener);
        assert(tsuzuri_net_write(0, tz_g80_stranger, (const unsigned char *)"S", 1, 0, 0, 0, 5000) == 0);
    }
    tz_wait_readable(tz_g80_listens ? tz_g80_stranger : tz_g80_stranger_peer);
}

// A write that finds its stream closed in the window still goes to the connection it was called for, or fails; a read
// or an accept reports the closed handle. The socket that was opened in the window keeps what is its own: the first
// byte that reaches the stranger is the stranger's peer's, and the stranger's peer reads its 'S'.
static void tz_g80_cases(int64_t listener, int port) {
    struct tz_net_buffer bytes;
    unsigned char direct[4];
    tz_g80_listener = listener;
    tz_g80_port = port;
    for (int op = 0; op < 5; op++) {
        int64_t peer = 0, victim;
        tz_g80_listens = op == 4;
        if (tz_g80_listens) {
            struct tz_net_buffer names;
            victim = tsuzuri_net_open(&names, 1, 0, 0, LOOPBACK, -1);
            assert(victim > 0);
            tz_g80_victim_port = (names.data[2] << 8) | names.data[3];
            tsuzuri_free(names.data);
        } else {
            peer = tz_connect(port);
            victim = tz_accept(listener);
        }
        tz_g80_victim = victim;
        if (op < 2) {
            const struct tz_net_buffer parts[2] = {{(unsigned char *)"G8", 2}, {(unsigned char *)"0!", 2}};
            int64_t status = op == 0 ? tsuzuri_net_write(0, victim, (const unsigned char *)"G80!", 4, 0, 0, 0, 5000)
                                     : tsuzuri_net_write_vectored(0, victim, parts, 2, 5000);
            if (status != 0) fprintf(stderr, "g80: case %d: status %lld\\n", op, (long long)status);
            assert(tz_g80_victim == 0 && (status == 0 || status == BAD_HANDLE));
            tz_g82_close_end();
            int64_t got = 0;
            while (status == 0 && got < 4) {
                int64_t count = tsuzuri_net_read_into(peer, direct + got, 4 - got, 5000);
                if (count <= 0) fprintf(stderr, "g80: case %d: the peer read %lld after %lld bytes\\n", op, (long long)count, (long long)got);
                assert(count > 0);
                got += count;
            }
            assert(status != 0 || (direct[0] == 'G' && direct[1] == '8' && direct[2] == '0' && direct[3] == '!'));
            assert(tsuzuri_net_write(0, tz_g80_stranger_peer, (const unsigned char *)"M", 1, 0, 0, 0, 5000) == 0);
            assert(tsuzuri_net_read_into(tz_g80_stranger, direct, 1, 5000) == 1);
            if (direct[0] != 'M') fprintf(stderr, "g80: case %d: the stranger read %d\\n", op, direct[0]);
            assert(direct[0] == 'M' && "the write did not reach the socket that was opened meanwhile");
        } else {
            int64_t status = op == 2 ? tsuzuri_net_read(&bytes, 0, victim, 16, 5000)
                : op == 3 ? -tsuzuri_net_read_into(victim, direct, 4, 5000)
                : -tsuzuri_net_accept(&bytes, victim, 5000);
            if (status != BAD_HANDLE) fprintf(stderr, "g80: case %d: status %lld\\n", op, (long long)status);
            assert(tz_g80_victim == 0 && status == BAD_HANDLE && "the call did not take what belongs to the socket that was opened meanwhile");
            tz_g82_close_end();
            if (tz_g80_listens) {
                int64_t accepted = tz_accept(tz_g80_stranger);
                assert(tsuzuri_net_close(0, accepted) == 0);
            } else {
                assert(tsuzuri_net_read_into(tz_g80_stranger_peer, direct, 1, 5000) == 1 && direct[0] == 'S');
            }
        }
        assert(tsuzuri_net_close(0, victim) == BAD_HANDLE);
        if (peer != 0) assert(tsuzuri_net_close(0, peer) == 0);
        assert(tsuzuri_net_close(0, tz_g80_stranger) == 0);
        assert(tsuzuri_net_close(0, tz_g80_stranger_peer) == 0);
    }
}

// G80: the orders of a close and a call's count that tz_net_pin and tz_net_close_slot decide between. The call is a
// read of tz_g80_target; the instrumented runtime calls tz_g80_at before the count (TZ_G80_LOOKED: the handle was seen
// open), after it (TZ_G80_COUNTED: before the handle is looked at again), at the end of a pin (TZ_G80_PINNED: the cases
// above), and before the compare-exchange that takes the close of a descriptor (TZ_G80_FINISHING).
enum { TZ_G80_LOOKED, TZ_G80_COUNTED, TZ_G80_PINNED, TZ_G80_FINISHING };
// 1. The handle is closed after the count: the close waits with the descriptor open, and closes it when the call,
//    which finds the handle changed, has left.
// 2. The handle is closed before the count: the close closes the descriptor, and the count that comes after it, in
//    a slot that is free, closes nothing.
// 3. As 2, and a new socket, with a byte to read, takes the slot before the count. The new socket is closed after the
//    count: its close waits for the stale count with its descriptor open, and closes it when the call, which does
//    not read the byte, has left.
// 4. Two threads. The close reads the count before the call's count is in and takes the descriptor's close after it:
//    the compare-exchange fails, and the close waits for the call and then closes the descriptor.
enum { TZ_G80_COUNTED_CLOSE = 1, TZ_G80_LOOKED_CLOSE, TZ_G80_REUSED, TZ_G80_HANDOFF, TZ_G80_REUSED_COUNTED };
static int tz_g80_mode;
static int64_t tz_g80_target;
// Order 4 (tz_g80_step): 1 the call starts, 2 it saw the handle open (the close may start), 3 the close read the
// count (the call may count), 4 the count is in (the close may go on), 5 the close waits for it (the call may go on).

void tz_g80_at(int point, int64_t handle) {
    if (point == TZ_G80_PINNED) {
        tz_g80_pinned(handle);
        return;
    }
    int mode = tz_g80_mode;
    if (mode == 0 || (point != TZ_G80_FINISHING && handle != tz_g80_target)) return;
    if (mode == TZ_G80_HANDOFF) {
        int step = point == TZ_G80_LOOKED ? 1 : point == TZ_G80_FINISHING ? 2 : 3;
        int expected = step;
        if (!atomic_compare_exchange_strong(&tz_g80_step, &expected, step + 1)) return;
        while (atomic_load(&tz_g80_step) != step + 2) tz_yield_os();
        return;
    }
    int64_t closes = atomic_load(&tz_g80_closes);
    if (mode == TZ_G80_COUNTED_CLOSE && point == TZ_G80_COUNTED) {
        tz_g80_mode = 0;
        tz_g82_close_behind(handle, 0);
    } else if ((mode == TZ_G80_LOOKED_CLOSE || mode == TZ_G80_REUSED) && point == TZ_G80_LOOKED) {
        tz_g80_mode = mode == TZ_G80_REUSED ? TZ_G80_REUSED_COUNTED : 0;
        assert(tsuzuri_net_close(0, handle) == 0);
        assert(atomic_load(&tz_g80_closes) == closes + 1 && "nothing is counted: the close closes the descriptor");
        if (mode == TZ_G80_REUSED) {
            tz_g80_stranger_peer = tz_connect(tz_g80_port);
            tz_g80_stranger = tz_accept(tz_g80_listener);
            assert((uint32_t)tz_g80_stranger_peer == (uint32_t)handle && "the new socket has the slot of the closed one");
            assert(tsuzuri_net_write(0, tz_g80_stranger, (const unsigned char *)"S", 1, 0, 0, 0, 5000) == 0);
            tz_wait_readable(tz_g80_stranger_peer);
        }
    } else if (mode == TZ_G80_REUSED_COUNTED && point == TZ_G80_COUNTED) {
        tz_g80_mode = 0;
        tz_g82_close_behind(tz_g80_stranger_peer, 0);
    }
}

struct tz_g80_call { int64_t handle; int64_t status; };

#if defined(_WIN32)
static DWORD WINAPI tz_g80_reader(LPVOID arg) {
#else
static void *tz_g80_reader(void *arg) {
#endif
    struct tz_g80_call *call = (struct tz_g80_call *)arg;
    unsigned char byte;
    call->status = -tsuzuri_net_read_into(call->handle, &byte, 1, 5000);
    return 0;
}

// In every order the call reports the closed handle, each descriptor is closed exactly once (the count of closes, and
// the peer reads the end of the stream), and the slot is free once: the next two sockets get two slots that work.
static void tz_g80_orders(int64_t listener, int port) {
    unsigned char byte = 0;
    tz_g80_listener = listener;
    tz_g80_port = port;
    for (int mode = TZ_G80_COUNTED_CLOSE; mode <= TZ_G80_HANDOFF; mode++) {
        int64_t peer = tz_connect(port), victim = tz_accept(listener);
        int64_t closes = atomic_load(&tz_g80_closes), status;
        tz_g80_target = victim;
        if (mode == TZ_G80_HANDOFF) {
            struct tz_g80_call call = {victim, 0};
            tz_thread thread;
            atomic_store(&tz_g80_step, 1);
            tz_g80_mode = mode;
#if defined(_WIN32)
            thread = CreateThread(NULL, 0, tz_g80_reader, &call, 0, NULL);
            assert(thread != NULL);
#else
            assert(pthread_create(&thread, NULL, tz_g80_reader, &call) == 0);
#endif
            while (atomic_load(&tz_g80_step) != 2) tz_yield_os();
            assert(tsuzuri_net_close(0, victim) == 0);
            assert(atomic_load(&tz_g80_step) == 5 && atomic_load(&tz_g80_closes) == closes + 1 && "the close waited for the call whose count came in, and closed the descriptor");
#if defined(_WIN32)
            assert(WaitForSingleObject(thread, INFINITE) == WAIT_OBJECT_0);
            CloseHandle(thread);
#else
            assert(pthread_join(thread, NULL) == 0);
#endif
            status = call.status;
        } else {
            tz_g80_mode = mode;
            status = -tsuzuri_net_read_into(victim, &byte, 1, 5000);
            assert(tz_g80_mode == 0 && "the order was made");
            if (mode != TZ_G80_LOOKED_CLOSE) tz_g82_close_end();
        }
        tz_g80_mode = 0;
        int64_t closed = atomic_load(&tz_g80_closes) - closes;
        if (status != BAD_HANDLE || closed != (mode == TZ_G80_REUSED ? 2 : 1)) {
            fprintf(stderr, "g80: order %d: status %lld, %lld closes\\n", mode, (long long)status, (long long)closed);
        }
        assert(status == BAD_HANDLE && closed == (mode == TZ_G80_REUSED ? 2 : 1));
        assert(tsuzuri_net_read_into(peer, &byte, 1, 5000) == 0 && "the victim's descriptor is closed");
        if (mode == TZ_G80_REUSED) {
            // The end of the stream, or the reset of a close that left the byte unread.
            int64_t end = tsuzuri_net_read_into(tz_g80_stranger, &byte, 1, 5000);
            if (end != 0 && end != -RESET) fprintf(stderr, "g80: order %d: the new socket's peer read %lld\\n", mode, (long long)end);
            assert((end == 0 || end == -RESET) && "the new socket's descriptor is closed");
            assert(tsuzuri_net_close(0, tz_g80_stranger_peer) == BAD_HANDLE);
            assert(tsuzuri_net_close(0, tz_g80_stranger) == 0);
        }
        assert(tsuzuri_net_close(0, victim) == BAD_HANDLE);
        assert(tsuzuri_net_close(0, peer) == 0);
        int64_t first = tz_connect(port), second = tz_accept(listener);
        assert((uint32_t)first != (uint32_t)second && "no slot was freed twice");
        assert(tsuzuri_net_write(0, first, (const unsigned char *)"T", 1, 0, 0, 0, 5000) == 0);
        assert(tsuzuri_net_read_into(second, &byte, 1, 5000) == 1 && byte == 'T');
        assert(tsuzuri_net_close(0, first) == 0);
        assert(tsuzuri_net_close(0, second) == 0);
    }
}

// G83: the waits here poll (no scheduler has set the hooks of the netpoller), and a poll does not end when another
// thread closes its descriptor (macOS, Linux). The instrumented runtime calls tz_g83_at before each poll of a wait,
// when the wait is in the list of its slot, and tz_g83_leaving when a wait that polled leaves the list.
enum { TZ_G83_READ_INTO, TZ_G83_DATAGRAM, TZ_G83_ACCEPT, TZ_G83_KINDS };
static const char *const tz_g83_names[TZ_G83_KINDS] = {"a stream", "a datagram socket", "a listener"};
struct tz_g83_call { int kind; int64_t handle; int64_t status; _Atomic int done; tz_thread thread; };
static _Atomic int64_t tz_g83_watched; // the handle whose polls tz_g83_polls counts
static _Atomic int tz_g83_polls;
// The handle that another thread closes when its wait is about to poll, and the port that the closing thread listens
// on again at once (0: none). The close wakes the wait and waits until it has left its poll (G82): it has not
// returned, and the descriptor is open, when the wait goes on to its poll.
static _Atomic int64_t tz_g83_held;
static int tz_g83_held_port;

void tz_g83_at(int64_t handle) {
    if (handle == 0) return;
    if (handle == atomic_load(&tz_g83_watched)) atomic_fetch_add(&tz_g83_polls, 1);
    if (handle != atomic_load(&tz_g83_held)) return;
    atomic_store(&tz_g83_held, 0);
    tz_g82_close_behind(handle, tz_g83_held_port);
}

// A wait leaves the list before TZ_BLOCKING_EXIT, where a tzroutine waits for a P: until a woken wait has left, the
// wake channel is readable for every wait in poll of the process, and the close of its handle waits for it.
void tz_g83_leaving(void) {
    assert(tz_g82_blocking > 0 && "a wait that polled leaves the list of its slot inside TZ_BLOCKING_ENTER and TZ_BLOCKING_EXIT");
}

#if defined(_WIN32)
static DWORD WINAPI tz_g83_waiter(LPVOID arg) {
#else
static void *tz_g83_waiter(void *arg) {
#endif
    struct tz_g83_call *call = (struct tz_g83_call *)arg;
    struct tz_net_buffer bytes;
    unsigned char byte;
    call->status = call->kind == TZ_G83_READ_INTO ? -tsuzuri_net_read_into(call->handle, &byte, 1, -1)
        : call->kind == TZ_G83_DATAGRAM ? tsuzuri_net_read(&bytes, 1, call->handle, 16, -1)
        : -tsuzuri_net_accept(&bytes, call->handle, -1);
    atomic_store(&call->done, 1);
    return 0;
}

static void tz_g83_start(struct tz_g83_call *call, int kind, int64_t handle) {
    call->kind = kind;
    call->handle = handle;
    call->status = 0;
    atomic_store(&call->done, 0);
#if defined(_WIN32)
    call->thread = CreateThread(NULL, 0, tz_g83_waiter, call, 0, NULL);
    assert(call->thread != NULL);
#else
    assert(pthread_create(&call->thread, NULL, tz_g83_waiter, call) == 0);
#endif
}

// The wait has no deadline: one that the close does not end never returns, so the test gives up after 1,000 sleeps of
// 20 ms (Windows rounds a sleep up to its timer tick).
static void tz_g83_closed(struct tz_g83_call *call, const char *what) {
    for (int waited = 0; !atomic_load(&call->done); waited++) {
        if (waited == 1000) {
            fprintf(stderr, "g83: %s on %s did not end after the close of its handle\\n", what, tz_g83_names[call->kind]);
            exit(1);
        }
        tz_sleep_ms(20);
    }
#if defined(_WIN32)
    assert(WaitForSingleObject(call->thread, INFINITE) == WAIT_OBJECT_0);
    CloseHandle(call->thread);
#else
    assert(pthread_join(call->thread, NULL) == 0);
#endif
    if (call->status != BAD_HANDLE) fprintf(stderr, "g83: %s on %s: status %lld\\n", what, tz_g83_names[call->kind], (long long)call->status);
    assert(call->status == BAD_HANDLE);
}

static void tz_g83_waits(int64_t listener, int port) {
    struct tz_net_buffer names;
    // 0 to 2: a thread waits to read a stream, to receive a datagram, and to accept, and the main thread closes the
    // handle. 3: two threads wait to read one stream. The close comes 100 ms after the waits were at their polls, so
    // that a runtime whose close does not wake a poll fails here; one that does passes whatever the order is.
    // The port of the listener is listened on again at once after its close (G82): the close has waited for the
    // thread to leave its poll, which on Linux keeps the socket bound until then.
    for (int round = 0; round <= TZ_G83_KINDS; round++) {
        int kind = round == TZ_G83_KINDS ? TZ_G83_READ_INTO : round;
        int waiters = round == TZ_G83_KINDS ? 2 : 1;
        int64_t peer = 0, victim;
        int victim_port = 0;
        if (kind == TZ_G83_READ_INTO) {
            peer = tz_connect(port);
            victim = tz_accept(listener);
        } else {
            victim = tsuzuri_net_open(&names, kind == TZ_G83_DATAGRAM ? 2 : 1, 0, 0, LOOPBACK, -1);
            assert(victim > 0);
            victim_port = (names.data[2] << 8) | names.data[3];
            tsuzuri_free(names.data);
        }
        struct tz_g83_call calls[2];
        atomic_store(&tz_g83_polls, 0);
        atomic_store(&tz_g83_watched, victim);
        for (int index = 0; index < waiters; index++) tz_g83_start(&calls[index], kind, victim);
        while (atomic_load(&tz_g83_polls) < waiters) tz_yield_os();
        tz_sleep_ms(100);
        assert(tsuzuri_net_close(0, victim) == 0);
        if (kind == TZ_G83_ACCEPT) {
            int64_t again = tsuzuri_net_open(&names, 1, victim_port, 0, LOOPBACK, -1);
            if (again <= 0) fprintf(stderr, "g82: listening again at once after the close of a listener that a wait polled: %lld\\n", (long long)again);
            assert(again > 0 && "the port of a closed listener is free");
            tsuzuri_free(names.data);
            assert(tsuzuri_net_close(0, again) == 0);
        }
        for (int index = 0; index < waiters; index++) tz_g83_closed(&calls[index], waiters == 2 ? "one of two waits" : "a wait");
        atomic_store(&tz_g83_watched, 0);
        if (peer != 0) assert(tsuzuri_net_close(0, peer) == 0);
    }
    // The handle is closed, by another thread, after the wait has seen it open and before its poll (G82). The close
    // does not return, and the descriptor stays open, until the wait has gone through its poll and left: no socket
    // that is opened meanwhile gets the number that the wait polls. When the close returns the descriptor is closed,
    // and the port of the listener can be listened on again at once.
    for (int kind = 0; kind < TZ_G83_KINDS; kind++) {
        int64_t peer = 0, victim;
        tz_g83_held_port = 0;
        if (kind == TZ_G83_READ_INTO) {
            peer = tz_connect(port);
            victim = tz_accept(listener);
        } else {
            victim = tsuzuri_net_open(&names, kind == TZ_G83_DATAGRAM ? 2 : 1, 0, 0, LOOPBACK, -1);
            assert(victim > 0);
            if (kind == TZ_G83_ACCEPT) tz_g83_held_port = (names.data[2] << 8) | names.data[3];
            tsuzuri_free(names.data);
        }
        struct tz_g83_call call;
        atomic_store(&tz_g83_held, victim);
        tz_g83_start(&call, kind, victim);
        tz_g83_closed(&call, "a wait whose handle was closed before its poll");
        assert(atomic_load(&tz_g83_held) == 0 && "the wait reached its poll");
        tz_g82_close_end();
        assert(tsuzuri_net_close(0, victim) == BAD_HANDLE);
        if (peer != 0) assert(tsuzuri_net_close(0, peer) == 0);
    }
}

// G82: a send_file ends its count before TZ_BLOCKING_EXIT, where a tzroutine waits for a P. In the first exit of the
// send_file (its system call is over, and a tzroutine would have no P yet) another thread closes the stream, and
// that close returns, with the descriptor closed, before the exit goes on.
static _Atomic int64_t tz_g82_sending;

static void tz_g82_exit_hook(void) {
    tz_g82_blocking--;
    int64_t stream = atomic_exchange(&tz_g82_sending, 0);
    if (stream == 0) return;
    tz_g82_close_start(stream, 0);
    for (int waited = 0; !atomic_load(&tz_g82_closer.done); waited++) {
        if (waited == 1000) {
            fprintf(stderr, "g82: the close of a stream did not return while its send_file was leaving its system call\\n");
            exit(1);
        }
        tz_sleep_ms(20);
    }
    tz_g82_close_end();
}

static void tz_g82_send_file(int64_t listener, int port, const char *path) {
#if defined(_WIN32)
    HANDLE file = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    assert(file != INVALID_HANDLE_VALUE);
#else
    int file = open(path, O_RDONLY);
    assert(file >= 0);
#endif
    int64_t peer = tz_connect(port), stream = tz_accept(listener);
    atomic_store(&tz_g82_sending, stream);
    int64_t sent = tsuzuri_net_send_file(0, stream, (int64_t)(intptr_t)file, 0, 4, 5000);
    assert(atomic_load(&tz_g82_sending) == 0 && "the send_file went through its system call");
    if (sent != 4) fprintf(stderr, "g82: the send_file whose stream was closed: %lld\\n", (long long)sent);
#if defined(_WIN32)
    // The close ends the request that TransmitFile had taken, and the call may report that.
    assert(sent == 4 || sent < 0);
    assert(CloseHandle(file));
#else
    assert(sent == 4);
    assert(close(file) == 0);
#endif
    assert(tsuzuri_net_close(0, stream) == BAD_HANDLE);
    assert(tsuzuri_net_close(0, peer) == 0);
}

int main(int argc, char **argv) {
    assert(argc == 2 && "the path of a file of 4 bytes");
    atomic_store(&tsuzuri_blocking_enter_hook, tz_g82_enter_hook);
    atomic_store(&tsuzuri_blocking_exit_hook, tz_g82_exit_hook);
    struct tz_net_buffer names, bytes;
    int64_t listener = tsuzuri_net_open(&names, 1, 0, 0, LOOPBACK, -1);
    assert(listener > 0);
    int port = (names.data[2] << 8) | names.data[3];
    tsuzuri_free(names.data);

    int64_t client = tsuzuri_net_open(&names, 0, port, 0, LOOPBACK, 5000);
    assert(client > 0);
    tsuzuri_free(names.data);

    // The connection is in the accept queue, so accept succeeds immediately:
    // 1 lock call (tz_net_register for the accepted socket) and 0 clock calls.
    tz_wait_readable(listener);
    atomic_store(&tz_pr11_clock_calls, 0);
    atomic_store(&tz_pr11_lock_calls, 0);
    int64_t server = tsuzuri_net_accept(&names, listener, 5000);
    assert(server > 0);
    tsuzuri_free(names.data);
    assert(atomic_load(&tz_pr11_clock_calls) == 0);
    assert(atomic_load(&tz_pr11_lock_calls) == 1);

    // Send 1 + 64*4 bytes in one segment and read the 1-byte header so the remaining 256 bytes are
    // guaranteed to sit in server's receive buffer with no timing dependency.
    unsigned char seeded[1 + 64 * 4];
    for (size_t idx = 0; idx < sizeof seeded; idx++) seeded[idx] = (unsigned char)(idx & 0xff);
    assert(tsuzuri_net_write(0, client, seeded, (int64_t)sizeof seeded, 0, 0, 0, 5000) == 0);
    assert(tsuzuri_net_read(&bytes, 0, server, 1, 5000) == 0 && bytes.length == 1);
    tsuzuri_free(bytes.data);

    // Immediate write + read with positive timeout: 0 clock calls and 0 lock calls!
    const unsigned char ping[4] = {'P', 'I', 'N', 'G'};
    atomic_store(&tz_pr11_clock_calls, 0);
    atomic_store(&tz_pr11_lock_calls, 0);
    for (int i = 0; i < 64; i++) {
        assert(tsuzuri_net_write(0, server, ping, 4, 0, 0, 0, 5000) == 0);
        assert(tsuzuri_net_read(&bytes, 0, server, 4, 5000) == 0 && bytes.length == 4);
        tsuzuri_free(bytes.data);
    }
    assert(atomic_load(&tz_pr11_clock_calls) == 0);
    assert(atomic_load(&tz_pr11_lock_calls) == 0);
    int64_t drained = 0;
    while (drained < 256) {
        assert(tsuzuri_net_read(&bytes, 0, client, 256 - drained, 5000) == 0 && bytes.length > 0);
        drained += bytes.length;
        tsuzuri_free(bytes.data);
    }

    // timeout == 0 (try once) on empty socket: 0 clock calls and 0 lock calls!
    atomic_store(&tz_pr11_clock_calls, 0);
    atomic_store(&tz_pr11_lock_calls, 0);
    assert(tsuzuri_net_read(&bytes, 0, server, 4, 0) == PENDING);
    assert(atomic_load(&tz_pr11_clock_calls) == 0);
    assert(atomic_load(&tz_pr11_lock_calls) == 0);

    // Partial stream write followed by slow WOULD_BLOCK preserves call-wide timeout deadline:
    // first send writes 4/8 bytes and anchors deadline (+15 ms); second send stalls 40 ms and
    // returns WOULD_BLOCK, which must fail with TIMED_OUT instead of starting a fresh 15 ms wait.
    const unsigned char ping8[8] = {'P', 'I', 'N', 'G', 'P', 'O', 'N', 'G'};
    atomic_store(&tz_pr11_partial_mode, 1);
    assert(tsuzuri_net_write(0, server, ping8, 8, 0, 0, 0, 15) == TIMED_OUT);
    assert(atomic_load(&tz_pr11_partial_mode) == 0);
    int64_t partial_drained = 0;
    while (partial_drained < 4) {
        assert(tsuzuri_net_read(&bytes, 0, client, 4 - partial_drained, 5000) == 0 && bytes.length > 0);
        partial_drained += bytes.length;
        tsuzuri_free(bytes.data);
    }

    // Real timeout (20 ms): lazy deadline initializes on first wait, 0 table lock calls.
    atomic_store(&tz_pr11_clock_calls, 0);
    atomic_store(&tz_pr11_lock_calls, 0);
    assert(tsuzuri_net_read(&bytes, 0, server, 4, 20) == TIMED_OUT);
    assert(atomic_load(&tz_pr11_clock_calls) >= 1 && atomic_load(&tz_pr11_lock_calls) == 0);

    // E22: tsuzuri_net_read_into fast path (0 clock, 0 lock, empty/NULL slice, try-once PENDING) + TCP_NODELAY.
    assert(tsuzuri_net_option(1, client, 1) == 0);
    assert(tsuzuri_net_option(0, client, 0) == 1);
    assert(tsuzuri_net_option(1, client, 0) == 0);
    assert(tsuzuri_net_option(0, client, 0) == 0);
    assert(tsuzuri_net_option(1, listener, 1) < 0);
    assert(tsuzuri_net_option(2, client, 5000) == 0);
    assert(tsuzuri_net_option(2, client, -1) == 0);
    assert(tsuzuri_net_option(2, client, 0) == -(INT64_C(4) << 32));
    assert(tsuzuri_net_option(3, client, 0) == -(INT64_C(4) << 32));
    assert(tsuzuri_net_option(1, client, 2) == -(INT64_C(4) << 32));
    atomic_store(&tz_pr11_clock_calls, 0);
    atomic_store(&tz_pr11_lock_calls, 0);
    assert(tsuzuri_net_read_into(server, NULL, 0, 5000) == 0);
    assert(tsuzuri_net_read_into(server, NULL, -1, 5000) == -(INT64_C(4) << 32));
    unsigned char direct[4] = {0, 0, 0, 0};
    assert(tsuzuri_net_read_into(server, direct, 4, 0) == -PENDING);
    assert(tsuzuri_net_write(0, client, ping, 4, 0, 0, 0, 5000) == 0);
    int64_t direct_got = 0;
    while (direct_got < 4) {
        int64_t n = tsuzuri_net_read_into(server, direct + direct_got, 4 - direct_got, 5000);
        assert(n > 0);
        direct_got += n;
    }
    assert(direct[0] == 'P' && direct[1] == 'I' && direct[2] == 'N' && direct[3] == 'G');
    assert(atomic_load(&tz_pr11_lock_calls) == 0);

    tz_g80_cases(listener, port);
    tz_g80_orders(listener, port);
    tz_g83_waits(listener, port);
    tz_g82_send_file(listener, port, argv[1]);

    // Multi-chunk growth (> 256 concurrent sockets) + concurrent lock-free readers and writers racing with
    // close/reopen (G80: no byte crosses to another connection).
    int can_bulk = tz_ensure_nofile(340);
    int64_t bulk[280];
    if (can_bulk) {
        for (int i = 0; i < 280; i++) {
            bulk[i] = tsuzuri_net_open(&names, 2, 0, 0, LOOPBACK, -1);
            assert(bulk[i] > 0);
            tsuzuri_free(names.data);
        }
    }
    // The connection that the churn starts with is a new one, whose bytes are all its tag.
    assert(tsuzuri_net_close(0, server) == 0);
    assert(tsuzuri_net_close(0, client) == 0);
    int64_t slot_peer = tz_connect(port);
    _Atomic int64_t shared_slot = tz_accept(listener);
    _Atomic int stop = 0;
    tz_thread readers[6];
    struct reader_ctx ctx = {&shared_slot, &stop};
    for (int t = 0; t < 6; t++) {
#if defined(_WIN32)
        readers[t] = CreateThread(NULL, 0, t < 4 ? reader_thread : writer_thread, &ctx, 0, NULL);
        assert(readers[t] != NULL);
#else
        assert(pthread_create(&readers[t], NULL, t < 4 ? reader_thread : writer_thread, &ctx) == 0);
#endif
    }
    for (int round = 0; round < 60; round++) {
        int64_t c2 = tz_connect(port);
        int64_t s2 = tz_accept(listener);
        int64_t prev = atomic_exchange_explicit(&shared_slot, s2, memory_order_acq_rel);
        assert(tsuzuri_net_close(0, prev) == 0);
        // What the writers sent on the closed handle is all that its peer gets, to the end of the stream (or to the
        // reset of a close that left bytes unread).
        for (;;) {
            int64_t count = tsuzuri_net_read_into(slot_peer, direct, 4, 5000);
            if (count <= 0) break;
            for (int64_t i = 0; i < count; i++) assert(direct[i] == tz_tag(prev) && "a write went to another connection");
        }
        assert(tsuzuri_net_close(0, slot_peer) == 0);
        const unsigned char tags[4] = {tz_tag(s2), tz_tag(s2), tz_tag(s2), tz_tag(s2)};
        assert(tsuzuri_net_write(0, c2, tags, 4, 0, 0, 0, 5000) == 0);
        slot_peer = c2;
    }
    atomic_store_explicit(&stop, 1, memory_order_release);
    for (int t = 0; t < 6; t++) {
#if defined(_WIN32)
        assert(WaitForSingleObject(readers[t], INFINITE) == WAIT_OBJECT_0);
        CloseHandle(readers[t]);
#else
        assert(pthread_join(readers[t], NULL) == 0);
#endif
    }
    assert(tsuzuri_net_close(0, atomic_load(&shared_slot)) == 0);
    assert(tsuzuri_net_close(0, slot_peer) == 0);
    if (can_bulk) {
        for (int i = 0; i < 280; i++) assert(tsuzuri_net_close(0, bulk[i]) == 0);
    }
    assert(tsuzuri_net_close(0, listener) == 0);
    printf("pr11 fastpath runtime passed\\n");
    return 0;
}
`);
    const fastpathLibs = process.platform === "win32" ? ["-lws2_32"] : ["-pthread"];
    const sentFile = join(root, "g82-send.bin");
    writeFileSync(sentFile, "G82!");
    for (const [name, flags] of configurations) {
      const exe = join(root, `net-pr11-${name || "plain"}${process.platform === "win32" ? ".exe" : ""}`);
      execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O2", "-g", "-fno-omit-frame-pointer", ...flags, ...fastpathLibs, fastpathHarness, fastpathNet, "-o", exe]);
      const result = execute(exe, [sentFile], { env: { ...process.env, ASAN_OPTIONS: "detect_stack_use_after_return=1", TSAN_OPTIONS: "halt_on_error=1" } });
      assert.match(result.stdout, /pr11 fastpath runtime passed/);
    }

    // G92: Linux io_uring netpoller latent defect regressions:
    // 1. Non-EINTR io_uring_enter failure in tzr_uring_submit_one rolls back the unconsumed SQE so
    //    it is not stranded in the SQ ring or submitted on a subsequent tzr_uring_submit_one.
    // 2. Matching-seq -ECANCELED CQE with a waiting tzroutine re-arms (or wakes via
    //    tzr_pd_wake_close when re-arm fails).
    const tzrText = readFileSync("src/runtime/tzroutine.c", "utf8").replace(/\r\n/g, "\n");
    const uringEnterTarget = "entered = syscall(__NR_io_uring_enter, tzr_uring.ring_fd, to_submit, 0u, 0u, (void *)NULL, (size_t)0);";
    assert.equal(tzrText.split(uringEnterTarget).length - 1, 1, "tzr_uring_submit_one io_uring_enter target");
    if (process.platform === "linux") {
      const uringTzr = join(root, "tzroutine-g92.c");
      writeFileSync(
        uringTzr,
        tzrText.replace(uringEnterTarget, "entered = tz_g92_uring_enter(tzr_uring.ring_fd, to_submit, 0u, 0u);"),
      );
      const uringHarness = join(root, "uring-g92-harness.c");
      writeFileSync(uringHarness, `#define _GNU_SOURCE
#include <stdint.h>
#if defined(__linux__)
static long tz_g92_uring_enter(int fd, uint32_t to_submit, uint32_t min_complete, uint32_t flags);
#endif
#include "tzroutine-g92.c"

#undef NDEBUG
#include <assert.h>

#if defined(__linux__)
static _Atomic int tz_g92_fail_errno = 0;

static long tz_g92_uring_enter(int fd, uint32_t to_submit, uint32_t min_complete, uint32_t flags) {
    int err = atomic_exchange_explicit(&tz_g92_fail_errno, 0, memory_order_acq_rel);
    if (err != 0) {
        errno = err;
        return -1;
    }
    return syscall(__NR_io_uring_enter, fd, to_submit, min_complete, flags, (void *)NULL, (size_t)0);
}

static tzr_io_uring_cqe g92_next_cqe(void) {
    for (;;) {
        uint32_t head = atomic_load_explicit(tzr_uring.cq_head, memory_order_relaxed);
        uint32_t tail = atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire);
        if (head != tail) {
            tzr_io_uring_cqe cqe = tzr_uring.cqes[head & tzr_uring.cq_mask];
            atomic_store_explicit(tzr_uring.cq_head, head + 1u, memory_order_release);
            return cqe;
        }
        long got;
        do {
            got = syscall(__NR_io_uring_enter, tzr_uring.ring_fd, 0u, 1u,
                          TZR_IORING_ENTER_GETEVENTS, (void *)NULL, (size_t)0);
        } while (got < 0 && errno == EINTR);
        assert(got >= 0);
    }
}

static void g92_test_submit_rollback(int inject_errno) {
    int efd_fail = eventfd(1, EFD_NONBLOCK | EFD_CLOEXEC);
    int efd_ok = eventfd(1, EFD_NONBLOCK | EFD_CLOEXEC);
    assert(efd_fail >= 0 && efd_ok >= 0);

    uint32_t head_before = atomic_load_explicit(tzr_uring.sq_head, memory_order_acquire);
    uint32_t tail_before = atomic_load_explicit(tzr_uring.sq_tail, memory_order_acquire);
    assert(tail_before == head_before);

    const uint64_t ud_fail = 0x1111222233334444ULL;
    tzr_io_uring_sqe sqe_fail;
    memset(&sqe_fail, 0, sizeof sqe_fail);
    sqe_fail.opcode = TZR_IORING_OP_POLL_ADD;
    sqe_fail.fd = efd_fail;
    sqe_fail.len = 0u;
    sqe_fail.op_flags = (uint32_t)POLLIN;
    sqe_fail.user_data = ud_fail;

    atomic_store_explicit(&tz_g92_fail_errno, inject_errno, memory_order_release);
    assert(tzr_uring_submit_one(&sqe_fail) == -1);
    assert(atomic_load_explicit(tzr_uring.sq_head, memory_order_acquire) == head_before);
    assert(atomic_load_explicit(tzr_uring.sq_tail, memory_order_acquire) == tail_before);

    const uint64_t ud_ok = 0x5555666677778888ULL;
    tzr_io_uring_sqe sqe_ok;
    memset(&sqe_ok, 0, sizeof sqe_ok);
    sqe_ok.opcode = TZR_IORING_OP_POLL_ADD;
    sqe_ok.fd = efd_ok;
    sqe_ok.len = 0u;
    sqe_ok.op_flags = (uint32_t)POLLIN;
    sqe_ok.user_data = ud_ok;

    assert(tzr_uring_submit_one(&sqe_ok) == 0);
    assert(atomic_load_explicit(tzr_uring.sq_head, memory_order_acquire) == tail_before + 1u);
    assert(atomic_load_explicit(tzr_uring.sq_tail, memory_order_acquire) == tail_before + 1u);

    tzr_io_uring_cqe cqe;
    do {
        cqe = g92_next_cqe();
        assert(cqe.user_data != ud_fail);
    } while (cqe.user_data == TZR_URING_UD_IGNORE || cqe.user_data == TZR_URING_UD_PROBE);
    assert(cqe.user_data == ud_ok);
    assert(cqe.res >= 0);
    assert(atomic_load_explicit(tzr_uring.cq_head, memory_order_acquire)
           == atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire));

    close(efd_fail);
    close(efd_ok);
}

static tzr_io_uring_cqe g92_cancel_and_drain(uint64_t key) {
    assert(tzr_uring_cancel_key(key) == 0);
    int saw_ignore = 0;
    int saw_target = 0;
    tzr_io_uring_cqe target = {0};
    while (!saw_ignore || !saw_target) {
        tzr_io_uring_cqe cqe = g92_next_cqe();
        if (cqe.user_data == TZR_URING_UD_PROBE) {
            continue;
        } else if (cqe.user_data == TZR_URING_UD_IGNORE) {
            saw_ignore = 1;
        } else if (cqe.user_data == key) {
            target = cqe;
            saw_target = 1;
        } else {
            assert(0 && "unexpected CQE during cancel drain");
        }
    }
    return target;
}

static void g92_test_ecanceled_waiter(void) {
    int efd = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC);
    assert(efd >= 0);
    tzr_pd *pd = tzr_pd_of((intptr_t)efd, 1);
    assert(pd != NULL);

    tzr_g dummy_g;
    memset(&dummy_g, 0, sizeof dummy_g);
    dummy_g.kind = TZR_KIND_ROUTINE;
    tzr_netwait w = {.g = &dummy_g, .state = TZR_NW_PARKED};

    tzr_lock_acquire(&pd->lock);
    assert(tzr_uring_arm(pd, (intptr_t)efd, 0, 42) == 0);
    uint32_t seq1 = pd->seq[0];
    assert((pd->registered & 1u) != 0u);
    pd->waiter[0] = &w;
    tzr_lock_release(&pd->lock);

    /* Matching-seq -ECANCELED with a waiter re-arms and later delivers readiness. */
    tzr_io_uring_cqe canceled1 = g92_cancel_and_drain(tzr_uring_key((intptr_t)efd, seq1, 0));
    assert(canceled1.res == -ECANCELED);
    assert((canceled1.flags & TZR_IORING_CQE_F_MORE) == 0u);

    tzr_g_list ready1 = {0};
    tzr_uring_handle_cqe(&canceled1, &ready1);
    assert(ready1.head == NULL);
    assert(atomic_load_explicit(&w.state, memory_order_acquire) == TZR_NW_PARKED);

    tzr_lock_acquire(&pd->lock);
    uint32_t seq2 = pd->seq[0];
    assert(seq2 != seq1);
    assert((pd->registered & 1u) != 0u);
    assert(pd->waiter[0] == &w);
    tzr_lock_release(&pd->lock);

    uint64_t one = 1;
    assert(write(efd, &one, sizeof one) == (ssize_t)sizeof one);
    tzr_io_uring_cqe ev = g92_next_cqe();
    assert(ev.user_data == tzr_uring_key((intptr_t)efd, seq2, 0));
    assert(ev.res >= 0);
    assert((ev.flags & TZR_IORING_CQE_F_MORE) != 0u);
    tzr_uring_handle_cqe(&ev, &ready1);
    assert(ready1.head == &dummy_g && ready1.count == 1);
    assert(atomic_load_explicit(&w.state, memory_order_acquire) == TZR_NW_READY);
    tzr_lock_acquire(&pd->lock);
    assert(pd->waiter[0] == NULL);
    tzr_lock_release(&pd->lock);

    uint64_t drained = 0;
    assert(read(efd, &drained, sizeof drained) == (ssize_t)sizeof drained);

    /* Matching-seq -ECANCELED where re-arm fails wakes waiter via tzr_pd_wake_close
     * and rolls back the failed SQE. */
    tzr_io_uring_cqe canceled2 = g92_cancel_and_drain(tzr_uring_key((intptr_t)efd, seq2, 0));
    assert(canceled2.res == -ECANCELED);
    assert((canceled2.flags & TZR_IORING_CQE_F_MORE) == 0u);

    tzr_netwait w2 = {.g = &dummy_g, .state = TZR_NW_PARKED};
    tzr_lock_acquire(&pd->lock);
    pd->ready[0] = 0;
    pd->waiter[0] = &w2;
    tzr_lock_release(&pd->lock);

    uint32_t sq_before = atomic_load_explicit(tzr_uring.sq_tail, memory_order_acquire);
    atomic_store_explicit(&tz_g92_fail_errno, EBUSY, memory_order_release);
    tzr_g_list ready2 = {0};
    tzr_uring_handle_cqe(&canceled2, &ready2);
    assert(ready2.head == &dummy_g && ready2.count == 1);
    assert(atomic_load_explicit(&w2.state, memory_order_acquire) == TZR_NW_READY);
    assert(atomic_load_explicit(tzr_uring.sq_head, memory_order_acquire) == sq_before);
    assert(atomic_load_explicit(tzr_uring.sq_tail, memory_order_acquire) == sq_before);
    tzr_lock_acquire(&pd->lock);
    assert(pd->waiter[0] == NULL);
    assert((pd->registered & 1u) == 0u);
    assert(pd->ready[0] == 0);
    tzr_lock_release(&pd->lock);

    close(efd);
}

int main(void) {
    if (tzr_uring_init() != 0) {
        printf("g92 uring runtime skipped\\n");
        return 0;
    }
    tzr_linux_use_uring = 1;
    g92_test_submit_rollback(EBUSY);
    g92_test_submit_rollback(EAGAIN);
    g92_test_ecanceled_waiter();
    if (tzr_uring.wake_fd >= 0) {
        close(tzr_uring.wake_fd);
        tzr_uring.wake_fd = -1;
    }
    munmap(tzr_uring.sqes, tzr_uring.sqes_sz);
    munmap(tzr_uring.ring_ptr, tzr_uring.ring_sz);
    close(tzr_uring.ring_fd);
    tzr_uring.ring_fd = -1;
    printf("g92 uring runtime passed\\n");
    return 0;
}
#else
int main(void) { return 0; }
#endif
`);
      for (const [name, flags] of configurations) {
        const exe = join(root, `uring-g92-${name || "plain"}`);
        execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O2", "-g", "-fno-omit-frame-pointer", ...flags, "-pthread", uringHarness, "-o", exe]);
        const result = execute(exe, [], { env: { ...process.env, ASAN_OPTIONS: "detect_stack_use_after_return=1", TSAN_OPTIONS: "halt_on_error=1" } });
        assert.match(result.stdout, /g92 uring runtime (passed|skipped)/);
      }
    }

    // G87: Linux io_uring cross-thread multishot POLL_ADD cancellation race regression, plus
    // close-path/re-arm ASYNC_CANCEL failure retry, blocked-poller wakeup, and wake re-arm tests.
    assert.ok(tzrText.includes("sqe.opcode = TZR_IORING_OP_ASYNC_CANCEL;"), "G87: tzr_uring_cancel_key must use IORING_OP_ASYNC_CANCEL");
    const uringGeteventsTarget = "(void)syscall(__NR_io_uring_enter, tzr_uring.ring_fd, 0u, 1u,\n                          TZR_IORING_ENTER_GETEVENTS, (void *)NULL, (size_t)0);";
    assert.equal(tzrText.split(uringGeteventsTarget).length - 1, 1, "tzr_uring_poll GETEVENTS target");
    if (process.platform === "linux") {
      const g87Tzr = join(root, "tzroutine-g87.c");
      writeFileSync(
        g87Tzr,
        tzrText
          .replace(uringEnterTarget, "entered = tz_g87_uring_enter(tzr_uring.ring_fd, to_submit, 0u, 0u);")
          .replace(uringGeteventsTarget, "tz_g87_uring_getevents(tzr_uring.ring_fd);"),
      );
      const g87Harness = join(root, "uring-g87-harness.c");
      writeFileSync(g87Harness, `#define _GNU_SOURCE
#include <stdint.h>
#if defined(__linux__)
static long tz_g87_uring_enter(int fd, uint32_t to_submit, uint32_t min_complete, uint32_t flags);
static void tz_g87_uring_getevents(int fd);
#endif
#include "tzroutine-g87.c"

#undef NDEBUG
#include <arpa/inet.h>
#include <assert.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <sys/socket.h>

#if defined(__linux__)
#define G87_ROUNDS 200

static _Atomic int tz_g87_fail_errno = 0;
static _Atomic int tz_g87_fail_count = 0;
static _Atomic int tz_g87_fail_after = 0;
static _Atomic int tz_g87_at_getevents = 0;

static long tz_g87_uring_enter(int fd, uint32_t to_submit, uint32_t min_complete, uint32_t flags) {
    int count = atomic_load_explicit(&tz_g87_fail_count, memory_order_acquire);
    if (count > 0) {
        int skip = atomic_load_explicit(&tz_g87_fail_after, memory_order_acquire);
        if (skip > 0) {
            atomic_fetch_sub_explicit(&tz_g87_fail_after, 1, memory_order_acq_rel);
        } else {
            atomic_fetch_sub_explicit(&tz_g87_fail_count, 1, memory_order_acq_rel);
            errno = atomic_load_explicit(&tz_g87_fail_errno, memory_order_acquire);
            return -1;
        }
    }
    return syscall(__NR_io_uring_enter, fd, to_submit, min_complete, flags, (void *)NULL, (size_t)0);
}

static void tz_g87_uring_getevents(int fd) {
    atomic_store_explicit(&tz_g87_at_getevents, 1, memory_order_release);
    (void)syscall(__NR_io_uring_enter, fd, 0u, 1u, TZR_IORING_ENTER_GETEVENTS, (void *)NULL, (size_t)0);
}

static void g87_inject_failures(int err, int count, int after) {
    atomic_store_explicit(&tz_g87_fail_errno, err, memory_order_release);
    atomic_store_explicit(&tz_g87_fail_after, after, memory_order_release);
    atomic_store_explicit(&tz_g87_fail_count, count, memory_order_release);
}

typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t cv;
    int server_fd;
    int64_t handle;
    int phase; /* 0 = idle, 1 = arm requested, 2 = armed, 3 = stop */
} g87_armer_state;

static void *g87_armer_thread(void *opaque) {
    g87_armer_state *st = opaque;
    pthread_mutex_lock(&st->mu);
    for (;;) {
        while (st->phase == 0 || st->phase == 2) {
            pthread_cond_wait(&st->cv, &st->mu);
        }
        if (st->phase == 3) break;
        int fd = st->server_fd;
        int64_t handle = st->handle;
        pthread_mutex_unlock(&st->mu);

        tzr_pd *pd = tzr_pd_of((intptr_t)fd, 1);
        assert(pd != NULL);
        tzr_lock_acquire(&pd->lock);
        assert(tzr_uring_arm(pd, (intptr_t)fd, 0, handle) == 0);
        tzr_lock_release(&pd->lock);

        pthread_mutex_lock(&st->mu);
        st->phase = 2;
        pthread_cond_signal(&st->cv);
    }
    pthread_mutex_unlock(&st->mu);
    return NULL;
}

typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t cv;
    int server_fd;
    int drain_first;
    int phase; /* 0 = idle, 1 = close requested, 2 = closed, 3 = stop */
} g87_closer_state;

static void *g87_closer_thread(void *opaque) {
    g87_closer_state *st = opaque;
    pthread_mutex_lock(&st->mu);
    for (;;) {
        while (st->phase == 0 || st->phase == 2) {
            pthread_cond_wait(&st->cv, &st->mu);
        }
        if (st->phase == 3) break;
        int fd = st->server_fd;
        int drain_first = st->drain_first;
        pthread_mutex_unlock(&st->mu);

        if (drain_first) {
            char buf[16];
            (void)recv(fd, buf, sizeof buf, 0);
        }
        tzr_netpoll_close((intptr_t)fd);
        assert(close(fd) == 0);

        pthread_mutex_lock(&st->mu);
        st->phase = 2;
        pthread_cond_signal(&st->cv);
    }
    pthread_mutex_unlock(&st->mu);
    return NULL;
}

static void g87_test_cancel_failure_retry(int listener, const struct sockaddr_in *addr, socklen_t alen,
                                          g87_armer_state *armer) {
    int one = 1;
    /* 1. Close-path EBUSY on ASYNC_CANCEL: key must be preserved in cancel_retry, SQE rolled back,
     * and the next tzr_uring_poll(0) must flush the cancel so close(fd) releases struct file and
     * delivers TCP FIN to the peer. */
    int client_fd = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
    assert(client_fd >= 0);
    assert(setsockopt(client_fd, IPPROTO_TCP, TCP_NODELAY, &one, (socklen_t)sizeof one) == 0);
    assert(connect(client_fd, (const struct sockaddr *)addr, alen) == 0);
    int server_fd = accept4(listener, NULL, NULL, SOCK_NONBLOCK | SOCK_CLOEXEC);
    assert(server_fd >= 0);
    assert(setsockopt(server_fd, IPPROTO_TCP, TCP_NODELAY, &one, (socklen_t)sizeof one) == 0);

    pthread_mutex_lock(&armer->mu);
    armer->server_fd = server_fd;
    armer->handle = 9001;
    armer->phase = 1;
    pthread_cond_signal(&armer->cv);
    while (armer->phase != 2) pthread_cond_wait(&armer->cv, &armer->mu);
    pthread_mutex_unlock(&armer->mu);

    g87_inject_failures(EBUSY, 1, 0);
    tzr_netpoll_close((intptr_t)server_fd);
    assert(close(server_fd) == 0);
    assert(atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_acquire) == 1u);
    assert(atomic_load_explicit(tzr_uring.sq_head, memory_order_acquire)
           == atomic_load_explicit(tzr_uring.sq_tail, memory_order_acquire));

    tzr_g_list ready = {0};
    tzr_uring_poll(0, &ready);
    assert(ready.head == NULL);
    assert(atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_acquire) == 0u);

    struct pollfd pfd = {.fd = client_fd, .events = POLLIN, .revents = 0};
    int pr;
    do {
        pr = poll(&pfd, 1, 2000);
    } while (pr < 0 && errno == EINTR);
    assert(pr == 1);
    char tmp[16];
    ssize_t n;
    do {
        n = recv(client_fd, tmp, sizeof tmp, 0);
    } while (n < 0 && errno == EINTR);
    assert(n == 0);
    assert(close(client_fd) == 0);

    /* 2. Re-arm EAGAIN on ASYNC_CANCEL: old key is queued and flushed on the subsequent submit. */
    int efd = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC);
    assert(efd >= 0);
    tzr_pd *pd = tzr_pd_of((intptr_t)efd, 1);
    assert(pd != NULL);
    tzr_lock_acquire(&pd->lock);
    assert(tzr_uring_arm(pd, (intptr_t)efd, 0, 9100) == 0);
    g87_inject_failures(EAGAIN, 1, 0);
    assert(tzr_uring_arm(pd, (intptr_t)efd, 0, 9101) == 0);
    assert(atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_acquire) == 0u);
    assert((pd->registered & 1u) != 0u);
    assert(pd->registered_handle == 9101);
    tzr_lock_release(&pd->lock);

    tzr_netpoll_close((intptr_t)efd);
    assert(close(efd) == 0);
    while (atomic_load_explicit(tzr_uring.cq_head, memory_order_acquire)
           != atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire)) {
        tzr_g_list drained = {0};
        tzr_uring_poll(0, &drained);
        assert(drained.head == NULL);
    }

    /* 3. Consecutive submission failures: blocking tzr_uring_poll(-1) must yield and return
     * rather than entering an indefinite GETEVENTS wait while cancel_retry_len > 0, then flush
     * on the next retry and deliver TCP FIN. */
    int client_fd2 = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
    assert(client_fd2 >= 0);
    assert(setsockopt(client_fd2, IPPROTO_TCP, TCP_NODELAY, &one, (socklen_t)sizeof one) == 0);
    assert(connect(client_fd2, (const struct sockaddr *)addr, alen) == 0);
    int server_fd2 = accept4(listener, NULL, NULL, SOCK_NONBLOCK | SOCK_CLOEXEC);
    assert(server_fd2 >= 0);
    assert(setsockopt(server_fd2, IPPROTO_TCP, TCP_NODELAY, &one, (socklen_t)sizeof one) == 0);

    pthread_mutex_lock(&armer->mu);
    armer->server_fd = server_fd2;
    armer->handle = 9002;
    armer->phase = 1;
    pthread_cond_signal(&armer->cv);
    while (armer->phase != 2) pthread_cond_wait(&armer->cv, &armer->mu);
    pthread_mutex_unlock(&armer->mu);

    /* Drain any prior wake_fd CQE before injecting 2 consecutive failures. */
    while (atomic_load_explicit(tzr_uring.cq_head, memory_order_acquire)
           != atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire)) {
        tzr_g_list drained = {0};
        tzr_uring_poll(0, &drained);
        assert(drained.head == NULL);
    }
    g87_inject_failures(EBUSY, 4, 0);
    tzr_netpoll_close((intptr_t)server_fd2);
    assert(close(server_fd2) == 0);
    assert(atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_acquire) == 1u);
    /* Consecutive EBUSY failures exhaust wake CQE and still force blocking poll to yield/return
     * without entering an indefinite GETEVENTS wait, then flush once failures clear. */
    int polls = 0;
    while (atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_acquire) > 0u) {
        tzr_g_list ready2 = {0};
        tzr_uring_poll(-1, &ready2);
        assert(ready2.head == NULL);
        assert(++polls < 16);
    }
    assert(atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_acquire) == 0u);
    struct pollfd pfd2 = {.fd = client_fd2, .events = POLLIN, .revents = 0};
    do {
        pr = poll(&pfd2, 1, 2000);
    } while (pr < 0 && errno == EINTR);
    assert(pr == 1);
    do {
        n = recv(client_fd2, tmp, sizeof tmp, 0);
    } while (n < 0 && errno == EINTR);
    assert(n == 0);
    assert(close(client_fd2) == 0);
    while (atomic_load_explicit(tzr_uring.cq_head, memory_order_acquire)
           != atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire)) {
        tzr_g_list drained = {0};
        tzr_uring_poll(0, &drained);
        assert(drained.head == NULL);
    }
}

typedef struct {
    _Atomic int done;
} g87_poller_state;

static void *g87_blocked_poller_thread(void *opaque) {
    g87_poller_state *st = opaque;
    tzr_g_list ready = {0};
    tzr_uring_poll(-1, &ready);
    assert(ready.head == NULL);
    atomic_store_explicit(&st->done, 1, memory_order_release);
    return NULL;
}

static void g87_test_blocked_poller_wakeup(int listener, const struct sockaddr_in *addr, socklen_t alen,
                                           g87_armer_state *armer) {
    int one = 1;
    int client_fd = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
    assert(client_fd >= 0);
    assert(setsockopt(client_fd, IPPROTO_TCP, TCP_NODELAY, &one, (socklen_t)sizeof one) == 0);
    assert(connect(client_fd, (const struct sockaddr *)addr, alen) == 0);
    int server_fd = accept4(listener, NULL, NULL, SOCK_NONBLOCK | SOCK_CLOEXEC);
    assert(server_fd >= 0);
    assert(setsockopt(server_fd, IPPROTO_TCP, TCP_NODELAY, &one, (socklen_t)sizeof one) == 0);

    pthread_mutex_lock(&armer->mu);
    armer->server_fd = server_fd;
    armer->handle = 9003;
    armer->phase = 1;
    pthread_cond_signal(&armer->cv);
    while (armer->phase != 2) pthread_cond_wait(&armer->cv, &armer->mu);
    pthread_mutex_unlock(&armer->mu);

    while (atomic_load_explicit(tzr_uring.cq_head, memory_order_acquire)
           != atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire)) {
        tzr_g_list drained = {0};
        tzr_uring_poll(0, &drained);
        assert(drained.head == NULL);
    }

    /* Synchronize at the GETEVENTS call site (after pre-wait flush/checks) to force the
     * lost-wakeup interleaving deterministically without sleep timing. */
    atomic_store_explicit(&tz_g87_at_getevents, 0, memory_order_release);
    g87_poller_state pst = {.done = 0};
    pthread_t poller_tid;
    assert(pthread_create(&poller_tid, NULL, g87_blocked_poller_thread, &pst) == 0);
    while (atomic_load_explicit(&tz_g87_at_getevents, memory_order_acquire) == 0) tzr_os_yield();

    g87_inject_failures(EBUSY, 1, 0);
    tzr_netpoll_close((intptr_t)server_fd);
    assert(close(server_fd) == 0);

    assert(pthread_join(poller_tid, NULL) == 0);
    assert(atomic_load_explicit(&pst.done, memory_order_acquire) == 1);
    assert(atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_acquire) == 0u);

    struct pollfd pfd = {.fd = client_fd, .events = POLLIN, .revents = 0};
    int pr;
    do {
        pr = poll(&pfd, 1, 2000);
    } while (pr < 0 && errno == EINTR);
    assert(pr == 1);
    char tmp[16];
    ssize_t n;
    do {
        n = recv(client_fd, tmp, sizeof tmp, 0);
    } while (n < 0 && errno == EINTR);
    assert(n == 0);
    assert(close(client_fd) == 0);
    while (atomic_load_explicit(tzr_uring.cq_head, memory_order_acquire)
           != atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire)) {
        tzr_g_list drained = {0};
        tzr_uring_poll(0, &drained);
        assert(drained.head == NULL);
    }
}

static void g87_test_wake_rearm_failure(void) {
    /* Terminal wake CQE (!F_MORE) followed by failed re-arm must clear wake_armed, prevent
     * indefinite blocking in GETEVENTS while unarmed, and re-arm cleanly once submissions recover. */
    assert(atomic_load_explicit(&tzr_uring.wake_armed, memory_order_acquire) == 1);
    assert(tzr_uring_cancel_key(TZR_URING_UD_WAKE) == 0);
    int saw_cancel = 0;
    int saw_wake_end = 0;
    while (!saw_cancel || !saw_wake_end) {
        uint32_t head = atomic_load_explicit(tzr_uring.cq_head, memory_order_relaxed);
        uint32_t tail = atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire);
        if (head == tail) {
            long got;
            do {
                got = syscall(__NR_io_uring_enter, tzr_uring.ring_fd, 0u, 1u,
                              TZR_IORING_ENTER_GETEVENTS, (void *)NULL, (size_t)0);
            } while (got < 0 && errno == EINTR);
            assert(got >= 0);
            tail = atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire);
        }
        while (head != tail) {
            tzr_io_uring_cqe cqe = tzr_uring.cqes[head & tzr_uring.cq_mask];
            head++;
            if (cqe.user_data == TZR_URING_UD_IGNORE) {
                saw_cancel = 1;
            } else if (cqe.user_data == TZR_URING_UD_WAKE
                       && (cqe.flags & TZR_IORING_CQE_F_MORE) == 0u) {
                saw_wake_end = 1;
            }
        }
        atomic_store_explicit(tzr_uring.cq_head, head, memory_order_release);
    }
    tzr_io_uring_cqe term_wake = {.user_data = TZR_URING_UD_WAKE, .res = (int32_t)POLLIN, .flags = 0u};
    tzr_g_list ready = {0};
    g87_inject_failures(EBUSY, 2, 0);
    tzr_uring_handle_cqe(&term_wake, &ready);
    assert(ready.head == NULL);
    assert(atomic_load_explicit(&tzr_uring.wake_armed, memory_order_acquire) == 0);

    /* Write wake_fd while unarmed; first poll hits 2nd EBUSY and must yield rather than block. */
    tzr_uring_wake();
    tzr_uring_poll(-1, &ready);
    assert(ready.head == NULL);
    assert(atomic_load_explicit(&tzr_uring.wake_armed, memory_order_acquire) == 0);

    /* Next blocking poll retries re-arm, restores wake_armed == 1, and receives the pending wake. */
    tzr_uring_poll(-1, &ready);
    assert(ready.head == NULL);
    assert(atomic_load_explicit(&tzr_uring.wake_armed, memory_order_acquire) == 1);
}

int main(void) {
    if (tzr_uring_init() != 0) {
        printf("g87 uring cancel race skipped\\n");
        return 0;
    }
    tzr_linux_use_uring = 1;

    int listener = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
    assert(listener >= 0);
    int one = 1;
    assert(setsockopt(listener, SOL_SOCKET, SO_REUSEADDR, &one, (socklen_t)sizeof one) == 0);
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof addr);
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    addr.sin_port = 0;
    assert(bind(listener, (const struct sockaddr *)&addr, (socklen_t)sizeof addr) == 0);
    assert(listen(listener, 64) == 0);
    socklen_t alen = (socklen_t)sizeof addr;
    assert(getsockname(listener, (struct sockaddr *)&addr, &alen) == 0);

    g87_armer_state armer = {
        .mu = PTHREAD_MUTEX_INITIALIZER,
        .cv = PTHREAD_COND_INITIALIZER,
        .server_fd = -1,
        .handle = 0,
        .phase = 0,
    };
    g87_closer_state closer = {
        .mu = PTHREAD_MUTEX_INITIALIZER,
        .cv = PTHREAD_COND_INITIALIZER,
        .server_fd = -1,
        .drain_first = 0,
        .phase = 0,
    };
    pthread_t armer_tid;
    pthread_t closer_tid;
    assert(pthread_create(&armer_tid, NULL, g87_armer_thread, &armer) == 0);
    assert(pthread_create(&closer_tid, NULL, g87_closer_thread, &closer) == 0);

    for (int r = 0; r < G87_ROUNDS; r++) {
        int client_fd = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
        assert(client_fd >= 0);
        assert(setsockopt(client_fd, IPPROTO_TCP, TCP_NODELAY, &one, (socklen_t)sizeof one) == 0);
        assert(connect(client_fd, (const struct sockaddr *)&addr, alen) == 0);
        int server_fd = accept4(listener, NULL, NULL, SOCK_NONBLOCK | SOCK_CLOEXEC);
        assert(server_fd >= 0);
        assert(setsockopt(server_fd, IPPROTO_TCP, TCP_NODELAY, &one, (socklen_t)sizeof one) == 0);

        pthread_mutex_lock(&armer.mu);
        armer.server_fd = server_fd;
        armer.handle = (int64_t)(r + 1);
        armer.phase = 1;
        pthread_cond_signal(&armer.cv);
        while (armer.phase != 2) pthread_cond_wait(&armer.cv, &armer.mu);
        pthread_mutex_unlock(&armer.mu);

        int odd = r & 1;
        pthread_mutex_lock(&closer.mu);
        closer.server_fd = server_fd;
        closer.drain_first = odd;
        closer.phase = 1;
        pthread_cond_signal(&closer.cv);
        pthread_mutex_unlock(&closer.mu);

        if (odd) {
            const char msg[4] = {'P', 'I', 'N', 'G'};
            ssize_t sent = send(client_fd, msg, sizeof msg, MSG_NOSIGNAL);
            assert(sent == (ssize_t)sizeof msg || (sent < 0 && (errno == EPIPE || errno == ECONNRESET)));
        }
        int shut = shutdown(client_fd, SHUT_WR);
        assert(shut == 0 || errno == ENOTCONN);

        struct pollfd pfd;
        pfd.fd = client_fd;
        pfd.events = POLLIN;
        pfd.revents = 0;
        int pr;
        do {
            pr = poll(&pfd, 1, 2000);
        } while (pr < 0 && errno == EINTR);
        assert(pr == 1);

        char tmp[16];
        ssize_t n;
        do {
            n = recv(client_fd, tmp, sizeof tmp, 0);
        } while (n < 0 && errno == EINTR);
        if (odd) {
            assert(n == 0 || (n < 0 && errno == ECONNRESET));
        } else {
            assert(n == 0);
        }

        pthread_mutex_lock(&closer.mu);
        while (closer.phase != 2) pthread_cond_wait(&closer.cv, &closer.mu);
        pthread_mutex_unlock(&closer.mu);

        assert(close(client_fd) == 0);

        while (atomic_load_explicit(tzr_uring.cq_head, memory_order_acquire)
               != atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire)) {
            tzr_g_list ready = {0};
            tzr_uring_poll(0, &ready);
            assert(ready.head == NULL);
        }
    }

    g87_test_cancel_failure_retry(listener, &addr, alen, &armer);
    g87_test_blocked_poller_wakeup(listener, &addr, alen, &armer);
    g87_test_wake_rearm_failure();

    pthread_mutex_lock(&armer.mu);
    armer.phase = 3;
    pthread_cond_signal(&armer.cv);
    pthread_mutex_unlock(&armer.mu);
    assert(pthread_join(armer_tid, NULL) == 0);

    pthread_mutex_lock(&closer.mu);
    closer.phase = 3;
    pthread_cond_signal(&closer.cv);
    pthread_mutex_unlock(&closer.mu);
    assert(pthread_join(closer_tid, NULL) == 0);

    pthread_cond_destroy(&armer.cv);
    pthread_mutex_destroy(&armer.mu);
    pthread_cond_destroy(&closer.cv);
    pthread_mutex_destroy(&closer.mu);
    assert(close(listener) == 0);
    if (tzr_uring.wake_fd >= 0) {
        close(tzr_uring.wake_fd);
        tzr_uring.wake_fd = -1;
    }
    munmap(tzr_uring.sqes, tzr_uring.sqes_sz);
    munmap(tzr_uring.ring_ptr, tzr_uring.ring_sz);
    close(tzr_uring.ring_fd);
    tzr_uring.ring_fd = -1;

    /* Probe cancellation failure must tear down the ring and fail init (triggering epoll fallback). */
    g87_inject_failures(EBUSY, 1, 1);
    assert(tzr_uring_init() == -1);
    assert(tzr_uring.ring_fd == -1);
    assert(tzr_uring.wake_fd == -1);
    assert(atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_acquire) == 0u);
    printf("g87 uring cancel race passed\\n");
    return 0;
}
#else
int main(void) { return 0; }
#endif
`);
      for (const [name, flags] of configurations) {
        const exe = join(root, `uring-g87-${name || "plain"}`);
        execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O2", "-g", "-fno-omit-frame-pointer", "-I.", ...flags, "-pthread", g87Harness, "-o", exe]);
        const result = execute(exe, [], { env: { ...process.env, ASAN_OPTIONS: "detect_stack_use_after_return=1", TSAN_OPTIONS: "halt_on_error=1" } });
        assert.match(result.stdout, /g87 uring cancel race (passed|skipped)/);
      }
    }
    console.log(`Net runtime: tries once, timeouts, stale handles, a handle closed in the middle of a call or of a wait, and churn from six threads passed (${configurations.map(([name]) => name || "plain").join(", ")})`);
  }
} finally {
  rmSync(root, { recursive: true, force: true });
}
