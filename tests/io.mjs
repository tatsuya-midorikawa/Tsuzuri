import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { closeSync, mkdtempSync, openSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const compiler = resolve(process.argv[2] ?? "target/release/tsuzuri");
const clang = process.env.TSUZURI_CLANG ?? "clang";
const isWin = process.platform === "win32";
const exeSuffix = isWin ? ".exe" : "";
const mathLink = isWin ? [] : ["-lm"];
const sanitizerFlags = isWin ? [] : ["-fsanitize=address,undefined", "-fno-omit-frame-pointer"];
const root = mkdtempSync(join(tmpdir(), "tsuzuri-io-"));
const probeRoot = mkdtempSync(join(tmpdir(), "tsuzuri-io-probe-"));
const source = join(root, "Main.tz");
const probeSource = join(probeRoot, "Main.tz");
function execute(program, args, options = {}, success = true) {
  const result = spawnSync(program, args, { encoding: "utf8", timeout: 180_000, maxBuffer: 16 * 1024 * 1024, ...options });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}

function host(module, lines = [], { readFailure = false, readUnavailable = false, writeFailure = false, writeUnavailable = false, invalid } = {}) {
  let instance;
  let reads = 0;
  const writes = [[], []];
  instance = new WebAssembly.Instance(module, { tsuzuri_io: {
    read_line(out) {
      const line = lines[reads++];
      const bytes = line === undefined ? Buffer.alloc(0) : Buffer.from(line);
      const pointer = bytes.length ? instance.exports.tsuzuri_alloc(BigInt(bytes.length)) : 0;
      new Uint8Array(instance.exports.memory.buffer, pointer, bytes.length).set(bytes);
      const view = new DataView(instance.exports.memory.buffer);
      view.setUint32(out, pointer, true);
      view.setBigInt64(out + 8, BigInt(bytes.length), true);
      if (invalid) return invalid(view, out);
      if (readUnavailable) return 3;
      return readFailure ? 2 : line === undefined ? 1 : 0;
    },
    write(destination, pointer, length) {
      assert.ok(destination === 1 || destination === 2);
      if (writeUnavailable && destination === 1) return 2;
      if (writeFailure && destination === 1) return 1;
      writes[destination - 1].push(Buffer.from(new Uint8Array(instance.exports.memory.buffer, pointer, Number(length))));
      return 0;
    },
  } });
  return {
    instance,
    get reads() { return reads; },
    get stdout() { return Buffer.concat(writes[0]).toString(); },
    get stderr() { return Buffer.concat(writes[1]).toString(); },
  };
}

function interactive(args) {
  return new Promise((resolveChild, reject) => {
    const child = spawn(compiler, args, { stdio: ["pipe", "pipe", "pipe"] });
    let stdout = "";
    let stderr = "";
    let answered = false;
    const timer = setTimeout(() => {
      child.kill();
      reject(new Error("IO prompt was not visible before reading stdin"));
    }, 30_000);
    child.stdout.on("data", chunk => {
      stdout += chunk;
      if (!answered && stdout.includes("Name: ")) {
        answered = true;
        child.stdin.end("interactive\n");
      }
    });
    child.stderr.on("data", chunk => { stderr += chunk; });
    child.once("error", error => { clearTimeout(timer); reject(error); });
    child.once("close", code => {
      clearTimeout(timer);
      try {
        assert.equal(code, 0, stderr);
        assert.ok(answered);
        assert.equal(stdout, "Name: interactive\n");
        assert.equal(stderr, "note\n");
        resolveChild();
      } catch (error) { reject(error); }
    });
  });
}

try {
  writeFileSync(source, `let _unused = IO.writeln "must not run"
let _unread = IO.readln ()
let _untried = IO.try_readln ()
let _unreported = IO.try_write_errln "must not run"
IO {
    do! IO.write "Name: "
    let! line = IO.readln ()
    do! IO.writeln (Maybe.default_value "<eof>" line)
    do! IO.write_err "no"
    do! IO.write_errln "te"
}
`);
  const input = "hello\0\u65e5\u672c\ud83d\ude00\r\n";
  const expected = `Name: ${input.slice(0, -2)}\n`;
  for (const optimization of ["-O0", "-O3"]) {
    const executable = join(root, `io${optimization}${exeSuffix}`);
    execute(compiler, ["build", source, optimization, "-o", executable]);
    const native = execute(executable, [], { input });
    assert.equal(native.stdout, expected);
    assert.equal(native.stderr, "note\n");
    for (const [caseInput, line] of [
      ["", "<eof>"], ["\n", ""], ["\r\n", ""], ["\r", "\r"], ["\r\r\n", "\r"],
      ["tail", "tail"], ["tail\r", "tail\r"], ["a\rb\n", "a\rb"], ["a\r\rb\r\n", "a\r\rb"],
      ["\0\n", "\0"], ["a\0b\0c\r\n", "a\0b\0c"], ["\0\r\0", "\0\r\0"],
      ["a".repeat(1023) + "\n", "a".repeat(1023)],
      ["a".repeat(1023) + "\r\n", "a".repeat(1023)],
      ["b".repeat(1024) + "\n", "b".repeat(1024)],
      ["b".repeat(1024) + "\r\n", "b".repeat(1024)],
      ["b".repeat(1024) + "\r", "b".repeat(1024) + "\r"],
      ["c".repeat(1025) + "\n", "c".repeat(1025)],
      ["c".repeat(1025) + "\r\n", "c".repeat(1025)],
      ["d".repeat(1026) + "\n", "d".repeat(1026)],
      ["d".repeat(1026) + "\r\n", "d".repeat(1026)],
      ["e".repeat(2048) + "\r\n", "e".repeat(2048)],
      ["p".repeat(600) + "\0" + "q".repeat(600) + "\0\r\n", "p".repeat(600) + "\0" + "q".repeat(600) + "\0"],
      ["x".repeat(131_072) + "\u65e5\ud83d\ude00\n", "x".repeat(131_072) + "\u65e5\ud83d\ude00"],
      ["m".repeat(1_048_577) + "\n", "m".repeat(1_048_577)],
      ["m".repeat(1_048_577) + "\r\n", "m".repeat(1_048_577)],
    ]) {
      assert.equal(execute(executable, [], { input: caseInput }).stdout, `Name: ${line}\n`);
    }
    for (const extra of [[], ["--json"]]) {
      const cli = execute(compiler, ["run", source, optimization, ...extra], { input });
      assert.equal(cli.stdout, expected);
      assert.equal(cli.stderr, "note\n");
    }
    const wasm = join(root, `io${optimization}.wasm`);
    execute(compiler, ["build", source, "--target", "wasm32", optimization, "--trap-info", "-o", wasm]);
    const module = new WebAssembly.Module(readFileSync(wasm));
    assert.deepEqual(WebAssembly.Module.imports(module).map(({ module, name }) => `${module}.${name}`).sort(), ["tsuzuri_io.read_line", "tsuzuri_io.write"]);
    assert.throws(() => new WebAssembly.Instance(module));
    const wasmHost = host(module, Array(1000).fill(input.slice(0, -2)));
    assert.equal(wasmHost.reads, 0);
    assert.equal(wasmHost.stdout + wasmHost.stderr, "");
    assert.equal(wasmHost.instance.exports.tsuzuri_main(), 0);
    assert.equal(wasmHost.reads, 1);
    assert.equal(wasmHost.stdout, expected);
    assert.equal(wasmHost.stderr, "note\n");
    const memorySize = wasmHost.instance.exports.memory.buffer.byteLength;
    for (let index = 1; index < 1000; index++) assert.equal(wasmHost.instance.exports.tsuzuri_main(), 0);
    assert.equal(wasmHost.instance.exports.memory.buffer.byteLength, memorySize);
    for (const invalid of [
      () => -1,
      () => 4,
      (view, out) => { view.setBigInt64(out + 8, -1n, true); return 0; },
      (view, out) => { view.setBigInt64(out + 8, 1n, true); return 0; },
      (view, out) => { view.setUint32(out, view.byteLength - 1, true); view.setBigInt64(out + 8, 8n, true); return 0; },
    ]) {
      const bad = host(module, [], { invalid });
      assert.throws(() => bad.instance.exports.tsuzuri_main(), WebAssembly.RuntimeError);
    }
    console.log(`IO: native/WASM ${optimization} stdin, stdout, stderr, cold actions and CLI passed`);
  }
  await interactive(["run", source, "-O0"]);
  await interactive(["run", source, "-O3", "--json"]);

  const header = join(root, "io.h");
  const harness = join(root, "host.c");
  writeFileSync(harness, '#include "io.h"\nint main(void) { return tsuzuri_main(); }\n');
  execute(compiler, ["build", source, "--emit", "header", "-o", header]);
  assert.match(readFileSync(header, "utf8"), /int32_t tsuzuri_main\(void\);/);
  if (!isWin) {
    for (const optimization of ["-O0", "-O3"]) {
      const object = join(root, `io${optimization}.o`);
      const linked = join(root, `linked${optimization}${exeSuffix}`);
      execute(compiler, ["build", source, "--emit", "object", optimization, "-o", object]);
      execute(clang, [optimization, object, harness, ...mathLink, "-o", linked]);
      assert.equal(execute(linked, [], { input }).stdout, expected);
    }
  }

  writeFileSync(harness, `#undef NDEBUG
#include <assert.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "io.h"
static uint64_t live;
void *tracked_alloc(uint64_t size) {
    uint64_t *value = malloc((size_t)size + 16);
    assert(value);
    value[0] = size;
    value[1] = UINT64_C(0x51a110ca7e);
    live += size;
    return value + 2;
}
void *tracked_calloc(uint64_t count, uint64_t size) { uint64_t total = count * size; void *p = tracked_alloc(total); if (p) memset(p, 0, (size_t)total); return p; }
void tracked_free(void *pointer) {
    if (!pointer) return;
    uint64_t *value = (uint64_t *)pointer - 2;
    assert(value[1] == UINT64_C(0x51a110ca7e) && live >= value[0]);
    live -= value[0];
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
int main(void) {
    for (int index = 0; index < 256; index++) {
        assert(tsuzuri_main() == 0);
        assert(live == 0);
    }
    return 0;
}
`);
  const irPath = join(root, "tracked.ll");
  execute(compiler, ["build", source, "--emit", "llvm", "-o", irPath]);
  writeFileSync(irPath, readFileSync(irPath, "utf8").replaceAll("@malloc", "@tracked_alloc").replaceAll("@calloc", "@tracked_calloc").replaceAll("@free", "@tracked_free").replaceAll("@realloc", "@tracked_realloc"));
  for (const optimization of ["-O0", "-O3"]) {
    const tracked = join(root, `tracked${optimization}${exeSuffix}`);
    execute(clang, [optimization, ...sanitizerFlags, "-Wno-override-module", irPath, "src/runtime/io.c", harness, ...mathLink, "-o", tracked]);
    assert.equal(execute(tracked, [], { input: input.repeat(256) }).stdout, expected.repeat(256));
  }

  // PR32: verify allocation counts (0 for empty lines, 1 exact-sized for <= 1 KiB),
  // stream-position preservation (fgetc sees the byte immediately after '\n'), embedded NULs,
  // lone CR, 1 KiB boundaries, and > 1 MiB lines directly against src/runtime/io.c.
  const runtimeCheckSrc = join(root, "pr32_readln.c");
  writeFileSync(runtimeCheckSrc, `#undef NDEBUG
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct tz_io_buffer {
    unsigned char *data;
    int64_t length;
};
int32_t tsuzuri_io_read_line(struct tz_io_buffer *output);

static uint64_t live = 0;
static uint64_t alloc_calls = 0;
static int64_t last_alloc_size = -1;

void *tsuzuri_alloc(int64_t size) {
    assert(size >= 0);
    uint64_t *slot = malloc((size_t)size + 16);
    assert(slot != NULL);
    slot[0] = (uint64_t)size;
    slot[1] = UINT64_C(0x51a110ca7e);
    live += (uint64_t)size;
    alloc_calls++;
    last_alloc_size = size;
    return slot + 2;
}

void tsuzuri_free(void *pointer) {
    if (!pointer) return;
    uint64_t *slot = (uint64_t *)pointer - 2;
    assert(slot[1] == UINT64_C(0x51a110ca7e) && live >= slot[0]);
    live -= slot[0];
    slot[1] = 0;
    free(slot);
}

static void expect_line(const unsigned char *expected, int64_t expected_len, uint64_t expected_allocs, int64_t expected_alloc_size) {
    struct tz_io_buffer out = { (unsigned char *)0x1, -1 };
    alloc_calls = 0;
    last_alloc_size = -1;
    int32_t status = tsuzuri_io_read_line(&out);
    assert(status == 0);
    assert(out.length == expected_len);
    if (expected_len == 0) {
        assert(out.data == NULL);
    } else {
        assert(out.data != NULL);
        assert(memcmp(out.data, expected, (size_t)expected_len) == 0);
    }
    assert(alloc_calls == expected_allocs);
    if (expected_alloc_size >= 0) {
        assert(last_alloc_size == expected_alloc_size);
    }
    tsuzuri_free(out.data);
    assert(live == 0);
}

int main(void) {
    unsigned char b1023[1023], b1024[1024], b1025[1025], b1026[1026];
    memset(b1023, 'a', sizeof b1023);
    memset(b1024, 'b', sizeof b1024);
    memset(b1025, 'c', sizeof b1025);
    memset(b1026, 'd', sizeof b1026);
    const size_t huge_len = 1048577;
    unsigned char *huge = malloc(huge_len);
    assert(huge != NULL);
    memset(huge, 'm', huge_len);
    huge[0] = 0;
    huge[500000] = 0;
    huge[1048575] = '\\r';
    huge[1048576] = 'z';

    expect_line(NULL, 0, 0, -1);
    expect_line(NULL, 0, 0, -1);
    const unsigned char nul_line[] = { 'a', 0, '\\r', 'b', 0 };
    expect_line(nul_line, 5, 1, 5);
    expect_line(b1023, 1023, 1, 1023);
    expect_line(b1024, 1024, 1, 1024);
    expect_line(b1024, 1024, 1, 1024);
    expect_line(b1025, 1025, 1, 1025);
    expect_line(b1026, 1026, 1, 2048);
    expect_line(huge, (int64_t)huge_len, 11, -1);
    /* Stream-position check: fgetc must see the exact first byte after '\\n'. */
    expect_line((const unsigned char *)"line1", 5, 1, 5);
    assert(fgetc(stdin) == 'Z');
    expect_line((const unsigned char *)"line2", 5, 1, 5);
    /* Final line without trailing newline, keeping lone '\\r'. */
    expect_line((const unsigned char *)"tail\\r", 5, 1, 5);
    /* True EOF: status 1, zero allocations. */
    struct tz_io_buffer eof_out = { (unsigned char *)0x1, -1 };
    alloc_calls = 0;
    assert(tsuzuri_io_read_line(&eof_out) == 1);
    assert(eof_out.data == NULL && eof_out.length == 0 && alloc_calls == 0 && live == 0);
    free(huge);
    return 0;
}
`);
  const hugePayload = Buffer.alloc(1_048_577, "m".charCodeAt(0));
  hugePayload[0] = 0;
  hugePayload[500_000] = 0;
  hugePayload[1_048_575] = 0x0d;
  hugePayload[1_048_576] = "z".charCodeAt(0);
  const runtimeCheckInput = Buffer.concat([
    Buffer.from("\n"),
    Buffer.from("\r\n"),
    Buffer.from([0x61, 0x00, 0x0d, 0x62, 0x00, 0x0d, 0x0a]),
    Buffer.alloc(1023, "a"), Buffer.from("\n"),
    Buffer.alloc(1024, "b"), Buffer.from("\r\n"),
    Buffer.alloc(1024, "b"), Buffer.from("\n"),
    Buffer.alloc(1025, "c"), Buffer.from("\n"),
    Buffer.alloc(1026, "d"), Buffer.from("\r\n"),
    hugePayload, Buffer.from("\r\n"),
    Buffer.from("line1\nZline2\ntail\r"),
  ]);
  for (const optimization of ["-O0", "-O3"]) {
    const checkExe = join(root, `pr32_readln${optimization}${exeSuffix}`);
    execute(clang, ["-std=c11", optimization, ...sanitizerFlags, "src/runtime/io.c", runtimeCheckSrc, ...mathLink, "-o", checkExe]);
    execute(checkExe, [], { input: runtimeCheckInput });
  }
  console.log("IO: PR32 readln runtime allocation counts, stream position, NUL/CR/1KiB/>1MiB boundaries passed");

  writeFileSync(source, `IO {
    for _index in [0, 1, 2, 3, 4, 5, 6, 7, 8] do {
        let! line = IO.readln ()
        do! IO.writeln (Maybe.default_value "<eof>" line)
    }
}
`);
  const multiInput = "first\r\n\n\r\na\0b\rc\n" + "x".repeat(1024) + "\r\n" + "y".repeat(1025) + "\ntail-no-nl";
  const multiExpected = "first\n\n\na\0b\rc\n" + "x".repeat(1024) + "\n" + "y".repeat(1025) + "\ntail-no-nl\n<eof>\n<eof>\n";
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(execute(compiler, ["run", source, optimization], { input: multiInput }).stdout, multiExpected);
  }

  // Every try_ writer: an isolated surrogate is InvalidEncoding and writes nothing, a write to a
  // closed standard output is WriteFailed, and the standard error writers are not affected by it.
  writeFileSync(source, `def report :: Result<unit, IO.Error> -> string
fn report result = match result with
    | Result.Ok _ -> "written"
    | Result.Error IO.InvalidEncoding -> "encoding"
    | Result.Error IO.WriteFailed -> "write-failed"
    | Result.Error IO.ReadFailed -> "read-failed"
    | Result.Error IO.Unavailable -> "unavailable"
IO {
    let! input = IO.try_readln ()
    do! IO.write_errln (match input with
        | Result.Ok Maybe.None -> "eof"
        | Result.Ok (Maybe.Some text) -> "line:" + text
        | Result.Error IO.InvalidEncoding -> "encoding"
        | Result.Error IO.Unavailable -> "unavailable"
        | Result.Error _ -> "read-failed")
    let! invalid = IO.try_write "\\uD800"
    do! IO.write_errln (report invalid)
    let! output = IO.try_write "ok"
    do! IO.write_errln (report output)
    let! invalid_line = IO.try_writeln "\\uDC00"
    do! IO.write_errln (report invalid_line)
    let! line = IO.try_writeln "!"
    do! IO.write_errln (report line)
    let! invalid_err = IO.try_write_err "\\uD800x"
    do! IO.write_errln (report invalid_err)
    let! err = IO.try_write_err "err:"
    do! IO.write_errln (report err)
    let! invalid_errln = IO.try_write_errln "x\\uDFFF"
    do! IO.write_errln (report invalid_errln)
    let! errln = IO.try_write_errln "errln"
    do! IO.write_errln (report errln)
}
`);
  const reports = (read, stdout) => `${read}\nencoding\n${stdout}\nencoding\n${stdout}\nencoding\nerr:written\nencoding\nerrln\nwritten\n`;
  for (const optimization of ["-O0", "-O3"]) {
    const executable = join(root, `errors${optimization}${exeSuffix}`);
    execute(compiler, ["build", source, optimization, "-o", executable]);
    for (const bytes of [Buffer.from([0x80, 10]), Buffer.from([0xc0, 0xaf, 10]), Buffer.from([0xed, 0xa0, 0x80, 10]), Buffer.from([0xf0, 0x90])]) {
      const result = execute(executable, [], { input: bytes });
      assert.equal(result.stdout, "ok!\n");
      assert.equal(result.stderr, reports("encoding", "written"));
    }
    assert.equal(execute(executable, [], { input: "" }).stderr, reports("eof", "written"));
    assert.equal(execute(executable, [], { input: "fine\r\n" }).stderr, reports("line:fine", "written"));
    const writeOnly = openSync(join(root, "write-only"), "w");
    const readOnly = openSync(source, "r");
    try {
      const result = execute(executable, [], { stdio: [writeOnly, readOnly, "pipe"] });
      assert.equal(result.stderr, reports("read-failed", "write-failed"));
    } finally {
      closeSync(writeOnly);
      closeSync(readOnly);
    }
    if (process.platform !== "win32") {
      // W08: truly closed POSIX file descriptors (`>&-`, `<&-`, `2>&-`) report `Unavailable` rather than `WriteFailed`/`ReadFailed`.
      const closedOut = execute("sh", ["-c", 'exec "$1" >&-', "sh", executable], { input: "" });
      assert.equal(closedOut.stderr, reports("eof", "unavailable"));
      const closedIn = execute("sh", ["-c", 'exec "$1" <&-', "sh", executable]);
      assert.equal(closedIn.stderr, reports("unavailable", "written"));

      writeFileSync(probeSource, `let! r1 = IO.try_write_errln "x"
let! r2 = IO.try_write_err ""
do! IO.writeln (match (r1, r2) with | (Result.Error IO.Unavailable, Result.Error IO.Unavailable) -> "unavailable" | _ -> "other")
`);
      const errProbeExe = join(probeRoot, `err-probe${optimization}.bin`);
      execute(compiler, ["build", probeSource, optimization, "-o", errProbeExe]);
      assert.equal(execute("sh", ["-c", 'exec "$1" 2>&-', "sh", errProbeExe]).stdout, "unavailable\n");

      writeFileSync(probeSource, `let! r = IO.try_write ""
do! IO.write_errln (match r with | Result.Error IO.Unavailable -> "unavailable" | _ -> "other")
`);
      const emptyOutExe = join(probeRoot, `empty-out${optimization}.bin`);
      execute(compiler, ["build", probeSource, optimization, "-o", emptyOutExe]);
      assert.equal(execute("sh", ["-c", 'exec "$1" >&-', "sh", emptyOutExe]).stderr, "unavailable\n");

      writeFileSync(probeSource, 'IO {\n    do! IO.writeln "x"\n    do! IO.write_err "after"\n}\n');
      const trapClosedExe = join(probeRoot, `trap-closed${optimization}.bin`);
      execute(compiler, ["build", probeSource, optimization, "-o", trapClosedExe]);
      const trappedClosed = execute("sh", ["-c", 'exec "$1" >&-', "sh", trapClosedExe], {}, false);
      assert.notEqual(trappedClosed.status, 0);
      assert.equal(trappedClosed.stderr, "");

      writeFileSync(probeSource, 'let s = "note"\nDebug.print (ref s)\n0\n');
      const dbgClosedExe = join(probeRoot, `dbg-closed${optimization}.bin`);
      execute(compiler, ["build", probeSource, optimization, "-o", dbgClosedExe]);
      assert.notEqual(execute("sh", ["-c", 'exec "$1" 2>&-', "sh", dbgClosedExe], {}, false).status, 0);
    }
    const wasm = join(root, `errors${optimization}.wasm`);
    execute(compiler, ["build", source, "--target", "wasm32", optimization, "-o", wasm]);
    const module = new WebAssembly.Module(readFileSync(wasm));
    for (const [lines, options, stdout, expected] of [
      [[], {}, "ok!\n", reports("eof", "written")],
      [["fine"], {}, "ok!\n", reports("line:fine", "written")],
      [[Buffer.from([0x80])], {}, "ok!\n", reports("encoding", "written")],
      [[], { readFailure: true, writeFailure: true }, "", reports("read-failed", "write-failed")],
      [[], { readUnavailable: true, writeUnavailable: true }, "", reports("unavailable", "unavailable")],
    ]) {
      const result = host(module, lines, options);
      assert.equal(result.instance.exports.tsuzuri_main(), 0);
      assert.equal(result.stdout, stdout);
      assert.equal(result.stderr, expected);
    }
  }

  writeFileSync(source, `def announce :: i64 -> IO<i64>
fn announce value = IO { do! IO.write value; return value + 1 }
IO {
    let! first = IO.bind announce (IO.pure 2)
    let! second = IO.bind IO.pure (announce 3)
    let! third = IO.map (\\value -> value + 1) (IO.pure 3)
    for number in [first, second, third] do do! IO.write number
    let! left = IO.pure 5
    and! right = IO.pure 6
    do! IO.writeln (left + right)
}
`);
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(execute(compiler, ["run", source, optimization]).stdout, "2334411\n");
    const wasm = join(root, `bind${optimization}.wasm`);
    execute(compiler, ["build", source, "--target", "wasm32", optimization, "-o", wasm]);
    const result = host(new WebAssembly.Module(readFileSync(wasm)));
    assert.equal(result.instance.exports.tsuzuri_main(), 0);
    assert.equal(result.stdout, "2334411\n");
  }
  writeFileSync(source, "IO { let! line = IO.readln (); do! IO.writeln (Maybe.default_value \"\" line) }\n");
  const trapped = execute(compiler, ["run", source, "--json"], { input: Buffer.from([0xff, 10]) }, false);
  assert.equal(trapped.status, 1);
  assert.equal(JSON.parse(trapped.stderr.trim()).code, "E2005");

  // The writers without try_ trap where their try_ form gives an Error (here an isolated surrogate),
  // after what they wrote before is out. A closed standard output does not stop the writers to
  // standard error.
  for (const [name, stdout, stderr] of [["write", "x", ""], ["writeln", "x\n", ""], ["write_err", "", "x"], ["write_errln", "", "x\n"]]) {
    writeFileSync(source, `IO {
    do! IO.${name} "x"
    do! IO.${name} "\\uD800"
    do! IO.writeln "unreachable"
}
`);
    for (const optimization of ["-O0", "-O3"]) {
      const executable = join(root, `trap-${name}${optimization}${exeSuffix}`);
      execute(compiler, ["build", source, optimization, "-o", executable]);
      const native = execute(executable, [], {}, false);
      assert.notEqual(native.status, 0, name);
      assert.equal(native.stdout, stdout, name);
      assert.equal(native.stderr, stderr, name);
      const readOnly = openSync(source, "r");
      try {
        const closed = execute(executable, [], { stdio: ["pipe", readOnly, "pipe"] }, false);
        assert.notEqual(closed.status, 0, `${name} closed stdout`);
        assert.equal(closed.stderr, stderr, `${name} closed stdout`);
      } finally {
        closeSync(readOnly);
      }
      const wasm = `${executable}.wasm`;
      execute(compiler, ["build", source, "--target", "wasm32", optimization, "-o", wasm]);
      const module = new WebAssembly.Module(readFileSync(wasm));
      for (const [options, expectedStdout] of [[{}, stdout], [{ writeFailure: true }, ""]]) {
        const result = host(module, [], options);
        assert.throws(() => result.instance.exports.tsuzuri_main(), WebAssembly.RuntimeError, `${name} WASM ${optimization}`);
        assert.equal(result.stdout, expectedStdout, `${name} WASM ${optimization}`);
        assert.equal(result.stderr, stderr, `${name} WASM ${optimization}`);
      }
    }
  }
  // On a closed standard output, write and writeln trap at their first write (WriteFailed): the write
  // to standard error after them does not run.
  for (const [name, stdout] of [["write", "x"], ["writeln", "x\n"]]) {
    writeFileSync(source, `IO {
    do! IO.${name} "x"
    do! IO.write_err "after"
}
`);
    for (const optimization of ["-O0", "-O3"]) {
      const executable = join(root, `closed-${name}${optimization}${exeSuffix}`);
      execute(compiler, ["build", source, optimization, "-o", executable]);
      const open = execute(executable, [], {}, false);
      assert.equal(open.status, 0, `${name} open stdout`);
      assert.equal(open.stdout, stdout, `${name} open stdout`);
      assert.equal(open.stderr, "after", `${name} open stdout`);
      const readOnly = openSync(source, "r");
      try {
        const closed = execute(executable, [], { stdio: ["pipe", readOnly, "pipe"] }, false);
        assert.notEqual(closed.status, 0, `${name} closed stdout`);
        assert.equal(closed.stderr, "", `${name} closed stdout`);
      } finally {
        closeSync(readOnly);
      }
      const wasm = `${executable}.wasm`;
      execute(compiler, ["build", source, "--target", "wasm32", optimization, "-o", wasm]);
      const module = new WebAssembly.Module(readFileSync(wasm));
      const written = host(module);
      assert.equal(written.instance.exports.tsuzuri_main(), 0, `${name} WASM ${optimization}`);
      assert.equal(written.stdout, stdout, `${name} WASM ${optimization}`);
      assert.equal(written.stderr, "after", `${name} WASM ${optimization}`);
      const failed = host(module, [], { writeFailure: true });
      assert.throws(() => failed.instance.exports.tsuzuri_main(), WebAssembly.RuntimeError, `${name} WASM ${optimization} write failure`);
      assert.equal(failed.stdout, "", `${name} WASM ${optimization} write failure`);
      assert.equal(failed.stderr, "", `${name} WASM ${optimization} write failure`);
    }
  }
  console.log("IO: try_ writers give InvalidEncoding/WriteFailed and the trapping writers trap on native/WASM -O0/-O3");

  // W32: top-level expression display writes directly through `write(1, ...)` and exits with status 1
  // (without trapping or writing to stderr) when stdout is unwritable or closed, while non-displaying
  // entry forms keep their exit codes. On POSIX, default SIGPIPE terminates by SIGPIPE as required by
  // W32, whereas an ignored SIGPIPE (`EPIPE`) returns status 1.
  let brokenPipeRunner = null;
  if (process.platform !== "win32") {
    const runnerSrc = join(probeRoot, "broken_pipe.c");
    brokenPipeRunner = join(probeRoot, "broken_pipe");
    writeFileSync(
      runnerSrc,
      [
        "#include <signal.h>",
        "#include <stdio.h>",
        "#include <string.h>",
        "#include <sys/wait.h>",
        "#include <unistd.h>",
        "int main(int argc, char **argv) {",
        "  if (argc != 3) return 2;",
        "  int fds[2];",
        "  if (pipe(fds) != 0) return 2;",
        "  close(fds[0]);",
        "  pid_t pid = fork();",
        "  if (pid < 0) return 2;",
        "  if (pid == 0) {",
        "    if (dup2(fds[1], STDOUT_FILENO) < 0) _exit(2);",
        "    close(fds[1]);",
        "    if (strcmp(argv[1], \"ignore\") == 0) signal(SIGPIPE, SIG_IGN);",
        "    else signal(SIGPIPE, SIG_DFL);",
        "    char *args[] = { argv[2], NULL };",
        "    execv(argv[2], args);",
        "    _exit(2);",
        "  }",
        "  close(fds[1]);",
        "  int status = 0;",
        "  if (waitpid(pid, &status, 0) != pid) return 2;",
        "  if (WIFEXITED(status)) printf(\"exit:%d\\n\", WEXITSTATUS(status));",
        "  else if (WIFSIGNALED(status)) printf(\"sig:%d:%d\\n\", WTERMSIG(status), SIGPIPE);",
        "  return 0;",
        "}",
        "",
      ].join("\n"),
    );
    execute(clang, ["-O1", runnerSrc, "-o", brokenPipeRunner]);
  }
  for (const optimization of ["-O0", "-O3"]) {
    for (const [index, expr, expectedStdout] of [
      [0, "42", "42\n"],
      [1, '"hello"', "hello\n"],
      [2, '""', "\n"],
      [3, "true", "true\n"],
      [4, "'a'", "a\n"],
    ]) {
      writeFileSync(probeSource, `${expr}\n`);
      const topExe = join(probeRoot, `top-${index}${optimization}.exe`);
      execute(compiler, ["build", probeSource, optimization, "-o", topExe]);
      const normal = execute(topExe, []);
      assert.equal(normal.stdout, expectedStdout, `${expr} normal ${optimization}`);
      assert.equal(normal.stderr, "", `${expr} normal stderr ${optimization}`);
      const readOnly = openSync(probeSource, "r");
      try {
        const unwritable = execute(topExe, [], { stdio: ["pipe", readOnly, "pipe"] }, false);
        assert.equal(unwritable.status, 1, `${expr} read-only stdout ${optimization}`);
        assert.equal(unwritable.signal, null, `${expr} read-only signal ${optimization}`);
        assert.equal(unwritable.stdout ?? "", "", `${expr} read-only stdout text ${optimization}`);
        assert.equal(unwritable.stderr, "", `${expr} read-only stderr ${optimization}`);
      } finally {
        closeSync(readOnly);
      }
      if (process.platform !== "win32" && index === 0) {
        const closed = execute("sh", ["-c", 'exec "$1" >&-', "sh", topExe], {}, false);
        assert.equal(closed.status, 1, `42 >&- ${optimization}`);
        assert.equal(closed.signal, null, `42 >&- signal ${optimization}`);
        assert.equal(closed.stderr, "", `42 >&- stderr ${optimization}`);

        assert.equal(execute(brokenPipeRunner, ["ignore", topExe]).stdout.trim(), "exit:1", `42 EPIPE ${optimization}`);
        const sigOut = execute(brokenPipeRunner, ["default", topExe]).stdout.trim();
        const sigParts = sigOut.split(":");
        assert.equal(sigParts[0], "sig", `42 SIGPIPE ${optimization}: ${sigOut}`);
        assert.equal(sigParts[1], sigParts[2], `42 SIGPIPE number ${optimization}: ${sigOut}`);
      }
    }
    for (const [index, code, expectedStatus] of [
      [0, "let _ = 1\n", 0],
      [1, "IO.pure 3\n", 3],
      [2, "def main :: unit -> i32 = \\() -> 7\n", 7],
    ]) {
      writeFileSync(probeSource, code);
      const entryExe = join(probeRoot, `entry-${index}${optimization}.exe`);
      execute(compiler, ["build", probeSource, optimization, "-o", entryExe]);
      const readOnly = openSync(probeSource, "r");
      try {
        const res = execute(entryExe, [], { stdio: ["pipe", readOnly, "pipe"] }, false);
        assert.equal(res.status, expectedStatus, `entry ${index} ${optimization}`);
        assert.equal(res.signal, null, `entry ${index} signal ${optimization}`);
      } finally {
        closeSync(readOnly);
      }
    }
  }

  writeFileSync(join(root, "Gate.tc"), `union Value<'a> = Stop of string | Next of 'a
def Return :: own 'a -> Value<'a>
fn Return value = Next value
def Bind :: own Value<'a> -> own ('a -> Value<'b>) -> Value<'b>
fn Bind value next = match value with | Stop message -> Stop message | Next payload -> next payload
def Zero :: Value<unit>
fn Zero = Next ()
def Delay :: own (unit -> Value<'a>) -> (unit -> Value<'a>)
fn Delay body = body
def Run :: own (unit -> Value<'a>) -> Value<'a>
fn Run body = body ()
def forwarded :: Maybe<i64> -> Maybe<i64>
fn forwarded source =
  let! value = source
  return value + 1
`);
  writeFileSync(join(root, "Computed.tt"), `class Computed<'a> {
  def selected :: 'a -> Maybe<i64>
  def defaulted :: 'a -> Maybe<i64>
  fn defaulted _input =
    let! value = Some 41
    return value + 1
}
`);
  writeFileSync(join(root, "Helpers.tz"), `private def advance :: i64 -> Maybe<i64>
fn advance input =
  let! value = Some input
  return value + 1
def identity :: Capture<'a> => own Maybe<'a> -> Maybe<'a>
fn identity source =
  let! value = source
  return value
def curried :: i64 -> Maybe<i64> -> Maybe<i64>
fn curried offset = \\source ->
  let! value = source
  return value + offset
def implemented_with_let :: i64 -> Maybe<i64>
let implemented_with_let = \\input ->
  let! value = Some input
  return value + 1
def rec repeated :: i64 -> Maybe<i64>
fn rec repeated count =
  let! value = Some count
  if value == 0 then return 42
  else return! repeated (value - 1)
def echo :: Capture<'a> => own IO<Maybe<'a>> -> IO<Maybe<'a>>
fn echo source =
  let! option = source
  let! value = option
  return value
instance Computed<i64> {
  fn selected input =
    let! value = Some input
    return value + 1
}
def functions :: i64
fn functions =
  let transform: i64 -> Maybe<i64> = \\input ->
    let! value = Some input
    return value + 1
  let add_one = curried 1
  Maybe.get (advance 41) + Maybe.get (identity (Some 42)) +
    Maybe.get (add_one (Some 41)) + Maybe.get (implemented_with_let 41) +
    Maybe.get (repeated 2) + Maybe.get (transform 41) +
    Maybe.get (Computed.selected 41i64) + Maybe.get (Computed.defaulted 0i64) +
    Maybe.get (Gate.forwarded (Some 41))
`);
  const implicitCases = [
    ["read", `let! line = IO.readln ()
let! value = line
do! IO.writeln value
do! IO.writeln "done"
`, "hello\ndone\n", ""],
    ["result", `def gather :: IO<Result<Maybe<string>, IO.Error>>
fn gather =
    let! result = IO.try_readln ()
    let! option = result
    let! text = option
    return text
let! result = gather()
do! IO.writeln (match result with
    | Ok (Some text) -> text
    | Ok None -> "eof"
    | Error _ -> "failed")
`, "hello\n", "eof\n"],
    ["custom", `def gather :: IO<Gate.Value<Maybe<unit>>>
fn gather =
    let! line = IO.readln ()
    let source = if Maybe.is_none (ref line) then Gate.Stop "stopped" else Gate.Next line
    let! option = source
    let! text = option
    do! IO.writeln text
    return ()
let! result = gather()
do! IO.writeln (match result with | Gate.Stop message -> message | Gate.Next _ -> "done")
`, "hello\ndone\n", "stopped\n"],
    ["drop", `let! line = IO.readln ()
let! text = line
return new [text]
`, "", ""],
    ["functions", `let! line = IO.readln ()
let! option = Helpers.echo (IO.pure line)
let! text = option
do! IO.writeln text
do! IO.writeln (Helpers.functions())
  `, "hello\n378\n", ""],
  ];
  for (const [name, text, successOutput, eofOutput] of implicitCases) {
    writeFileSync(source, text);
    for (const optimization of ["-O0", "-O3"]) {
      const executable = join(root, `implicit-${name}${optimization}${exeSuffix}`);
      execute(compiler, ["build", source, optimization, "-o", executable]);
      assert.equal(execute(executable, [], { input: "hello\n" }).stdout, successOutput, name);
      assert.equal(execute(executable, [], { input: "" }).stdout, eofOutput, `${name} EOF`);
      const wasm = `${executable}.wasm`;
      execute(compiler, ["build", source, "--target", "wasm32", optimization, "-o", wasm]);
      const module = new WebAssembly.Module(readFileSync(wasm));
      for (const [lines, expectedOutput] of [[["hello"], successOutput], [[], eofOutput]]) {
        const result = host(module, lines);
        assert.equal(result.reads, 0);
        assert.equal(result.instance.exports.tsuzuri_main(), 0);
        assert.equal(result.reads, 1);
        assert.equal(result.stdout, expectedOutput, `${name} WASM ${optimization}`);
      }
      if (name === "result") {
        assert.equal(execute(executable, [], { input: Buffer.from([0xff, 10]) }).stdout, "failed\n");
        const failed = host(module, [], { readFailure: true });
        assert.equal(failed.instance.exports.tsuzuri_main(), 0);
        assert.equal(failed.stdout, "failed\n");
      }
      if (name === "drop") {
        execute(compiler, ["build", source, "--emit", "llvm", "-o", irPath]);
        writeFileSync(irPath, readFileSync(irPath, "utf8").replaceAll("@malloc", "@tracked_alloc").replaceAll("@calloc", "@tracked_calloc").replaceAll("@free", "@tracked_free").replaceAll("@realloc", "@tracked_realloc"));
        const tracked = join(root, `implicit-tracked${optimization}${exeSuffix}`);
        execute(clang, [optimization, ...sanitizerFlags, "-Wno-override-module", irPath, "src/runtime/io.c", harness, ...mathLink, "-o", tracked]);
        execute(tracked, [], { input: "hello\n".repeat(256) });
        execute(tracked, [], { input: "" });
      }
    }
  }
  console.log("Implicit computations: IO/Maybe/Result/custom builders, short circuiting, preserved errors and owned results passed on native/WASM -O0/-O3");
  console.log("IO: EOF/CRLF/long lines, encoding/errors, ABI guards, composition, interactive prompts, object linking and ASan/UBSan zero-live allocations passed");
} finally {
  rmSync(root, { recursive: true, force: true });
  rmSync(probeRoot, { recursive: true, force: true });
}
