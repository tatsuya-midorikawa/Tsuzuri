import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { closeSync, mkdirSync, mkdtempSync, openSync, readFileSync, statSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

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
    get stdoutBytes() { return Buffer.concat(writes[0]); },
    get stderrBytes() { return Buffer.concat(writes[1]); },
    get stdoutWrites() { return writes[0].length; },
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
  writeFileSync(source, `let _unused = IO.puts "must not run"
let _unread = IO.gets ()
let _untried = IO.try_gets ()
let _unreported = IO.try_eputs "must not run"
IO {
    do! IO.print "Name: "
    let! line = IO.gets ()
    do! IO.puts (Maybe.or "<eof>" line)
    do! IO.eprint "no"
    do! IO.eputs "te"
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
#include <setjmp.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#if !defined(_WIN32)
#include <pthread.h>
#endif

struct tz_io_buffer {
    unsigned char *data;
    int64_t length;
};
struct tz_trap_hooks {
    void *(*owner)(void);
    void (*disown)(void *);
    void *reserved;
    void *(*allocate)(size_t);
    void (*release)(void *);
};
extern struct tz_trap_hooks tsuzuri_trap_hooks;
int32_t tsuzuri_io_read_line(struct tz_io_buffer *output);

static uint64_t live = 0;
static uint64_t alloc_calls = 0;
static int64_t last_alloc_size = -1;
static int trap_armed = 0;
static jmp_buf trap_env;

static int64_t malloc_live = 0;
static int64_t malloc_calls = 0;
static int64_t fail_malloc_on = 0;

void *tz_test_malloc(size_t size) {
    malloc_calls++;
    if (fail_malloc_on > 0 && malloc_calls == fail_malloc_on) return NULL;
    void *p = malloc(size);
    if (p) malloc_live++;
    return p;
}

void tz_test_free(void *pointer) {
    if (!pointer) return;
    malloc_live--;
    assert(malloc_live >= 0);
    free(pointer);
}

static void *fail_hook_alloc(size_t size) {
    (void)size;
    return NULL;
}

void *tsuzuri_alloc(int64_t size) {
    if (size == INT64_MAX && trap_armed) {
        longjmp(trap_env, 1);
    }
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

#if !defined(_WIN32)
static void *check_stdin_unlocked(void *unused) {
    (void)unused;
    assert(ftrylockfile(stdin) == 0);
    funlockfile(stdin);
    return NULL;
}
static void assert_stdin_unlocked(void) {
    pthread_t thread;
    assert(pthread_create(&thread, NULL, check_stdin_unlocked, NULL) == 0);
    assert(pthread_join(thread, NULL) == 0);
}
#else
static void assert_stdin_unlocked(void) {}
#endif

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
    assert(live == 0 && malloc_live == 0);
}

int main(int argc, char **argv) {
    assert(argc == 2);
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
    expect_line(b1026, 1026, 1, 1026);
    expect_line(huge, (int64_t)huge_len, 1, (int64_t)huge_len);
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
    /* GD01: growth malloc failure and final tracked-allocate failure must free buffers and unlock stdin. */
    assert(freopen(argv[1], "rb", stdin) != NULL);
    malloc_calls = 0;
    fail_malloc_on = 2;
    trap_armed = 1;
    struct tz_io_buffer fail_out = { NULL, 0 };
    if (setjmp(trap_env) == 0) {
        (void)tsuzuri_io_read_line(&fail_out);
        assert(0 && "expected trap on growth malloc failure");
    }
    trap_armed = 0;
    fail_malloc_on = 0;
    assert(malloc_live == 0 && live == 0);
    assert_stdin_unlocked();

    assert(freopen(argv[1], "rb", stdin) != NULL);
    malloc_calls = 0;
    tsuzuri_trap_hooks.allocate = fail_hook_alloc;
    trap_armed = 1;
    if (setjmp(trap_env) == 0) {
        (void)tsuzuri_io_read_line(&fail_out);
        assert(0 && "expected trap on final allocate failure");
    }
    trap_armed = 0;
    tsuzuri_trap_hooks.allocate = NULL;
    assert(malloc_live == 0 && live == 0);
    assert_stdin_unlocked();

    free(huge);
    return 0;
}
`);
  const failInputPath = join(root, "gd01_fail_input.txt");
  writeFileSync(failInputPath, "q".repeat(10000) + "\n" + "q".repeat(10000) + "\n");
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
  const pthreadFlag = process.platform === "win32" ? [] : ["-pthread"];
  for (const optimization of ["-O0", "-O3"]) {
    const ioObj = join(root, `gd01_io${optimization}.o`);
    const checkExe = join(root, `pr32_readln${optimization}${exeSuffix}`);
    execute(clang, ["-std=c11", optimization, ...sanitizerFlags, "-Dmalloc=tz_test_malloc", "-Dfree=tz_test_free", "-c", "src/runtime/io.c", "-o", ioObj]);
    execute(clang, ["-std=c11", optimization, ...sanitizerFlags, ...pthreadFlag, ioObj, runtimeCheckSrc, ...mathLink, "-o", checkExe]);
    execute(checkExe, [failInputPath], { input: runtimeCheckInput });
  }
  console.log("IO: PR32/GD01 readln runtime allocation counts, trap cleanup, stream position, NUL/CR/1KiB/>1MiB boundaries passed");

  // GD01: concurrent IO.gets calls on lines > 1,025 bytes must never split or mix lines.
  const concurrentGetsDir = mkdtempSync(join(tmpdir(), "tsuzuri-io-gd01-"));
  try {
    writeFileSync(join(concurrentGetsDir, "Main.tz"), `
def worker :: ref i64 -> i64 -> (i64 * i64) = \\_shared _ ->
    let mut lines = 0
    let mut mixed = 0
    let mut more = true
    while more do
        let! next = IO.gets ()
        match next with
        | Maybe.None -> more = false
        | Maybe.Some line ->
            let mut same = true
            for i in 0 ..< line.length do
                if line[i] != line[0] then same = false
            lines += 1
            if not same then mixed += 1
    (lines, mixed)

def main :: unit -> i32 = \\() ->
    let shared = 0
    let counts = Routine.scope (ref shared) 4 worker
    let mut lines = 0
    let mut mixed = 0
    for (l, m) in counts do
        lines += l
        mixed += m
    do! IO.puts $"{lines} lines, {mixed} mixed"
    0
`);
    const concurrentGetsInput = Buffer.from(
      Array.from({ length: 3000 }, (_, i) => String.fromCharCode(97 + (i % 26)).repeat(10000) + "\n").join(""),
    );
    for (const optimization of ["-O0", "-O3"]) {
      const exe = join(concurrentGetsDir, `app${optimization}${exeSuffix}`);
      execute(compiler, ["build", concurrentGetsDir, optimization, "-o", exe]);
      assert.equal(execute(exe, [], { input: concurrentGetsInput }).stdout, "3000 lines, 0 mixed\n");
    }
  } finally {
    rmSync(concurrentGetsDir, { recursive: true, force: true });
  }
  console.log("IO: GD01 concurrent IO.gets over 10,000-byte lines at -O0 and -O3 passed");

  writeFileSync(source, `IO {
    for _index in [0, 1, 2, 3, 4, 5, 6, 7, 8] do {
        let! line = IO.gets ()
        do! IO.puts (Maybe.or "<eof>" line)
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
    let! input = IO.try_gets ()
    do! IO.eputs (match input with
        | Result.Ok Maybe.None -> "eof"
        | Result.Ok (Maybe.Some text) -> "line:" + text
        | Result.Error IO.InvalidEncoding -> "encoding"
        | Result.Error IO.Unavailable -> "unavailable"
        | Result.Error _ -> "read-failed")
    let! invalid = IO.try_print "\\uD800"
    do! IO.eputs (report invalid)
    let! output = IO.try_print "ok"
    do! IO.eputs (report output)
    let! invalid_line = IO.try_puts "\\uDC00"
    do! IO.eputs (report invalid_line)
    let! line = IO.try_puts "!"
    do! IO.eputs (report line)
    let! invalid_err = IO.try_eprint "\\uD800x"
    do! IO.eputs (report invalid_err)
    let! err = IO.try_eprint "err:"
    do! IO.eputs (report err)
    let! invalid_errln = IO.try_eputs "x\\uDFFF"
    do! IO.eputs (report invalid_errln)
    let! errln = IO.try_eputs "errln"
    do! IO.eputs (report errln)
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

      writeFileSync(probeSource, `let! r1 = IO.try_eputs "x"
let! r2 = IO.try_eprint ""
do! IO.puts (match (r1, r2) with | (Result.Error IO.Unavailable, Result.Error IO.Unavailable) -> "unavailable" | _ -> "other")
`);
      const errProbeExe = join(probeRoot, `err-probe${optimization}.bin`);
      execute(compiler, ["build", probeSource, optimization, "-o", errProbeExe]);
      assert.equal(execute("sh", ["-c", 'exec "$1" 2>&-', "sh", errProbeExe]).stdout, "unavailable\n");

      writeFileSync(probeSource, `let! r = IO.try_print ""
do! IO.eputs (match r with | Result.Error IO.Unavailable -> "unavailable" | _ -> "other")
`);
      const emptyOutExe = join(probeRoot, `empty-out${optimization}.bin`);
      execute(compiler, ["build", probeSource, optimization, "-o", emptyOutExe]);
      assert.equal(execute("sh", ["-c", 'exec "$1" >&-', "sh", emptyOutExe]).stderr, "unavailable\n");

      writeFileSync(probeSource, 'IO {\n    do! IO.puts "x"\n    do! IO.eprint "after"\n}\n');
      const trapClosedExe = join(probeRoot, `trap-closed${optimization}.bin`);
      execute(compiler, ["build", probeSource, optimization, "-o", trapClosedExe]);
      const trappedClosed = execute("sh", ["-c", 'exec "$1" >&-', "sh", trapClosedExe], {}, false);
      assert.notEqual(trappedClosed.status, 0);
      assert.equal(trappedClosed.stderr, "");

      writeFileSync(probeSource, 'let s = "note"\nDebug.print (ref s)\n0\n');
      const dbgClosedExe = join(probeRoot, `dbg-closed${optimization}.bin`);
      execute(compiler, ["build", probeSource, optimization, "-o", dbgClosedExe]);
      assert.notEqual(execute("sh", ["-c", 'exec "$1" 2>&-', "sh", dbgClosedExe], {}, false).status, 0);

      // GD02: closed standard descriptors 0..=2 must remain unavailable even after opening files.
      const gd02Dir = mkdtempSync(join(tmpdir(), "tsuzuri-io-gd02-"));
      try {
        const writeAndCheck = (name, code, redir, expectOk = true) => {
          const dir = join(gd02Dir, name);
          mkdirSync(dir, { recursive: true });
          const src = join(dir, "Main.tz");
          const exe = join(dir, `app${optimization}.bin`);
          writeFileSync(src, code);
          execute(compiler, ["build", src, optimization, "-o", exe]);
          return { dir, src, exe, res: execute("sh", ["-c", `exec "$1" ${redir}`, "sh", exe], { cwd: dir }, expectOk) };
        };

        // Reproducer: >&- with File.open before IO.try_puts.
        const repro = writeAndCheck("repro", `def main :: unit -> i32 = \\() ->
    let! opened = File.open "data.txt" File.Write
    let file = Result.get opened
    let! logged = IO.try_puts "log: started"
    let! _ = File.write file (Utf8String.to_bytes u8"DATA\\n")
    let! _ = File.close file
    do! IO.eputs (match logged with
        | Result.Ok _ -> "logged"
        | Result.Error IO.Unavailable -> "no standard output"
        | Result.Error _ -> "failed")
    0
`, ">&-");
        assert.equal(repro.res.stderr, "no standard output\n");
        assert.equal(readFileSync(join(repro.dir, "data.txt"), "utf8"), "DATA\n");
        const reproOpen = execute(repro.exe, [], { cwd: repro.dir });
        assert.equal(reproOpen.stdout, "log: started\n");
        assert.equal(reproOpen.stderr, "logged\n");

        // Object emission must not include tz_std_reserve (descriptors belong to the host).
        const reproObj = join(repro.dir, "repro.o");
        execute(compiler, ["build", repro.src, optimization, "--emit", "object", "-o", reproObj]);
        assert.ok(!readFileSync(reproObj).includes(Buffer.from("tz_std_reserve")), "object must not contain tz_std_reserve");

        // Row 1: <&- with File.open before IO.try_gets.
        const row1Dir = join(gd02Dir, "row1data");
        mkdirSync(row1Dir, { recursive: true });
        writeFileSync(join(row1Dir, "secret.txt"), "SECRET\n");
        const row1Src = join(row1Dir, "Main.tz");
        const row1Exe = join(row1Dir, `app${optimization}.bin`);
        writeFileSync(row1Src, `def main :: unit -> i32 = \\() ->
    let! opened = File.open "secret.txt" File.Read
    let _file = Result.get opened
    let! got = IO.try_gets ()
    do! IO.eputs (match got with
        | Result.Ok _ -> "read"
        | Result.Error IO.Unavailable -> "unavailable"
        | Result.Error _ -> "failed")
    0
`);
        execute(compiler, ["build", row1Src, optimization, "-o", row1Exe]);
        assert.equal(execute("sh", ["-c", 'exec "$1" <&-', "sh", row1Exe], { cwd: row1Dir }).stderr, "unavailable\n");

        // Row 2: 2>&- with File.open before IO.try_eputs and Debug.print.
        const row2a = writeAndCheck("row2a", `def main :: unit -> i32 = \\() ->
    let! opened = File.open "data.txt" File.Write
    let file = Result.get opened
    let! logged = IO.try_eputs "warning"
    let! _ = File.write file (Utf8String.to_bytes u8"DATA\\n")
    let! _ = File.close file
    do! IO.puts (match logged with
        | Result.Ok _ -> "logged"
        | Result.Error IO.Unavailable -> "unavailable"
        | Result.Error _ -> "failed")
    0
`, "2>&-");
        assert.equal(row2a.res.stdout, "unavailable\n");
        assert.equal(readFileSync(join(row2a.dir, "data.txt"), "utf8"), "DATA\n");

        const row2b = writeAndCheck("row2b", `def main :: unit -> i32 = \\() ->
    let! opened = File.open "data.txt" File.Write
    let file = Result.get opened
    let msg = "debug"
    Debug.print (ref msg)
    let! _ = File.write file (Utf8String.to_bytes u8"DATA\\n")
    let! _ = File.close file
    0
`, "2>&-", false);
        assert.notEqual(row2b.res.status, 0);
        assert.ok(!readFileSync(join(row2b.dir, "data.txt"), "utf8").includes("debug"));

        // Row 3: >&- with File.open before File.write_slice (File.stdout ()).
        const row3 = writeAndCheck("row3", `def main :: unit -> i32 = \\() ->
    let! opened = File.open "data.txt" File.Write
    let file = Result.get opened
    let msg = Utf8String.to_bytes u8"log: started\\n"
    let res = File.write_slice (File.stdout ()) (ref msg)
    let! _ = File.write file (Utf8String.to_bytes u8"DATA\\n")
    let! _ = File.close file
    do! IO.eputs (match res with
        | Result.Ok () -> "ok"
        | Result.Error e -> Os.message (ref e))
    0
`, ">&-");
        assert.equal(row3.res.stderr, "other (os error 9)\n");
        assert.equal(readFileSync(join(row3.dir, "data.txt"), "utf8"), "DATA\n");

        // Row 5: >&- with IO.try_puts before File.open and File.write without closing.
        const row5 = writeAndCheck("row5", `def main :: unit -> i32 = \\() ->
    let! logged = IO.try_puts "log: started"
    let! opened = File.open "data.txt" File.Write
    let file = Result.get opened
    let! _ = File.write file (Utf8String.to_bytes u8"DATA\\n")
    do! IO.eputs (match logged with
        | Result.Ok _ -> "logged"
        | Result.Error IO.Unavailable -> "no standard output"
        | Result.Error _ -> "failed")
    0
`, ">&-");
        assert.equal(row5.res.stderr, "no standard output\n");
        assert.equal(readFileSync(join(row5.dir, "data.txt"), "utf8"), "DATA\n");

        // Closed standard handles with nothing opened beforehand: empty write_slice, 1-byte write_slice, flush, read.
        const stdChecks = writeAndCheck("stdchecks", `def fmt :: own Result<unit, Os.Error> -> string = \\r ->
    match r with
    | Result.Ok () -> "ok"
    | Result.Error e -> Os.message (ref e)

def main :: unit -> i32 = \\() ->
    let empty: [ubyte] = []
    let one: [ubyte] = [65ubyte]
    let e_res = File.write_slice (File.stdout ()) (ref empty)
    let o_res = File.write_slice (File.stdout ()) (ref one)
    let! f_res = File.flush (File.stdout ())
    do! IO.eputs $"{fmt e_res}|{fmt o_res}|{fmt f_res}"
    0
`, ">&-");
        assert.equal(stdChecks.res.stderr, "other (os error 9)|other (os error 9)|other (os error 9)\n");

        const stdinCheck = writeAndCheck("stdincheck", `def main :: unit -> i32 = \\() ->
    let! r = File.read (File.stdin ()) 10
    do! IO.eputs (match r with
        | Result.Ok _ -> "ok"
        | Result.Error e -> Os.message (ref e))
    0
`, "<&-");
        assert.equal(stdinCheck.res.stderr, "other (os error 9)\n");
      } finally {
        rmSync(gd02Dir, { recursive: true, force: true });
      }
      console.log(`IO: GD02 closed std descriptor reservation at ${optimization} passed`);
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
fn announce value = IO { do! IO.print value; return value + 1 }
IO {
    let! first = IO.bind announce (IO.pure 2)
    let! second = IO.bind IO.pure (announce 3)
    let! third = IO.map (\\value -> value + 1) (IO.pure 3)
    for number in [first, second, third] do do! IO.print number
    let! left = IO.pure 5
    and! right = IO.pure 6
    do! IO.puts (left + right)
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
  writeFileSync(source, "IO { let! line = IO.gets (); do! IO.puts (Maybe.or \"\" line) }\n");
  const trapped = execute(compiler, ["run", source, "--json"], { input: Buffer.from([0xff, 10]) }, false);
  assert.equal(trapped.status, 1);
  assert.equal(JSON.parse(trapped.stderr.trim()).code, "E2005");

  // The writers without try_ trap where their try_ form gives an Error (here an isolated surrogate),
  // after what they wrote before is out. A closed standard output does not stop the writers to
  // standard error.
  for (const [name, stdout, stderr] of [["print", "x", ""], ["puts", "x\n", ""], ["eprint", "", "x"], ["eputs", "", "x\n"]]) {
    writeFileSync(source, `IO {
    do! IO.${name} "x"
    do! IO.${name} "\\uD800"
    do! IO.puts "unreachable"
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
  for (const [name, stdout] of [["print", "x"], ["puts", "x\n"]]) {
    writeFileSync(source, `IO {
    do! IO.${name} "x"
    do! IO.eprint "after"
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
    ["read", `let! line = IO.gets ()
let! value = line
do! IO.puts value
do! IO.puts "done"
`, "hello\ndone\n", ""],
    ["result", `def gather :: IO<Result<Maybe<string>, IO.Error>>
fn gather =
    let! result = IO.try_gets ()
    let! option = result
    let! text = option
    return text
let! result = gather()
do! IO.puts (match result with
    | Ok (Some text) -> text
    | Ok None -> "eof"
    | Error _ -> "failed")
`, "hello\n", "eof\n"],
    ["custom", `def gather :: IO<Gate.Value<Maybe<unit>>>
fn gather =
    let! line = IO.gets ()
    let source = if Maybe.is_none (ref line) then Gate.Stop "stopped" else Gate.Next line
    let! option = source
    let! text = option
    do! IO.puts text
    return ()
let! result = gather()
do! IO.puts (match result with | Gate.Stop message -> message | Gate.Next _ -> "done")
`, "hello\ndone\n", "stopped\n"],
    ["drop", `let! line = IO.gets ()
let! text = line
return new [text]
`, "", ""],
    ["functions", `let! line = IO.gets ()
let! option = Helpers.echo (IO.pure line)
let! text = option
do! IO.puts text
do! IO.puts (Helpers.functions())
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

  // PM24: direct-execution literal, integer, and bool output (`def main` and top-level 2nd+ statements).
  const directDir = mkdtempSync(join(tmpdir(), "tsuzuri-io-direct-"));
  try {
    const writeMain = (name, text) => {
      const dir = join(directDir, name);
      mkdirSync(dir, { recursive: true });
      const file = join(dir, "Main.tz");
      writeFileSync(file, text);
      return file;
    };
    const wasiHost = fileURLToPath(new URL("./os-wasi-host.mjs", import.meta.url));
    const reportResult = [
      "def tag_result :: Result<unit, IO.Error> -> i64 = \\r -> match r with",
      "    | Result.Ok () -> 0",
      "    | Result.Error IO.Unavailable -> 2",
      "    | Result.Error IO.InvalidEncoding -> 3",
      "    | Result.Error _ -> 1",
    ].join("\n");
    const directBodyLines = [
      "    let n_i8: i8 = -128i8",
      "    let n_u8: i8u = 255i8u",
      "    let n_i16: i16 = -32768i16",
      "    let n_u16: i16u = 65535i16u",
      "    let n_i32: i32 = -2147483648i32",
      "    let n_u32: i32u = 4294967295i32u",
      "    let n_i64_min: i64 = -9223372036854775808i64",
      "    let n_i64_max: i64 = 9223372036854775807i64",
      "    let n_u64_max: i64u = 18446744073709551615i64u",
      "    let n_i128_min: i128 = -170141183460469231731687303715884105728i128",
      "    let n_i128_max: i128 = 170141183460469231731687303715884105727i128",
      "    let n_u128_max: i128u = 340282366920938463463374607431768211455i128u",
      "    let b_t: bool = is_pos 1",
      "    let b_f: bool = is_pos (-1)",
      '    do! IO.print ""',
      '    do! IO.print "ascii"',
      '    do! IO.puts "こんにちは😀\\0end"',
      '    do! IO.puts u8"utf8-こんにちは😀\\0!"',
      '    do! IO.eprint "err-"',
      '    do! IO.eputs "line"',
      "    do! IO.print n_i8",
      "    do! IO.puts n_u8",
      "    do! IO.puts n_i16",
      "    do! IO.puts n_u16",
      "    do! IO.puts n_i32",
      "    do! IO.puts n_u32",
      "    do! IO.puts n_i64_min",
      "    do! IO.puts n_i64_max",
      "    do! IO.puts n_u64_max",
      "    do! IO.puts n_i128_min",
      "    do! IO.puts n_i128_max",
      "    do! IO.puts n_u128_max",
      "    do! IO.puts 0i64",
      "    do! IO.puts (neg_call 99)",
      "    do! (neg_call 7 |> IO.puts)",
      "    do! IO.print b_t",
      "    do! IO.puts b_f",
      "    do! IO.puts true",
      "    do! IO.puts false",
      '    let! r1 = IO.try_print "tp"',
      '    let! r2 = IO.try_puts "tl"',
      '    let! r3 = IO.try_eprint "ep"',
      '    let! r4 = IO.try_eputs "el"',
      "    let! r5 = 123i64 |> IO.try_puts",
      "    let! r6 = true |> IO.try_eputs",
      "    do! IO.puts (tag_result r1 * 100000 + tag_result r2 * 10000 + tag_result r3 * 1000 + tag_result r4 * 100 + tag_result r5 * 10 + tag_result r6)",
    ];
    const helpers = [
      reportResult,
      "def is_pos :: i64 -> bool = \\n -> n > 0",
      "def neg_call :: i64 -> i64 = \\n -> -n",
    ].join("\n");
    const generalBodyLines = directBodyLines.flatMap((line, idx) => {
      const doMatch = /^    do! (.+)$/.exec(line);
      if (doMatch) return [`    let _a${idx} = ${doMatch[1]}`, `    do! _a${idx}`];
      const letBangMatch = /^    let! (\w+) = (.+)$/.exec(line);
      if (letBangMatch) return [`    let _a${idx} = ${letBangMatch[2]}`, `    let! ${letBangMatch[1]} = _a${idx}`];
      return [line];
    });
    const directMainSrc = `${helpers}\ndef main :: own unit -> i32 = \\() ->\n${directBodyLines.join("\n")}\n    0\n`;
    const generalMainSrc = `${helpers}\ndef main :: own unit -> i32 = \\() ->\n${generalBodyLines.join("\n")}\n    0\n`;
    const topLevelSrc = `${helpers}\n${directBodyLines.map((l) => l.slice(4)).join("\n")}\n0\n`;

    const directMainFile = writeMain("direct-main", directMainSrc);
    const generalMainFile = writeMain("general-main", generalMainSrc);
    const topLevelFile = writeMain("top-level", topLevelSrc);

    const generalMainIr = join(directDir, "general-main.ll");
    execute(compiler, ["build", generalMainFile, "-O0", "--emit", "llvm", "-o", generalMainIr]);
    const generalMainIrText = readFileSync(generalMainIr, "utf8");
    const gmStart = generalMainIrText.indexOf("define internal fastcc i32 @tz.fn.Main.main(");
    const gmEnd = generalMainIrText.indexOf("\n}\n", gmStart);
    const gmBody = generalMainIrText.slice(gmStart, gmEnd);
    assert.ok(!generalMainIrText.includes("@tz.io.write_integer."), "general-path oracle must not emit @tz.io.write_integer.*");
    assert.ok(!gmBody.includes("@tsuzuri_io_write("), "general-path oracle Main.main must not call @tsuzuri_io_write directly");
    assert.ok(gmBody.includes("@tz.fn.IO.run") && gmBody.includes("@tz.fn.IO.puts"), "general-path oracle Main.main must call IO.puts and IO.run");

    const generalRefExe = join(directDir, `general-ref${exeSuffix}`);
    execute(compiler, ["build", generalMainFile, "-O3", "-o", generalRefExe]);
    const refOut = execute(generalRefExe, [], { encoding: null });

    for (const [label, file, extraStdout, testWasm] of [
      ["def main", directMainFile, Buffer.alloc(0), true],
      ["top-level", topLevelFile, Buffer.from("0\n"), false],
    ]) {
      const expectedStdout = Buffer.concat([refOut.stdout, extraStdout]);
      for (const args of [["-O0"], ["-O0", "--backend", "llvm"], ["-O3"]]) {
        const exe = join(directDir, `${label.replace(/\s+/g, "-")}-${args.join("")}${exeSuffix}`);
        execute(compiler, ["build", file, ...args, "-o", exe]);
        const actual = execute(exe, [], { encoding: null });
        assert.deepEqual(actual.stdout, expectedStdout, `${label} native ${args.join(" ")} stdout bytes`);
        assert.deepEqual(actual.stderr, refOut.stderr, `${label} native ${args.join(" ")} stderr bytes`);
      }
      if (testWasm) {
        for (const opt of ["-O0", "-O3"]) {
          const wasm = join(directDir, `${label.replace(/\s+/g, "-")}${opt}.wasm`);
          execute(compiler, ["build", file, "--target", "wasm32", opt, "-o", wasm]);
          const result = host(new WebAssembly.Module(readFileSync(wasm)));
          assert.equal(result.instance.exports.tsuzuri_main(), 0, `${label} wasm32 ${opt}`);
          assert.deepEqual(result.stdoutBytes, expectedStdout, `${label} wasm32 ${opt} stdout bytes`);
          assert.deepEqual(result.stderrBytes, refOut.stderr, `${label} wasm32 ${opt} stderr bytes`);
        }
      }
    }

    // Lone surrogate in direct position falls back to the general path: `try_puts` gives InvalidEncoding and `puts` traps.
    const surrogateTryFile = writeMain("surrogate-try", `${reportResult}\ndef main :: own unit -> i32 = \\() ->\n    let! r = IO.try_puts "\\uD800"\n    do! IO.puts (tag_result r)\n    0\n`);
    const surrogateTrapFile = writeMain("surrogate-trap", 'def main :: own unit -> i32 = \\() ->\n    do! IO.puts "before"\n    do! IO.puts "\\uD800"\n    do! IO.puts "after"\n    0\n');
    for (const opt of ["-O0", "-O3"]) {
      const tryExe = join(directDir, `surrogate-try${opt}${exeSuffix}`);
      execute(compiler, ["build", surrogateTryFile, opt, "-o", tryExe]);
      assert.equal(execute(tryExe, []).stdout, "3\n", `surrogate try_puts ${opt}`);
      const trapExe = join(directDir, `surrogate-trap${opt}${exeSuffix}`);
      execute(compiler, ["build", surrogateTrapFile, opt, "-o", trapExe]);
      const trapped = execute(trapExe, [], {}, false);
      assert.notEqual(trapped.status, 0, `surrogate puts traps ${opt}`);
      assert.equal(trapped.stdout, "before\n", `surrogate puts preserves prior output ${opt}`);
      const trapJson = execute(compiler, ["run", surrogateTrapFile, opt, "--json"], {}, false);
      assert.equal(trapJson.status, 1, `surrogate run --json status ${opt}`);
      assert.equal(JSON.parse(trapJson.stderr.trim()).code, "E2005", `surrogate run --json E2005 ${opt}`);
    }

    // Call form and pipeline form emit the same direct helper call and identical output.
    const callPipeFile = writeMain("call-pipe", "def main :: own unit -> i32 = \\() ->\n    let n = 42i64\n    do! IO.puts n\n    do! (n |> IO.puts)\n    let! r = n |> IO.try_puts\n    do! IO.puts (if Result.is_ok (ref r) then 1i64 else 0i64)\n    0\n");
    const callPipeIr = join(directDir, "call-pipe.ll");
    execute(compiler, ["build", callPipeFile, "-O0", "--emit", "llvm", "-o", callPipeIr]);
    const callPipeIrText = readFileSync(callPipeIr, "utf8");
    const cpMainStart = callPipeIrText.indexOf("define internal fastcc i32 @tz.fn.Main.main(");
    const cpMainEnd = callPipeIrText.indexOf("\n}\n", cpMainStart);
    const cpMainBody = callPipeIrText.slice(cpMainStart, cpMainEnd);
    assert.equal((cpMainBody.match(/@tz\.io\.write_integer\.64s\.ln\(/g) ?? []).length, 4, "all four integer writes use direct helper");
    assert.ok(!cpMainBody.includes("@tz.fn.IO.puts") && !cpMainBody.includes("@tz.fn.IO.run"), "Main.main skips IO.puts/IO.run");

    // Failure parity: read-only / closed stdout, `--trap-info` 1-line report, and WASM host writeFailure/writeUnavailable.
    const failDirectFile = writeMain("fail-direct", 'def main :: own unit -> i32 = \\() ->\n    do! IO.puts 5050\n    do! IO.eprint "after"\n    0\n');
    const failGeneralFile = writeMain("fail-general", 'def main :: own unit -> i32 = \\() ->\n    let a = IO.puts 5050\n    do! a\n    do! IO.eprint "after"\n    0\n');
    for (const opt of ["-O0", "-O3"]) {
      const dExe = join(directDir, `fail-direct${opt}${exeSuffix}`);
      const gExe = join(directDir, `fail-general${opt}${exeSuffix}`);
      execute(compiler, ["build", failDirectFile, opt, "--trap-info", "-o", dExe]);
      execute(compiler, ["build", failGeneralFile, opt, "--trap-info", "-o", gExe]);
      const ro = openSync(failDirectFile, "r");
      try {
        const dRes = execute(dExe, [], { stdio: ["pipe", ro, "pipe"] }, false);
        const gRes = execute(gExe, [], { stdio: ["pipe", ro, "pipe"] }, false);
        assert.notEqual(dRes.status, 0, `direct read-only stdout traps ${opt}`);
        assert.equal(dRes.status, gRes.status, `read-only stdout exit status parity ${opt}`);
        assert.equal(dRes.stderr.trim(), `trap: non-exhaustive match at ${failDirectFile}:2:9`, `direct trap line ${opt}`);
        assert.equal(gRes.stderr.trim(), `trap: non-exhaustive match at ${failGeneralFile}:3:9`, `general trap line ${opt}`);
      } finally {
        closeSync(ro);
      }
      if (!isWin) {
        const dClosed = execute("sh", ["-c", 'exec "$1" >&-', "sh", dExe], {}, false);
        const gClosed = execute("sh", ["-c", 'exec "$1" >&-', "sh", gExe], {}, false);
        assert.notEqual(dClosed.status, 0, `direct closed stdout traps ${opt}`);
        assert.equal(dClosed.status, gClosed.status, `closed stdout exit status parity ${opt}`);
        assert.equal(dClosed.stderr.trim(), `trap: non-exhaustive match at ${failDirectFile}:2:9`, `direct closed trap line ${opt}`);
        assert.equal(gClosed.stderr.trim(), `trap: non-exhaustive match at ${failGeneralFile}:3:9`, `general closed trap line ${opt}`);
      }
      const dWasm = join(directDir, `fail-direct${opt}.wasm`);
      execute(compiler, ["build", failDirectFile, "--target", "wasm32", opt, "-o", dWasm]);
      const dMod = new WebAssembly.Module(readFileSync(dWasm));
      for (const opts of [{ writeFailure: true }, { writeUnavailable: true }]) {
        const h = host(dMod, [], opts);
        assert.throws(() => h.instance.exports.tsuzuri_main(), WebAssembly.RuntimeError, `direct wasm trap ${opt}`);
        assert.equal(h.stderr, "", `direct wasm stops before eprint ${opt}`);
      }
    }

    // Direct `try_print ""` still calls `tsuzuri_io_write` and reports Unavailable / WriteFailed.
    const tryFailFile = writeMain("try-fail", `${reportResult}\ndef main :: own unit -> i32 = \\() ->\n    let! r0 = IO.try_print ""\n    let! r1 = IO.try_puts 5050\n    let! r2 = IO.try_puts true\n    do! IO.eputs (tag_result r0 * 100 + tag_result r1 * 10 + tag_result r2)\n    0\n`);
    for (const opt of ["-O0", "-O3"]) {
      const wasm = join(directDir, `try-fail${opt}.wasm`);
      execute(compiler, ["build", tryFailFile, "--target", "wasm32", opt, "-o", wasm]);
      const mod = new WebAssembly.Module(readFileSync(wasm));
      const okH = host(mod);
      assert.equal(okH.instance.exports.tsuzuri_main(), 0);
      assert.equal(okH.stdout, "5050\ntrue\n");
      assert.equal(okH.stdoutWrites, 3, `length-0 print still calls write (${opt})`);
      assert.equal(okH.stderr, "0\n");
      const failH = host(mod, [], { writeFailure: true });
      assert.equal(failH.instance.exports.tsuzuri_main(), 0);
      assert.equal(failH.stderr, "111\n", `direct try_ WriteFailed (${opt})`);
      const unavailH = host(mod, [], { writeUnavailable: true });
      assert.equal(unavailH.instance.exports.tsuzuri_main(), 0);
      assert.equal(unavailH.stderr, "222\n", `direct try_ Unavailable (${opt})`);
      if (!isWin) {
        const exe = join(directDir, `try-fail${opt}${exeSuffix}`);
        execute(compiler, ["build", tryFailFile, opt, "-o", exe]);
        const closed = execute("sh", ["-c", 'exec "$1" >&-', "sh", exe]);
        assert.equal(closed.stderr, "222\n", `native closed stdout direct try_ Unavailable (${opt})`);
      }
    }

    // WASI: `--wasm-host wasi` strips `tsuzuri_io` import and produces the same output via Node WASI.
    const wasiDirectFile = writeMain("wasi-direct", 'def main :: own unit -> i32 = \\() ->\n    do! IO.print ""\n    do! IO.puts "wasi-こんにちは"\n    do! IO.puts (-9223372036854775808i64)\n    do! IO.puts true\n    0\n');
    const wasiGeneralFile = writeMain("wasi-general", 'def main :: own unit -> i32 = \\() ->\n    let a0 = IO.print ""\n    do! a0\n    let a1 = IO.puts "wasi-こんにちは"\n    do! a1\n    let a2 = IO.puts (-9223372036854775808i64)\n    do! a2\n    let a3 = IO.puts true\n    do! a3\n    0\n');
    const wasiGeneralIr = join(directDir, "wasi-general.ll");
    execute(compiler, ["build", wasiGeneralFile, "--target", "wasm32", "-O0", "--emit", "llvm", "-o", wasiGeneralIr]);
    const wasiGeneralIrText = readFileSync(wasiGeneralIr, "utf8");
    const wgStart = wasiGeneralIrText.indexOf("define internal fastcc i32 @tz.fn.Main.main(");
    const wgEnd = wasiGeneralIrText.indexOf("\n}\n", wgStart);
    const wgBody = wasiGeneralIrText.slice(wgStart, wgEnd);
    assert.ok(!wasiGeneralIrText.includes("@tz.io.write_integer."), "WASI general-path oracle must not emit @tz.io.write_integer.*");
    assert.ok(!wgBody.includes("@tsuzuri_io_write("), "WASI general-path oracle Main.main must not call @tsuzuri_io_write directly");
    assert.ok(wgBody.includes("@tz.fn.IO.run") && wgBody.includes("@tz.fn.IO.puts"), "WASI general-path oracle Main.main must call IO.puts and IO.run");
    const wasiGeneral = join(directDir, "wasi-general.wasm");
    execute(compiler, ["build", wasiGeneralFile, "--target", "wasm32", "--wasm-host", "wasi", "-O3", "-o", wasiGeneral]);
    const wasiExpected = execute(process.execPath, [wasiHost, wasiGeneral, ".", directDir]).stdout;
    for (const opt of ["-O0", "-O3"]) {
      const wasiDirect = join(directDir, `wasi-direct${opt}.wasm`);
      execute(compiler, ["build", wasiDirectFile, "--target", "wasm32", "--wasm-host", "wasi", opt, "-o", wasiDirect]);
      const imports = WebAssembly.Module.imports(new WebAssembly.Module(readFileSync(wasiDirect)));
      assert.ok(!imports.some((entry) => entry.module === "tsuzuri_io"), `WASI ${opt} must not import tsuzuri_io`);
      const wasiActual = execute(process.execPath, [wasiHost, wasiDirect, ".", directDir]).stdout;
      assert.equal(wasiActual, wasiExpected, `WASI ${opt} stdout parity`);
    }

    // Structure: direct-only native `-O3` omits UTF-8 conversion and heap-small; wasm32 is smaller than general path.
    const slimDirectFile = writeMain("slim-direct", 'def main :: own unit -> i32 = \\() ->\n    do! IO.puts "hello"\n    do! IO.puts 5050i64\n    do! IO.puts true\n    0\n');
    const slimGeneralFile = writeMain("slim-general", 'def main :: own unit -> i32 = \\() ->\n    let a = IO.puts "hello"\n    let b = IO.puts 5050i64\n    let c = IO.puts true\n    do! a\n    do! b\n    do! c\n    0\n');
    if (!isWin) {
      const slimExe = join(directDir, "slim-direct.bin");
      execute(compiler, ["build", slimDirectFile, "-O3", "-o", slimExe]);
      const nmOut = spawnSync(process.env.TSUZURI_NM ?? "nm", ["-a", slimExe], { encoding: "utf8" });
      if (!nmOut.error && nmOut.status === 0) {
        for (const forbidden of ["Utf8String.of_str", "tz.utf8string.from_string.bulk", "tz.string.concat_into", "tsuzuri_small_"]) {
          assert.ok(!nmOut.stdout.includes(forbidden), `direct-only -O3 executable should not link ${forbidden}`);
        }
      }
    }
    const slimDirectWasm = join(directDir, "slim-direct.wasm");
    const slimGeneralWasm = join(directDir, "slim-general.wasm");
    execute(compiler, ["build", slimDirectFile, "--target", "wasm32", "-O3", "-o", slimDirectWasm]);
    execute(compiler, ["build", slimGeneralFile, "--target", "wasm32", "-O3", "-o", slimGeneralWasm]);
    assert.ok(statSync(slimDirectWasm).size < statSync(slimGeneralWasm).size,
      `direct wasm32 (${statSync(slimDirectWasm).size} B) < general wasm32 (${statSync(slimGeneralWasm).size} B)`);

    // Determinism across repeated runs and parallel emit (>= 64 functions, TSUZURI_THREADS=1 vs 8).
    const parallelLines = [];
    for (let i = 0; i < 68; i += 1) {
      parallelLines.push(`def emit_${i} :: i64 -> unit = \\x ->\n    do! IO.puts "f${i}"\n    do! IO.puts (x + ${i}i64)\n    do! IO.print (x > ${i}i64)\n    ()`);
    }
    parallelLines.push("def main :: own unit -> i32 = \\() ->");
    for (let i = 0; i < 68; i += 1) parallelLines.push(`    let _ = emit_${i} 1i64`);
    parallelLines.push("    0\n");
    const parallelFile = writeMain("parallel-direct", parallelLines.join("\n"));
    const ir1 = join(directDir, "parallel-t1.ll");
    const ir2 = join(directDir, "parallel-t1-again.ll");
    const ir8 = join(directDir, "parallel-t8.ll");
    execute(compiler, ["build", parallelFile, "-O0", "--emit", "llvm", "-o", ir1], { env: { ...process.env, TSUZURI_THREADS: "1" } });
    execute(compiler, ["build", parallelFile, "-O0", "--emit", "llvm", "-o", ir2], { env: { ...process.env, TSUZURI_THREADS: "1" } });
    execute(compiler, ["build", parallelFile, "-O0", "--emit", "llvm", "-o", ir8], { env: { ...process.env, TSUZURI_THREADS: "8" } });
    const ir1Text = readFileSync(ir1, "utf8");
    assert.equal(readFileSync(ir2, "utf8"), ir1Text, "repeated --emit llvm is deterministic");
    assert.equal(readFileSync(ir8, "utf8"), ir1Text, "parallel emit (68 functions, TSUZURI_THREADS=1 vs 8) is deterministic");
    assert.equal((ir1Text.match(/^declare i32 @tsuzuri_io_write\(/gm) ?? []).length, 1, "tsuzuri_io_write declared once across 68 functions");
    assert.equal((ir1Text.match(/^define internal i32 @tz\.io\.write_integer\.64s\.ln\(/gm) ?? []).length, 1, "write_integer.64s.ln defined once across 68 functions");
    console.log("IO: PM24 direct literal/integer/bool output, pipes, traps, WASI, structure and parallel IR determinism passed");
  } finally {
    rmSync(directDir, { recursive: true, force: true });
  }
  // PM26: write-only non-WASI wasm32 modules omit `tsuzuri_alloc`/`tsuzuri_free` exports while
  // keeping `memory`/`tsuzuri_main`, IR weak definitions, and all read/host-ABI/net/counting exports.
  const pm26Dir = mkdtempSync(join(tmpdir(), "tsuzuri-io-pm26-"));
  try {
    const writeCase = (name, code) => {
      const dir = join(pm26Dir, name);
      mkdirSync(dir, { recursive: true });
      writeFileSync(join(dir, "Main.tz"), code);
      return dir;
    };
    const exportNames = (wasmPath) =>
      WebAssembly.Module.exports(new WebAssembly.Module(readFileSync(wasmPath))).map(e => e.name).sort();
    const runWriteOnlyHost = (wasmPath, { writeFailure = false, writeUnavailable = false } = {}) => {
      const mod = new WebAssembly.Module(readFileSync(wasmPath));
      const writes = [[], []];
      let inst;
      inst = new WebAssembly.Instance(mod, {
        tsuzuri_io: {
          write(destination, pointer, length) {
            assert.ok(destination === 1 || destination === 2);
            if (writeUnavailable && destination === 1) return 2;
            if (writeFailure && destination === 1) return 1;
            writes[destination - 1].push(Buffer.from(new Uint8Array(inst.exports.memory.buffer, pointer, Number(length))));
            return 0;
          },
        },
      });
      const exitCode = inst.exports.tsuzuri_main();
      return {
        exitCode,
        stdout: Buffer.concat(writes[0]).toString(),
        stderr: Buffer.concat(writes[1]).toString(),
      };
    };

    const writeOnlyProg = writeCase("write-only", `
def main :: unit -> i32 = \\() ->
    let! r = IO.try_puts "hello"
    do! IO.puts 5050i64
    do! IO.eputs "err"
    match r with
    | Result.Ok () -> 7
    | Result.Error _ -> 11
`);
    const dynamicProg = writeCase("dynamic-write", `
def main :: unit -> i32 = \\() ->
    let n = 42
    do! IO.puts $"n = {n}"
    0
`);
    const argsProg = writeCase("write-args", `
def main :: own [string] -> i32 = \\args ->
    do! IO.puts args.length
    args.length as i32
`);
    const jspiProg = writeCase("write-jspi", `
def main :: unit -> i32 = \\() ->
    tzroutine { () }
    do! IO.puts 5050i64
    0
`);
    const readProg = writeCase("read-line", `
def main :: unit -> i32 = \\() ->
    let! line = IO.gets ()
    do! IO.puts line
    0
`);
    const hostAbiProg = writeCase("host-abi", `
export def echo :: string -> i64 = \\s -> s.length
def main :: unit -> i32 = \\() ->
    do! IO.puts "ok"
    0
`);
    const netProg = writeCase("net-write", `
def main :: unit -> i32 = \\() ->
    let address = Maybe.get (Net.parse_ip 80 (ref "127.0.0.1"))
    let! _ = Net.connect address Maybe.None
    do! IO.puts "ok"
    0
`);

    for (const opt of ["-O0", "-O3"]) {
      const woWasm = join(pm26Dir, `wo${opt}.wasm`);
      execute(compiler, ["build", writeOnlyProg, "--target", "wasm32", opt, "-o", woWasm]);
      const woExports = exportNames(woWasm);
      assert.ok(!woExports.includes("tsuzuri_alloc") && !woExports.includes("tsuzuri_free"), `write-only ${opt}: ${woExports}`);
      assert.ok(woExports.includes("memory") && woExports.includes("tsuzuri_main"), `write-only ${opt}: ${woExports}`);
      const okRun = runWriteOnlyHost(woWasm);
      assert.equal(okRun.stdout, "hello\n5050\n");
      assert.equal(okRun.stderr, "err\n");
      assert.equal(okRun.exitCode, 7);
      assert.throws(() => runWriteOnlyHost(woWasm, { writeFailure: true }), WebAssembly.RuntimeError);
      assert.throws(() => runWriteOnlyHost(woWasm, { writeUnavailable: true }), WebAssembly.RuntimeError);

      const dynWasm = join(pm26Dir, `dyn${opt}.wasm`);
      execute(compiler, ["build", dynamicProg, "--target", "wasm32", opt, "-o", dynWasm]);
      const dynExports = exportNames(dynWasm);
      assert.ok(!dynExports.includes("tsuzuri_alloc") && !dynExports.includes("tsuzuri_free"), `dynamic ${opt}: ${dynExports}`);
      assert.equal(runWriteOnlyHost(dynWasm).stdout, "n = 42\n");

      const argsWasm = join(pm26Dir, `args${opt}.wasm`);
      execute(compiler, ["build", argsProg, "--target", "wasm32", opt, "-o", argsWasm]);
      const argsExports = exportNames(argsWasm);
      assert.ok(!argsExports.includes("tsuzuri_alloc") && !argsExports.includes("tsuzuri_free"), `args ${opt}: ${argsExports}`);
      const argsRun = runWriteOnlyHost(argsWasm);
      assert.equal(argsRun.stdout, "0\n");
      assert.equal(argsRun.exitCode, 0);

      const jspiWasm = join(pm26Dir, `jspi${opt}.wasm`);
      execute(compiler, ["build", jspiProg, "--target", "wasm32", "--wasm-feature", "jspi", opt, "-o", jspiWasm]);
      assert.ok(WebAssembly.validate(readFileSync(jspiWasm)), `jspi ${opt} must validate`);
      assert.deepEqual(exportNames(jspiWasm), ["memory", "tsuzuri_main", "tsuzuri_tz_entry", "tsuzuri_tz_fire"]);

      const readWasm = join(pm26Dir, `read${opt}.wasm`);
      execute(compiler, ["build", readProg, "--target", "wasm32", opt, "-o", readWasm]);
      const readExports = exportNames(readWasm);
      assert.ok(readExports.includes("tsuzuri_alloc") && readExports.includes("tsuzuri_free"), `read ${opt}: ${readExports}`);
      const readRun = host(new WebAssembly.Module(readFileSync(readWasm)), ["typed"]);
      assert.equal(readRun.instance.exports.tsuzuri_main(), 0);
      assert.equal(readRun.stdout, 'Some "typed"\n');

      const countWasm = join(pm26Dir, `counting${opt}.wasm`);
      execute(compiler, ["build", writeOnlyProg, "--target", "wasm32", "--allocator", "counting", opt, "-o", countWasm]);
      const countExports = exportNames(countWasm);
      assert.ok(countExports.includes("tsuzuri_alloc") && countExports.includes("tsuzuri_free") && countExports.includes("tsuzuri_alloc_stats"), `counting ${opt}: ${countExports}`);

      const abiWasm = join(pm26Dir, `abi${opt}.wasm`);
      execute(compiler, ["build", hostAbiProg, "--target", "wasm32", opt, "-o", abiWasm]);
      const abiExports = exportNames(abiWasm);
      assert.ok(abiExports.includes("tsuzuri_alloc") && abiExports.includes("tsuzuri_free"), `host-abi ${opt}: ${abiExports}`);

      const netWasm = join(pm26Dir, `net${opt}.wasm`);
      execute(compiler, ["build", netProg, "--target", "wasm32", "--wasm-feature", "net", "--wasm-feature", "jspi", opt, "-o", netWasm]);
      const netExports = exportNames(netWasm);
      assert.ok(netExports.includes("tsuzuri_alloc") && netExports.includes("tsuzuri_free"), `net ${opt}: ${netExports}`);
    }

    // D3: IR keeps weak `tsuzuri_alloc`/`tsuzuri_free` definitions on `--emit llvm --target wasm32`.
    const woIr = join(pm26Dir, "wo.ll");
    execute(compiler, ["build", writeOnlyProg, "--target", "wasm32", "-O0", "--emit", "llvm", "-o", woIr]);
    const woIrText = readFileSync(woIr, "utf8");
    assert.match(woIrText, /^define weak ptr @tsuzuri_alloc\(/m);
    assert.match(woIrText, /^define weak void @tsuzuri_free\(/m);
    console.log("IO: PM26 write-only wasm32 allocator export omission and D2-D5 invariants passed");
  } finally {
    rmSync(pm26Dir, { recursive: true, force: true });
  }
  console.log("IO: EOF/CRLF/long lines, encoding/errors, ABI guards, composition, interactive prompts, object linking and ASan/UBSan zero-live allocations passed");
} finally {
  rmSync(root, { recursive: true, force: true });
  rmSync(probeRoot, { recursive: true, force: true });
}
