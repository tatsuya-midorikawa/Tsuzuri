import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, readdirSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, "target/debug/tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";
const temporary = mkdtempSync(join(tmpdir(), "tsuzuri-computations-"));
const fixture = join(root, "tests/fixtures/computations");
const sanitizer = process.env.TSUZURI_ASAN === "1" ? ["-fsanitize=address"] : [];
const exeSuffix = process.platform === "win32" ? ".exe" : "";
const nativeLibraries = process.platform === "win32" ? [] : ["-lm"];

function execute(program, args, success = true) {
  const result = spawnSync(program, args, {
    cwd: root, encoding: "utf8", timeout: 180_000, maxBuffer: 4 * 1024 * 1024,
  });
  if (result.error) throw result.error;
  if (success) {
    assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  }
  return result;
}
const cli = (args, success) => execute(compiler, args, success);
const cases = [
  ["generic", [40n], 42n],
  ["generic", [(1n << 63n) - 1n], -(1n << 63n) + 1n],
  // Both spellings give 40 + 2: 42 * 100 + 42.
  ["alias_spelling", [40n], 4242n],
  ["unit_bind", [], 42n],
  ["choices", [1], 42n],
  ["choices", [0], 20n],
  ["skipped_bind", [], 0n],
  ["yields", [], 42n],
  ["keyword_loops", [], 42n],
  ["flow_bind", [], 42n],
  ["branches", [1], 42n],
  ["branches", [0], 23n],
  ["zero_branch", [1], 42n],
  ["zero_branch", [0], 0n],
  ["loop_sum", [0n], 0n],
  ["loop_sum", [257n], 256n * 257n * 513n / 6n],
  ["nested_loops", [], 90n],
  ["owned_iterations", [], 36n],
  ["empty_loops", [], 42n],
  ["skip_delayed_tail", [], 42n],
  ["run_without_delay", [], 42n],
  ["lazy_snapshots", [], 12n],
  ["discarded_lazy", [], 42n],
  ["evaluation_order", [], 3n],
  ["borrowed", [], 42n],
  ["type_classes", [], 42n],
  ["array_bind", [], 3n],
  ["explicit_array_bind", [], 3n],
  ["nested_task", [], 42n],
  ["task_payload", [], 42n],
  ["while_delegate", [], 42n],
  ["numeric_boundary", [], -128n],
  ["decimal", [], 0.3],
  ["negative_zero", [], -0],
  ["nan_result", [], 1],
  ["heap_cycles", [8192n], 8192n * 275n],
  ["implicit_option", [1], 42n],
  ["implicit_option", [0], -1n],
  ["implicit_result", [1], 42n],
  ["implicit_result", [0], 7n],
  ["implicit_mixed", [0, 0], -1n],
  ["implicit_mixed", [1, 0], 7n],
  ["implicit_mixed", [1, 1], 42n],
  ["implicit_choice", [1], 42n],
  ["implicit_choice", [0], 20n],
  ["implicit_and", [1], 42n],
  ["implicit_and", [0], -1n],
  ["implicit_match", [1], 42n],
  ["implicit_match", [0], -1n],
  ["implicit_task", [1], 42n],
  ["implicit_task", [0], -1n],
  ["implicit_cold", [], 42n],
  ["gd91_destructuring_shadow", [], 12n],
  ["gd91_deep_destructuring", [], 5n],
  ["opt_scalar", [], 84n],
  ["opt_pipeline", [], 84n],
  ["opt_read_array", [], 8n],
  ["opt_read_string", [], 52n],
  ["opt_consumed_string", [], 12n],
  ["opt_copy_result", [], 104n],
  ["opt_mutable_bound_array", [], 42n],
  ["opt_mutable_bound_scalar", [], 43n],
  ["opt_snapshot_argument", [], 122n],
  ["opt_direct_snapshot", [], 122n],
  ["opt_callee_replaced", [], 1042n],
  ["opt_escaping", [], 65n],
  ["opt_return_borrow", [], 42n],
  ["opt_mutual", [], 42n],
  ["opt_two_callbacks", [], 45n],
  ["opt_initializer", [], 41n],
  ["opt_custom_operations", [], 53n],
  ["opt_empty_initializer", [], 1n],
  ["opt_list_initializer", [], 5n],
];
const traps = ["trap_bind", "trap_loop", "opt_trap_index"];
const cValue = (value) => typeof value === "bigint"
  ? value < 0n ? `(-INT64_C(${-value}))` : `INT64_C(${value})`
  : String(value);

try {
  cli(["check", fixture]);
  cli(["build", fixture, "--emit", "header", "-o", join(temporary, "computations.h")]);
  const ir = join(temporary, "computations.ll");
  const repeatedIr = join(temporary, "repeated.ll");
  cli(["build", fixture, "--emit", "llvm", "-o", ir]);
  cli(["build", join(fixture, "Flow.tc"), "--emit", "llvm", "-o", repeatedIr]);
  const sourceIr = readFileSync(ir, "utf8");
  assert.equal(readFileSync(repeatedIr, "utf8"), sourceIr);
  for (const method of ["Bind", "Return", "Yield", "Combine", "Delay", "Run", "For", "While"]) {
    if (method === "Bind" && process.env.TSUZURI_SIMPLIFY !== "off") {
      assert.doesNotMatch(sourceIr, /@tz\.fn\.Flow\.Bind(?:[.(])/);
    } else {
      assert.match(sourceIr, new RegExp(`@tz\\.fn\\.Flow\\.${method}(?:[.(])`));
    }
  }
  let trackedIr = sourceIr.replaceAll("@malloc", "@tracked_alloc").replaceAll("@calloc", "@tracked_calloc").replaceAll("@free", "@tracked_free").replaceAll("@realloc", "@tracked_realloc");
  if (sanitizer.length) trackedIr = trackedIr.replace(/ nounwind(?=[^{}\n]* \{)/g, " nounwind sanitize_address");
  writeFileSync(ir, trackedIr);
  const host = join(temporary, "host.c");
  writeFileSync(host, `
#undef NDEBUG
#include <assert.h>
#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "computations.h"
static uint64_t live, allocated;
void *tracked_alloc(uint64_t size) {
    uint64_t *pointer = malloc((size_t)size + 16);
    assert(pointer);
    pointer[0] = size;
    pointer[1] = UINT64_C(0x51a110ca7e);
    live += size;
    allocated += size;
    return pointer + 2;
}
void *tracked_calloc(uint64_t count, uint64_t size) { uint64_t total = count * size; void *p = tracked_alloc(total); if (p) memset(p, 0, (size_t)total); return p; }
void tracked_free(void *value) {
    if (!value) return;
    uint64_t *pointer = (uint64_t *)value - 2;
    assert(pointer[1] == UINT64_C(0x51a110ca7e));
    pointer[1] = 0;
    assert(live >= pointer[0]);
    live -= pointer[0];
    free(pointer);
}
void *tracked_realloc(void *value, uint64_t size) {
    if (!value) return size ? tracked_alloc(size) : NULL;
    if (!size) { tracked_free(value); return NULL; }
    uint64_t *pointer = (uint64_t *)value - 2;
    assert(pointer[1] == UINT64_C(0x51a110ca7e));
    uint64_t old_size = pointer[0];
    pointer = realloc(pointer, (size_t)size + 16);
    assert(pointer);
    pointer[0] = size;
    live = live - old_size + size;
    return pointer + 2;
}
int main(int argc, char **argv) {
    if (argc == 2) {
        switch (atoi(argv[1])) {
            ${traps.map((name, index) => `case ${index}: (void)tz_${name}(); break;`).join("\n")}
            default: return 2;
        }
        return 0;
    }
    ${cases.map(([name, args, expected]) => {
      const call = `tz_${name}(${args.map(cValue).join(", ")})`;
      const condition = Object.is(expected, -0)
        ? `${call} == 0.0 && signbit(${call})`
        : `${call} == ${cValue(expected)}`;
      return `assert(${condition}); assert(live == 0);`;
    }).join("\n")}
#ifdef TRACKING
    assert(allocated > 16 * 1024 * 1024);
    uint64_t before = allocated;
    assert(tz_array_bind() == 3);
    uint64_t implicit_cost = allocated - before;
    before = allocated;
    assert(tz_explicit_array_bind() == 3);
    assert(allocated - before == implicit_cost);
    assert(live == 0);
#endif
    return 0;
}
`);
  for (const optimization of [0, 3]) {
    const native = join(temporary, `native-${optimization}${exeSuffix}`);
    execute(clang, ["-std=c11", `-O${optimization}`, "-Wno-override-module", "-DTRACKING", ...sanitizer,
      host, ir, ...nativeLibraries, "-o", native]);
    execute(native, []);
    for (const [index, name] of traps.entries()) {
      assert.notEqual(execute(native, [String(index)], false).status, 0, `native ${name}`);
    }

    const object = join(temporary, `computations-${optimization}.o`);
    const linked = join(temporary, `object-host-${optimization}${exeSuffix}`);
    cli(["build", fixture, "--emit", "object", `-O${optimization}`, "-o", object]);
    execute(clang, ["-std=c11", ...sanitizer, host, object, ...nativeLibraries, "-o", linked]);
    execute(linked, []);

    const wasm = join(temporary, `computations-${optimization}.wasm`);
    cli(["build", fixture, "--target", "wasm32", `-O${optimization}`, "-o", wasm]);
    const module = await WebAssembly.compile(readFileSync(wasm));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    const instance = await WebAssembly.instantiate(module);
    for (const [name, args, expected] of cases) {
      assert.equal(instance.exports[`tz_${name}`](...args), expected, `WASM -O${optimization} ${name}`);
    }
    for (const name of traps) {
      const isolated = await WebAssembly.instantiate(module);
      assert.throws(() => isolated.exports[`tz_${name}`](), WebAssembly.RuntimeError, name);
    }
    assert.ok(instance.exports.memory.buffer.byteLength <= 16 * 1024 * 1024);
    const repeated = join(temporary, `repeated-${optimization}.wasm`);
    cli(["build", fixture, "--target", "wasm32", `-O${optimization}`, "-o", repeated]);
    assert.deepEqual(readFileSync(repeated), readFileSync(wasm));
    assert.equal(cli(["run", "examples/computations", `-O${optimization}`]).stdout.replace(/\r\n/g, "\n"), "42\n");
    console.log(`Computations -O${optimization}: ${cases.length} native/WASM results, ${traps.length} traps, deterministic output, owned memory reclaimed`);
  }

  // W31: top-level control statements before the first `let!` / `do!` in direct-style entry code.
  const entryDir = join(temporary, "entry-before-bind");
  mkdirSync(entryDir);
  const entryMain = join(entryDir, "Main.tz");
  const entryChecks = [
    ["let mut n = 0\nwhile n < 3 do\n    n = n + 1\ndo! IO.puts $\"n={n}\"\nn\n", "n=3\n3\n"],
    ["for k in [1, 2] do\n    do! IO.puts $\"k={k}\"\ndo! IO.puts \"done\"\n0\n", "k=1\nk=2\ndone\n0\n"],
    ["let mut n = 0\nif n == 0 then\n    n = 4\ndo! IO.puts $\"n={n}\"\nn\n", "n=4\n4\n"],
  ];
  for (const [source, expectedStdout] of entryChecks) {
    writeFileSync(entryMain, source);
    for (const optimization of [0, 3]) {
      const ran = cli(["run", entryDir, `-O${optimization}`]);
      assert.equal(ran.stdout.replace(/\r\n/g, "\n"), expectedStdout);
    }
  }
  writeFileSync(entryMain, entryChecks[0][0]);
  const entryIrA = join(temporary, "entry-w31-a.ll");
  const entryIrB = join(temporary, "entry-w31-b.ll");
  cli(["build", entryDir, "--target", "wasm32", "--emit", "llvm", "-O3", "-o", entryIrA]);
  cli(["build", entryDir, "--target", "wasm32", "--emit", "llvm", "-O3", "-o", entryIrB]);
  assert.deepEqual(readFileSync(entryIrA), readFileSync(entryIrB));
  writeFileSync(entryMain, `export def keep :: i64\nfn keep = 0\n\n${entryChecks[0][0]}`);
  const entryWasmA = join(temporary, "entry-w31-a.wasm");
  const entryWasmB = join(temporary, "entry-w31-b.wasm");
  cli(["build", entryDir, "--target", "wasm32", "-O3", "-o", entryWasmA]);
  cli(["build", entryDir, "--target", "wasm32", "-O3", "-o", entryWasmB]);
  assert.deepEqual(readFileSync(entryWasmA), readFileSync(entryWasmB));

  // W38: bare `do` statements before the last expression of top-level code that binds nothing keep
  // that expression as the entry's value (an `IO` value runs once), as the same code without `do`.
  for (const [source, expectedStdout] of [
    ["let mut n = 0\ndo Debug.print \"w38\"\nn\n", "0\n"],
    ["do Debug.print \"w38\"\n\"s\"\n", "s\n"],
    ["do Debug.print \"w38\"\nIO.puts \"y\"\n", "y\n"],
  ]) {
    writeFileSync(entryMain, source);
    for (const optimization of [0, 3]) {
      const ran = cli(["run", entryDir, `-O${optimization}`]);
      assert.equal(ran.stdout.replace(/\r\n/g, "\n"), expectedStdout, source);
      assert.match(ran.stderr, /w38/, source);
    }
  }
  // A builder that produces unit still composes the body of an arm of a last unit `match`: its
  // `Zero` runs after the arm's statements (W38, review round 1).
  const traceBuilder = join(entryDir, "Trace.tc");
  writeFileSync(traceBuilder, "def Zero :: unit\nfn Zero = Debug.print \"zero\"\n");
  writeFileSync(entryMain, "do Debug.print \"outer\"\nmatch true with\n| true -> {\n    do Debug.print \"inner\";\n    ()\n}\n| false -> ()\n");
  for (const optimization of [0, 3]) {
    const ran = cli(["run", entryDir, `-O${optimization}`]);
    assert.equal(ran.stdout, "");
    assert.match(ran.stderr, /outer\s+inner\s+zero/);
  }
  rmSync(traceBuilder);
  // A last statement written with `do` keeps its unit operand: `do 42` is no entry value.
  writeFileSync(entryMain, "do Debug.print \"w38\"\ndo 42\n");
  const doValue = cli(["check", entryDir, "--json"], false);
  assert.equal(doValue.status, 1);
  assert.equal(JSON.parse(doValue.stderr.split("\n")[0]).code, "E1003");

  // W43: a lambda or block without a result type keeps its last expression as its value after bare
  // `do` statements, and a `do!` in an arm of that expression runs where it is written.
  const inMain = (body) => `def main :: unit -> i32 = \\() ->\n${body.split("\n").map((line) => `    ${line}`).join("\n")}\n`;
  for (const [body, expectedStdout] of [
    ["let f = \\() ->\n    let n = 5\n    do Debug.print \"w43\"\n    n\ndo! IO.puts (str (f ()))\n0", "5\n"],
    ["let f = \\(c: Maybe<i64>) ->\n    do Debug.print \"w43\"\n    match c with\n    | Some v ->\n        do Debug.print \"some\"\n        v\n    | None -> 0\ndo! IO.puts (str (f (Maybe.Some 3)))\n0", "3\n"],
    ["let c = true\nlet v =\n    if c then\n        do Debug.print \"w43\"\n        1\n    else\n        0\ndo! IO.puts (str v)\n0", "1\n"],
    ["let f = \\(c: bool) ->\n    do Debug.print \"w43\"\n    match c with\n    | true ->\n        do! IO.puts \"t\"\n        1\n    | false -> 0\ndo! IO.puts (str (f true))\n0", "t\n1\n"],
    // W46: bare `do` without binds ending in `if` or `while` runs directly.
    ["let f = \\c ->\n    do Debug.print \"w43\"\n    if c then 1 else 2\ndo! IO.puts (str (f true) + \",\" + str (f false))\n0", "1,2\n"],
    ["let f = \\() ->\n    let mut n = 0\n    do Debug.print \"w43\"\n    while n < 3 do\n        n = n + 1\n        Debug.print (str n)\nf ()\ndo! IO.puts \"ok\"\n0", "ok\n"],
  ]) {
    writeFileSync(entryMain, inMain(body));
    for (const optimization of [0, 3]) {
      const ran = cli(["run", entryDir, `-O${optimization}`]);
      assert.equal(ran.stdout.replace(/\r\n/g, "\n"), expectedStdout, body);
      assert.match(ran.stderr, /w43/, body);
    }
  }
  // W46: top-level bare `do` without binds ending in `if` or `while`.
  for (const [source, expectedStdout, stderrPattern] of [
    ["do Debug.print \"w46\"\nif true then 1 else 2\n", "1\n", /w46/],
    ["let mut n = 0\ndo Debug.print \"w46\"\nwhile n < 3 do\n    n = n + 1\n    Debug.print (str n)\n", "", /w46[\s\S]*1[\s\S]*2[\s\S]*3/],
  ]) {
    writeFileSync(entryMain, source);
    for (const optimization of [0, 3]) {
      const ran = cli(["run", entryDir, `-O${optimization}`]);
      assert.equal(ran.stdout.replace(/\r\n/g, "\n"), expectedStdout, source);
      assert.match(ran.stderr, stderrPattern, source);
    }
  }

  const invalid = join(temporary, "invalid");
  mkdirSync(invalid);
  const main = join(invalid, "Main.tz");
  const builder = join(invalid, "Builder.tc");
  const classes = join(invalid, "Classes.tt");
  writeFileSync(main, "Builder { return 42 }");
  writeFileSync(builder, "def Return :: own 'a -> 'a\nfn Return value = value");
  writeFileSync(classes, "class A<'a> { def f :: 'a -> i64 }\nclass B<'a> { def g :: 'a -> i64 }");
  cli(["check", classes]);
  for (const [path, text, code, original] of [
    [main, "Builder { yield 42 }", "E1018", readFileSync(main, "utf8")],
    [builder, "def Return :: i64 -> i64\nfn Return value = false", "E1003", readFileSync(builder, "utf8")],
    [classes, "class Bad<'a> { def f :: 'b -> 'b }", "E1016", readFileSync(classes, "utf8")],
    [classes, "def helper :: i64\nfn helper = 42", "E1018", readFileSync(classes, "utf8")],
  ]) {
    writeFileSync(path, text);
    const result = cli(["check", main, "--json"], false);
    assert.equal(result.status, 1);
    const error = JSON.parse(result.stderr);
    assert.equal(error.code, code);
    assert.equal(error.path, path);
    assert.ok(error.span.start < Buffer.byteLength(text));
    writeFileSync(path, original);
  }
  for (const path of [main, classes, builder]) {
    const before = readFileSync(path);
    const result = cli(["build", main, "--emit", "llvm", "-o", path, "--json"], false);
    assert.equal(result.status, 1);
    assert.equal(JSON.parse(result.stderr).code, "E2003");
    assert.deepEqual(readFileSync(path), before);
  }
  const old = join(invalid, "Old.tzr");
  writeFileSync(old, "42");
  const result = cli(["check", old, "--json"], false);
  assert.equal(result.status, 1);
  assert.equal(JSON.parse(result.stderr).code, "E2000");
  assert.match(result.stderr, /rename/);

  const depthProject = join(temporary, "depth");
  mkdirSync(depthProject);
  writeFileSync(join(depthProject, "Flow.tc"), readFileSync(join(fixture, "Flow.tc")));
  const depthMain = join(depthProject, "Main.tz");
  const nested = (count) => "Flow { return ".repeat(count) + "42" + " }".repeat(count);
  writeFileSync(depthMain, `export def depth :: i64\nfn depth = ${nested(25)}\ndepth()`);
  for (const optimization of [0, 3]) {
    assert.equal(cli(["run", depthProject, `-O${optimization}`]).stdout.replace(/\r\n/g, "\n"), "42\n");
    const wasm = join(temporary, `depth-${optimization}.wasm`);
    cli(["build", depthProject, "--target", "wasm32", `-O${optimization}`, "-o", wasm]);
    const { instance } = await WebAssembly.instantiate(readFileSync(wasm));
    assert.equal(instance.exports.tz_depth(), 42n);
  }
  for (const count of [26, 32]) {
    writeFileSync(depthMain, nested(count));
    const result = cli(["check", depthProject, "--json"], false);
    assert.equal(result.status, 1);
    assert.equal(JSON.parse(result.stderr).code, "E0002");
    assert.equal(JSON.parse(result.stderr).path, depthMain);
  }

  const budgetProject = join(temporary, "budget");
  mkdirSync(budgetProject);
  const budgetSource = `
def apply :: (i64 -> i64) -> i64 -> i64
fn apply body value = body value
export def budget :: i64 -> i64
fn budget offset = {
    let values = [offset];
    let mut total = 0;
    ${Array.from({ length: 520 }, (_, index) => `total = total + apply (\\value -> value + values[0]) ${index};`).join("\n")}
    total
}
budget 1
`;
  writeFileSync(join(budgetProject, "Main.tz"), budgetSource);
  const expectedBudget = 520n * 521n / 2n;
  for (const optimization of [0, 3]) {
    assert.equal(cli(["run", budgetProject, `-O${optimization}`]).stdout.replace(/\r\n/g, "\n"), `${expectedBudget}\n`);
    const wasm = join(temporary, `budget-${optimization}.wasm`);
    cli(["build", budgetProject, "--target", "wasm32", `-O${optimization}`, "-o", wasm]);
    const { instance } = await WebAssembly.instantiate(readFileSync(wasm));
    assert.equal(instance.exports.tz_budget(1n), expectedBudget);
  }

  // PR03: 300 two-`let!` custom builder chains need >1,024 workers (the specialization budget); standard `Maybe`
  // lowers directly to `match` without workers under PM29, so use a custom `Opt.tc` builder here to exercise
  // the 1,024-worker budget across native and WebAssembly `-O0`/`-O3`.
  const chainsProject = join(temporary, "chains");
  mkdirSync(chainsProject);
  const chainCount = 300;
  writeFileSync(join(chainsProject, "Opt.tc"), `def Return :: own 'a -> Maybe<'a> = \\value -> Maybe.Some value
def Bind :: own Maybe<'a> -> own ('a -> Maybe<'b>) -> Maybe<'b> = \\value next ->
    match value with | Maybe.Some x -> next x | Maybe.None -> Maybe.None
def BindReturn :: own Maybe<'a> -> own ('a -> 'b) -> Maybe<'b> = \\value next ->
    match value with | Maybe.Some x -> Maybe.Some (next x) | Maybe.None -> Maybe.None
def Delay :: own (unit -> Maybe<'a>) -> (unit -> Maybe<'a>) = \\body -> body
def Run :: own (unit -> Maybe<'a>) -> Maybe<'a> = \\body -> body ()
`);
  const chainSource = `def pick :: i64 -> i64 -> Maybe<i64>
fn pick state salt = if (state & 7) == 0 then None else Some (state ^ salt)
${Array.from({ length: chainCount }, (_, index) => `def step${index} :: i64 -> i64 -> i64
fn step${index} state salt = Maybe.or (-1) (Opt { let! a = pick (state + ${index}) salt; let! b = pick a salt; return a + b })`).join("\n")}
export def chains :: i64 -> i64
fn chains state = {
    let mut total = 0;
    ${Array.from({ length: chainCount }, (_, index) => `total = total + step${index} state ${index % 5 + 1};`).join("\n    ")}
    total
}
chains 5
`;
  writeFileSync(join(chainsProject, "Main.tz"), chainSource);
  // 300 chains now complete inside the raised program-wide specialization ceiling; verify their values.
  // The reference follows the source: a missing `pick` result makes the whole chain -1.
  const chainTotal = (state) => {
    const pick = (value, salt) => (value & 7n) === 0n ? null : value ^ salt;
    let total = 0n;
    for (let index = 0; index < chainCount; index++) {
      const salt = BigInt(index % 5 + 1);
      const first = pick(state + BigInt(index), salt);
      const second = first === null ? null : pick(first, salt);
      total += second === null ? -1n : first + second;
    }
    return total;
  };
  for (const optimization of [0, 3]) {
    assert.equal(cli(["run", chainsProject, `-O${optimization}`]).stdout.replace(/\r\n/g, "\n"), `${chainTotal(5n)}\n`);
    const wasm = join(temporary, `chains-${optimization}.wasm`);
    cli(["build", chainsProject, "--target", "wasm32", `-O${optimization}`, "-o", wasm]);
    const { instance } = await WebAssembly.instantiate(readFileSync(wasm));
    for (const state of [0n, 5n, 1000n]) {
      assert.equal(instance.exports.tz_chains(state), chainTotal(state), `chains(${state}) at -O${optimization}`);
    }
  }

  const largeProject = join(temporary, "large");
  mkdirSync(largeProject);
  const benchmark = join(root, "benchmarks/computations");
  for (const name of readdirSync(benchmark).filter((name) => /\.(?:tz|tc)$/.test(name))) {
    writeFileSync(join(largeProject, name), readFileSync(join(benchmark, name)));
  }
  writeFileSync(join(largeProject, "Main.tz"), readFileSync(join(largeProject, "Main.tz"), "utf8") + `
ce_array_for 262144 42 == direct_array_for 262144 42 &&
ce_owned_capture 262144 42 == direct_owned_capture 262144 42
`);
  assert.equal(cli(["run", largeProject, "-O3"]).stdout.replace(/\r\n/g, "\n"), "true\n");
  const largeWasm = join(temporary, "large.wasm");
  cli(["build", largeProject, "--target", "wasm32", "-O3", "-o", largeWasm]);
  const { instance } = await WebAssembly.instantiate(readFileSync(largeWasm));
  for (const name of ["array_for", "owned_capture"]) {
    assert.equal(instance.exports[`tz_ce_${name}`](262144n, 42n), instance.exports[`tz_direct_${name}`](262144n, 42n));
  }

  // B12: mutable locals (`Copy` and non-`Copy` `Vec`, `string`, records, unions), `break` / `continue`,
  // `use` / `use!` `Drop` cleanup, and multi-run isolation inside `std::IO { ... }` on native & WASM (-O0/-O3).
  const b12Project = join(temporary, "b12-io-loops");
  mkdirSync(b12Project);
  const b12Main = join(b12Project, "Main.tz");
  writeFileSync(b12Main, `
record Guard { tag: string }
instance Drop<Guard> {
    fn drop g = Debug.print g.tag
}
def guard :: own string -> Guard = \\tag -> Guard { tag: tag }
def open_guard :: own string -> IO<Guard> = \\tag -> IO { return guard tag }
def (|Stamped|) :: i64 -> i64 = \\v ->
    Debug.print "match"
    v + 10

record State { text: string, items: Vec<i64>, steps: i64 }

union Action =
    | Emit of i64
    | SkipOne
    | Finish

def build_stream :: i64 -> IO<i64>
fn build_stream seed = IO {
    use _outer = guard "drop:outer"
    use! _opened = open_guard "drop:opened"
    let mut state = State { text: "", items: Vec.empty(), steps: 0 }
    let mut cursor = 0
    while cursor < 8 do
        cursor = cursor + 1
        use _iter = guard $"drop:w{cursor}"
        let! next = IO.pure (
            if cursor == 2 then SkipOne
            elif cursor == 6 then Finish
            else Emit (seed + cursor * 10)
        )
        match next with
        | SkipOne -> continue
        | Finish -> break
        | Emit value ->
            let items = Vec.push_owned value state.items
            let updated_text = state.text + str value + ";"
            state = State { text: updated_text, items: items, steps: state.steps + 1 }
    for bonus in [3i64, 4i64, 5i64] do
        use _for_guard = guard $"drop:f{bonus}"
        if bonus == 4 then continue
        let! extra = IO.pure bonus
        Vec.push_mut extra (ref mut state.items)
        let next_steps = state.steps + 1
        state = { state with steps = next_steps }
    let mut sum = state.steps * 1000 + state.text.length
    for idx in 0 .. Vec.len (ref state.items) - 1 do
        sum = sum + state.items[idx]
    return sum
}

let reusable = build_stream 2
let seed_vec = Vec.of_array [10i64, 20i64]
let captured_once = IO {
    let mut local_copy = seed_vec
    let! extra = IO.pure 5i64
    Vec.push_mut extra (ref mut local_copy)
    return local_copy[0] + local_copy[1] + local_copy[2]
}
let! first = reusable
let! second = reusable
let! snap1 = captured_once
let! snap2 = captured_once
let! via_using = IO.Using (\\k -> k 7i64) (\\x -> IO { return x * 3 })
let and_order = IO {
    let! Stamped left = IO {
        Debug.print "first"
        return 1i64
    }
    and! right = IO {
        Debug.print "second"
        return 2i64
    }
    return left + right
}
let! ordered_sum = and_order
do! IO.puts $"{first},{second},{snap1},{snap2},{via_using},{ordered_sum}"
`);
  // Expected for seed = 2:
  // cursor 1 -> Emit 12 ("12;"), cursor 2 -> SkipOne, cursor 3 -> Emit 32 ("12;32;"),
  // cursor 4 -> Emit 42 ("12;32;42;"), cursor 5 -> Emit 52 ("12;32;42;52;"), cursor 6 -> Finish.
  // bonus 3 -> +3, bonus 4 -> continue, bonus 5 -> +5.
  // steps = 6, text = "12;32;42;52;" (len 12), items sum = 12+32+42+52+3+5 = 146 -> 6000 + 12 + 146 = 6158.
  for (const optimization of [0, 3]) {
    const ran = cli(["run", b12Project, `-O${optimization}`]);
    assert.equal(ran.stdout.replace(/\r\n/g, "\n"), "6158,6158,35,35,21,13\n");
    const drops = ran.stderr.trim().split(/\r?\n/);
    // `reusable` runs twice; then `and_order` runs both IO actions ("first", "second") before active pattern ("match")!
    const expectedOneRun = [
      "drop:w1", "drop:w2", "drop:w3", "drop:w4", "drop:w5", "drop:w6",
      "drop:f3", "drop:f4", "drop:f5", "drop:opened", "drop:outer",
    ];
    assert.deepEqual(drops, [...expectedOneRun, ...expectedOneRun, "first", "second", "match"], `B12 Drop and and! order at -O${optimization}`);
  }

  // Also verify B12 on WASM (-O0 and -O3) and native tracked_alloc (`live == 0`) via export.
  const b12WasmDir = join(temporary, "b12-wasm");
  mkdirSync(b12WasmDir);
  writeFileSync(join(b12WasmDir, "Main.tz"), `
def run_io :: own IO<i64> -> i64
fn run_io act =
    let! v = act
    v

export def b12_entry :: i64 -> i64
fn b12_entry seed =
    let act = IO {
        let mut acc: Vec<i64> = Vec.empty()
        let mut i = 0
        while i < 6 do
            i = i + 1
            if i == 2 then continue
            if i == 5 then break
            let! item = IO.pure (seed + i * 10)
            acc = Vec.push_owned item acc
        for extra in [1i64, 2i64] do
            let! v = IO.pure extra
            Vec.push_mut v (ref mut acc)
        let mut total = 0
        for k in 0 .. Vec.len (ref acc) - 1 do
            total = total + acc[k]
        return total
    }
    run_io act * 1000 + run_io act
`);
  // Wait: `run_io` with `let! v = act; v` has return type `i64` (no builder produces `i64`!), so `run_io` IS a direct-context function!
  // For seed = 3: i=1 (13), i=2 (skip), i=3 (33), i=4 (43), i=5 (break), extra=1,2 -> sum = 13+33+43+1+2 = 92 -> 92092!
  const b12Ir = join(temporary, "b12-wasm-native.ll");
  const b12Header = join(temporary, "b12-wasm-native.h");
  cli(["build", b12WasmDir, "--emit", "header", "-o", b12Header]);
  cli(["build", b12WasmDir, "--emit", "llvm", "-o", b12Ir]);
  let b12TrackedIr = readFileSync(b12Ir, "utf8")
    .replaceAll("@malloc", "@tracked_alloc").replaceAll("@calloc", "@tracked_calloc")
    .replaceAll("@free", "@tracked_free")
    .replaceAll("@realloc", "@tracked_realloc");
  if (sanitizer.length) b12TrackedIr = b12TrackedIr.replace(/ nounwind(?=[^{}\n]* \{)/g, " nounwind sanitize_address");
  writeFileSync(b12Ir, b12TrackedIr);
  const b12Host = join(temporary, "b12-host.c");
  writeFileSync(b12Host, `
#undef NDEBUG
#include <assert.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "b12-wasm-native.h"
static uint64_t live;
void *tracked_alloc(uint64_t size) {
    uint64_t *p = malloc((size_t)size + 16);
    assert(p);
    p[0] = size;
    p[1] = UINT64_C(0x51a110ca7e);
    live += size;
    return p + 2;
}
void *tracked_calloc(uint64_t count, uint64_t size) { uint64_t total = count * size; void *p = tracked_alloc(total); if (p) memset(p, 0, (size_t)total); return p; }
void tracked_free(void *v) {
    if (!v) return;
    uint64_t *p = (uint64_t *)v - 2;
    assert(p[1] == UINT64_C(0x51a110ca7e));
    p[1] = 0;
    assert(live >= p[0]);
    live -= p[0];
    free(p);
}
void *tracked_realloc(void *v, uint64_t size) {
    if (!v) return size ? tracked_alloc(size) : NULL;
    if (!size) { tracked_free(v); return NULL; }
    uint64_t *p = (uint64_t *)v - 2;
    assert(p[1] == UINT64_C(0x51a110ca7e));
    uint64_t old = p[0];
    p = realloc(p, (size_t)size + 16);
    assert(p);
    p[0] = size;
    live = live - old + size;
    return p + 2;
}
int main(void) {
    assert(tz_b12_entry(INT64_C(3)) == INT64_C(92092));
    assert(live == 0);
    return 0;
}
`);
  for (const optimization of [0, 3]) {
    const b12Bin = join(temporary, `b12-native-${optimization}${process.platform === "win32" ? ".exe" : ""}`);
    execute(clang, ["-std=c11", `-O${optimization}`, "-Wno-override-module", `-I${temporary}`, ...sanitizer,
      b12Host, b12Ir, ...(process.platform === "win32" ? [] : ["-lm"]), "-o", b12Bin]);
    execute(b12Bin, []);

    const b12Wasm = join(temporary, `b12-${optimization}.wasm`);
    cli(["build", b12WasmDir, "--target", "wasm32", `-O${optimization}`, "-o", b12Wasm]);
    const b12Mod = await WebAssembly.compile(readFileSync(b12Wasm));
    assert.deepEqual(WebAssembly.Module.imports(b12Mod), []);
    const b12Inst = await WebAssembly.instantiate(b12Mod);
    assert.equal(b12Inst.exports.tz_b12_entry(3n), 92092n, `B12 WASM -O${optimization}`);
  }

  // Negative check via CLI: moving an outer non-Capture resource inside `IO { ... }` and running twice is rejected.
  const b12NegDir = join(temporary, "b12-neg");
  mkdirSync(b12NegDir);
  writeFileSync(join(b12NegDir, "Main.tz"), `
record Ticket { id: i64 }
instance Drop<Ticket> { fn drop _t = () }
let outer_ticket = Ticket { id: 1 }
let act = IO {
    let moved = outer_ticket
    return moved.id
}
let! a = act
let! b = act
do! IO.puts (a + b)
`);
  const b12Neg = cli(["check", b12NegDir, "--json"], false);
  assert.equal(b12Neg.status, 1);
  assert.equal(JSON.parse(b12Neg.stderr.split(/\r?\n/)[0]).code, "E1005");

  // PR66: an `IO` function that ends in `return!` of itself runs as a loop at every optimization level, so 1e6
  // rounds fit in any stack (a WebAssembly module has 1 MiB by default), and a round makes no `IO` value.
  // The arguments of a call that runs at once are evaluated from left to right before the body.
  const ioRounds = String.raw`
def trace :: string -> i64 -> i64
fn trace tag value =
    Debug.print $"{tag}{value}"
    value
def pair :: i64 -> i64 -> IO<i64> = \a b -> IO { return a * 10 + b }
def rec collect :: own i64 -> own Vec<i64> -> IO<i64> = \i acc -> IO {
    if i == 0 then return (Vec.len (ref acc) + acc[0])
    else return! collect (i - 1) (Vec.push_owned i acc)
}
def rec sum_down :: i64 -> i64 -> IO<i64> = \i total -> IO {
    if i == 0 then return total else return! sum_down (i - 1) (total + i)
}
export def collect_io :: i64 -> i64
fn collect_io n =
    let! total = collect n (Vec.empty())
    total
export def sum_io :: i64 -> i64
fn sum_io n =
    let! total = sum_down n 0
    total
// The body takes the captured vector, which has room for the item that it adds.
def adds :: i64 -> IO<i64>
fn adds n =
    let items = Vec.push_owned n (Vec.with_cap 4)
    IO {
        let all = Vec.push_owned 5 items
        return Vec.len (ref all) * 100 + all[0] * 10 + all[1]
    }
export def run_once :: i64 -> i64
fn run_once n =
    let action = adds n
    let! value = action
    value
export def run_twice :: i64 -> i64
fn run_twice n =
    let action = adds n
    let! one = action
    let! two = action
    one * 1000 + two
`;
  const ioRun = join(temporary, "io-rounds-run");
  mkdirSync(ioRun);
  writeFileSync(join(ioRun, "Main.tz"), `${ioRounds}
let! ordered = pair (trace "first" 1) (trace "second" 2)
do! IO.puts $"{ordered} {collect_io 1000000} {sum_io 1000000}"
`);
  const ioLibrary = join(temporary, "io-rounds");
  mkdirSync(ioLibrary);
  writeFileSync(join(ioLibrary, "Main.tz"), ioRounds);
  for (const optimization of [0, 3]) {
    const ran = cli(["run", ioRun, `-O${optimization}`]);
    // 1e6 items after the first one, 1000000, and the sum 1 + ... + 1e6.
    assert.equal(ran.stdout.replace(/\r\n/g, "\n"), "12 2000000 500000500000\n", `PR66 -O${optimization}`);
    assert.equal(ran.stderr.replace(/\r\n/g, "\n"), "first1\nsecond2\n", `PR66 argument order -O${optimization}`);
    const ioWasm = join(temporary, `io-rounds-${optimization}.wasm`);
    cli(["build", ioLibrary, "--target", "wasm32", "--allocator", "counting", `-O${optimization}`, "-o", ioWasm]);
    const ioModule = new WebAssembly.Module(readFileSync(ioWasm));
    assert.deepEqual(WebAssembly.Module.imports(ioModule), []);
    const api = new WebAssembly.Instance(ioModule).exports;
    const stats = api.tsuzuri_alloc(32n);
    const read = () => {
      api.tsuzuri_alloc_stats(stats);
      const [allocations, , live] = new BigUint64Array(api.memory.buffer, stats, 4);
      return { allocations, live };
    };
    const before = read();
    assert.equal(api.tz_sum_io(1000000n), 500000500000n, `PR66 WASM -O${optimization}`);
    assert.equal(read().allocations, before.allocations, `PR66 a round allocates nothing at -O${optimization}`);
    assert.equal(api.tz_collect_io(1000000n), 2000000n, `PR66 WASM -O${optimization}`);
    assert.equal(read().live, before.live, `PR66 live bytes at -O${optimization}`);
    // PR65: the last run of an action moves what it captured, so an action that runs once allocates its environment and
    // its vector and copies neither; the first of two runs works on copies of both. Two items, 7 and 5: 2 * 100 + 75.
    for (const [name, value, allocations] of [["run_once", 275n, 2n], ["run_twice", 275275n, 4n]]) {
      const start = read();
      assert.equal(api[`tz_${name}`](7n), value, `PR65 ${name} WASM -O${optimization}`);
      const end = read();
      assert.equal(end.allocations - start.allocations, allocations, `PR65 ${name} allocations at -O${optimization}`);
      assert.equal(end.live, start.live, `PR65 ${name} live bytes at -O${optimization}`);
    }
  }
  console.log("Computations: 1e6 rounds of `return!` run in constant stack on native and WASM at -O0 and -O3");

  // PR66: a value with a destructor that an `IO` function makes is dropped when the block that made it ends, after the
  // rounds that `return!` starts, also where the block does not name it: a last call that became a jump would drop it
  // before them. The bodies hold nothing else that a program can see dropped, so only that value keeps the calls.
  const ioGuards = join(temporary, "io-guards");
  mkdirSync(ioGuards);
  writeFileSync(join(ioGuards, "Main.tz"), String.raw`
record Guard { id: i64 }
instance Drop<Guard> { fn drop g = Debug.print $"drop{g.id}" }
def guard :: i64 -> IO<Guard> = \id -> IO { return Guard { id: id } }
def pair :: i64 -> IO<(i64 * Guard)> = \id -> IO { return (id, Guard { id: id }) }
def rec by_use :: i64 -> IO<unit> = \n -> IO {
    use! _guard = guard n
    Debug.print $"use{n}"
    if n > 0 then return! by_use (n - 1)
}
def rec by_let :: i64 -> IO<unit> = \n -> IO {
    let! _pair = pair n
    Debug.print $"let{n}"
    if n > 0 then return! by_let (n - 1)
}
def rec by_match :: i64 -> IO<unit> = \n -> IO {
    match! guard n with
    | _ ->
        Debug.print $"match{n}"
        if n > 0 then return! by_match (n - 1)
}
def main :: unit -> i32 = \() ->
    do! by_use 2
    do! by_let 2
    do! by_match 2
    0
`);
  const guardOrder = ["use", "let", "match"].flatMap((name) => [`${name}2`, `${name}1`, `${name}0`, "drop0", "drop1", "drop2"]);
  for (const optimization of [0, 3]) {
    const ran = cli(["run", ioGuards, `-O${optimization}`]);
    assert.deepEqual(ran.stderr.trim().split(/\r?\n/), guardOrder, `PR66 drop order -O${optimization}`);
    const guardWasm = join(temporary, `io-guards-${optimization}.wasm`);
    cli(["build", ioGuards, "--target", "wasm32", "--debug-output", `-O${optimization}`, "-o", guardWasm]);
    const printed = [];
    let instance;
    instance = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(guardWasm)), { tsuzuri_debug: { write(pointer, length) {
      printed.push(Buffer.from(new Uint8Array(instance.exports.memory.buffer, pointer, Number(length))).toString("utf8"));
    } } });
    assert.equal(instance.exports.tsuzuri_main(), 0);
    assert.deepEqual(printed, guardOrder, `PR66 drop order in WASM -O${optimization}`);
  }

  // PR03: a return slot must not turn the tail calls of a union-returning recursion into frames. At -O2 and
  // -O3 LLVM compiles them to jumps, so 1e8 levels fit in the stack; -O0 and -O1 do not, and a sanitizer keeps
  // its frames, so this runs only for the optimized native build. The recursion runs through a mutual call, a
  // continuation, a local that holds the call, and a closure that is passed to functions that are in no cycle
  // by themselves.
  if (process.platform !== "win32" && sanitizer.length === 0) {
    const tailProject = join(temporary, "tail");
    mkdirSync(tailProject);
    writeFileSync(join(tailProject, "Main.tz"), String.raw`
def rec even_m :: i64 -> Maybe<i64> = \n -> if n == 0 then Some 1 else odd_m (n - 1)
and odd_m :: i64 -> Maybe<i64> = \n -> if n == 0 then None else even_m (n - 1)
export def parity_deep :: i64 -> i64
fn parity_deep n = Maybe.or 0 (even_m n)
def rec count_down :: i64 -> Maybe<i64>
fn rec count_down n =
    if n == 0 then Some 7
    else Maybe.bind (\m -> count_down m) (Some (n - 1))
export def bind_deep :: i64 -> i64
fn bind_deep n = Maybe.or 0 (count_down n)
def rec even_l :: i64 -> Maybe<i64> = \n -> if n == 0 then Some 1 else { let r = odd_l (n - 1); r }
and odd_l :: i64 -> Maybe<i64> = \n -> if n == 0 then None else { let r = even_l (n - 1); r }
export def parity_local_deep :: i64 -> i64
fn parity_local_deep n = Maybe.or 0 (even_l n)
def guard :: i64 -> (i64 -> Maybe<i64>) -> Maybe<i64>
fn guard n k = if n < 0 then None else Maybe.bind k (Some (n - 1))
def rec descend :: i64 -> Maybe<i64>
fn rec descend n =
    if n == 0 then Some 7
    else guard n (\m -> descend m)
export def guard_deep :: i64 -> i64
fn guard_deep n = Maybe.or 0 (descend n)
def rec self_local :: i64 -> Maybe<i64>
fn rec self_local n =
    if n == 0 then Some 7
    else { let r = self_local (n - 1); r }
export def self_local_deep :: i64 -> i64
fn self_local_deep n = Maybe.or 0 (self_local n)
`);
    // The value of each export at depth 1e8: an even depth ends in `Some 1`, the others in `Some 7`.
    const tailCases = [["parity_deep", 1], ["bind_deep", 7], ["parity_local_deep", 1], ["guard_deep", 7], ["self_local_deep", 7]];
    const tailIr = join(temporary, "tail.ll");
    cli(["build", tailProject, "--emit", "llvm", "-o", tailIr]);
    cli(["build", tailProject, "--emit", "header", "-o", join(temporary, "tail.h")]);
    const tailHost = join(temporary, "tail-host.c");
    writeFileSync(tailHost, `
#include <stdint.h>
#include <stdio.h>
#include "tail.h"
int main(void) {
    printf("${tailCases.map(() => "%lld").join(" ")}\\n", ${tailCases.map(([name]) => `(long long)tz_${name}(100000000)`).join(", ")});
    return 0;
}
`);
    for (const optimization of [2, 3]) {
      const tailNative = join(temporary, `tail-${optimization}`);
      execute(clang, ["-std=c11", `-O${optimization}`, "-Wno-override-module", `-I${temporary}`, tailHost, tailIr, "-lm", "-o", tailNative]);
      const result = execute(tailNative, [], false);
      assert.equal(result.stdout, `${tailCases.map(([, value]) => value).join(" ")}\n`, `tail calls stay jumps at -O${optimization} (status ${result.status}, signal ${result.signal})`);
    }
    console.log("Computations: 1e8-level union tail recursion runs in constant stack at -O2 and -O3");
  }
  {
    const gd81Dir = join(temporary, "gd81");
    mkdirSync(gd81Dir);
    writeFileSync(join(gd81Dir, "Main.tz"), `
def braces :: i64 -> i64 = \\p -> {
    if p > 0 {
        do! IO.puts "positive"
    } else {
        do! IO.puts "not positive"
    }
    5
}
def indented :: i64 -> i64 = \\p ->
    if p > 0 {
        do! IO.puts "positive"
    } else {
        do! IO.puts "not positive"
    }
    5
do! IO.puts ("braces " + str (braces 1))
do! IO.puts ("indented " + str (indented 1))
0
`);
    for (const opt of ["-O0", "-O3"]) {
      const res = cli(["run", opt, gd81Dir]);
      assert.equal(res.stdout, "positive\nbraces 5\npositive\nindented 5\n0\n", `gd81 ${opt}`);
      assert.equal(res.stderr, "", `gd81 stderr ${opt}`);
    }
    const gd81KeepDir = join(temporary, "gd81-keep");
    mkdirSync(gd81KeepDir);
    writeFileSync(join(gd81KeepDir, "Main.tz"), `
def make :: i64 -> [i64] = \\n -> new [i64](n, \\i -> i)
def keep :: Maybe<i64> -> i64 = \\m -> {
    1 + 2;
    make 3;
    IO.puts "not run";
    IO { do! IO.puts "not run"; };
    let _ = if true { do! IO.puts "not run"; } else { do! IO.puts "not run"; };
    if true { Debug.print "maybe"; let! x = m; Debug.print x; return x } else { return 0 };
    5
}
Debug.print (keep (Maybe.Some 7))
`);
    for (const opt of ["-O0", "-O3"]) {
      const res = cli(["run", opt, gd81KeepDir]);
      assert.equal(res.stdout, "", `gd81 keep stdout ${opt}`);
      assert.equal(res.stderr, "maybe\n7\n5\n", `gd81 keep stderr ${opt}`);
    }
    console.log("Computations: GD81 discarded brace-block IO binds passed at -O0 and -O3");
  }

  // GD94: spaced `!` after `return`/`yield`/`do`/`match` is unary logical negation while
  // `match ! value with` remains `match!` for pre-GD94 formatted sources.
  const gd94Dir = join(temporary, "gd94");
  mkdirSync(gd94Dir);
  writeFileSync(join(gd94Dir, "Identity.tc"), readFileSync(join(fixture, "Identity.tc"), "utf8"));
  writeFileSync(join(gd94Dir, "Main.tz"), String.raw`
record Guard { id: i64 }
instance Drop<Guard> { fn drop g = Debug.print $"drop{g.id}" }

def is_odd :: i64 -> bool = \n ->
    let even = n % 2 == 0
    return !even
def pick :: bool -> i64 = \ok ->
    match !ok with
    | true -> 1
    | false -> 2
def flip :: bool -> Maybe<bool> = \ok -> Maybe {
    let! _ = Some 1
    return !ok
}
def spaced :: bool -> bool = \flag -> Identity {
    let! seen = flag
    return !seen
}
def grouped :: bool -> bool = \flag -> Identity {
    let! seen = flag
    return (!seen)
}
def held :: unit -> Maybe<i64> = \() -> Maybe {
    use ! guard = Some (Guard { id: 7 })
    return guard.id
}
def bound :: Maybe<i64> -> Maybe<i64> -> Maybe<i64> = \a b -> Maybe {
    let ! x = a
    and ! y = b
    return x + y
}
def chosen :: Maybe<bool> -> Maybe<i64> = \m -> Maybe {
    match ! m with
    | true -> return 1
    | false -> return 2
}
def glued :: Maybe<bool> -> Maybe<i64> = \m ->
    let! seen = m
    do! Some ()
    match! Some (!seen) with
    | true -> return! Some 1
    | false -> return 2
def early :: bool -> bool = \flag ->
    if flag then
        return ! flag
    let r = match ! flag with
    | true -> 1
    | false -> 2
    r == 1

def main :: unit -> i32 = \() ->
    Debug.print (is_odd 3)
    Debug.print (pick true)
    Debug.print (flip true)
    Debug.print (spaced true)
    Debug.print (grouped true)
    Debug.print (held ())
    Debug.print (bound (Some 3) (Some 4))
    Debug.print (chosen (Some true))
    Debug.print (glued (Some true))
    Debug.print (early true)
    Debug.print (early false)
    0
`);
  const gd94Expected = [
    "true", "2", "Some false", "false", "false",
    "drop7", "Some 7", "Some 7", "Some 1", "Some 2", "false", "true",
  ];
  for (const optimization of [0, 3]) {
    const ran = cli(["run", gd94Dir, `-O${optimization}`]);
    assert.deepEqual(ran.stderr.trim().split(/\r?\n/), gd94Expected, `GD94 native -O${optimization}`);
    const gd94Wasm = join(temporary, `gd94-${optimization}.wasm`);
    cli(["build", gd94Dir, "--target", "wasm32", "--debug-output", `-O${optimization}`, "-o", gd94Wasm]);
    const printed = [];
    let instance;
    instance = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(gd94Wasm)), { tsuzuri_debug: { write(pointer, length) {
      printed.push(Buffer.from(new Uint8Array(instance.exports.memory.buffer, pointer, Number(length))).toString("utf8"));
    } } });
    assert.equal(instance.exports.tsuzuri_main(), 0);
    assert.deepEqual(printed, gd94Expected, `GD94 WASM -O${optimization}`);
  }
  const gd94Fmt = join(temporary, "gd94-fmt.tz");
  writeFileSync(gd94Fmt, [
    "def is_odd :: i64 -> bool = \\n ->",
    "    let even = n % 2 == 0",
    "    return !even",
    "",
    "def pick :: bool -> i64 = \\ok ->",
    "    match !ok with",
    "    | true -> 1",
    "    | false -> 2",
    "",
    "def flip :: bool -> Maybe<bool> = \\ok ->",
    "    Maybe {",
    "        let! _ = Some 1",
    "        return !ok",
    "    }",
    "",
    "def chosen :: Maybe<bool> -> Maybe<i64> = \\m ->",
    "    Maybe {",
    "        match! m with",
    "        | true -> return 1",
    "        | false -> return 2",
    "    }",
    "",
  ].join("\n"));
  cli(["fmt", "--check", gd94Fmt]);
  console.log("Computations: GD94 spaced bang passed at -O0 and -O3");
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
