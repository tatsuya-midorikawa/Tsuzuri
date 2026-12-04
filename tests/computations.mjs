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
    assert.match(sourceIr, new RegExp(`@tz\\.fn\\.Flow\\.${method}(?:[.(])`));
  }
  let trackedIr = sourceIr.replaceAll("@malloc", "@tracked_alloc").replaceAll("@free", "@tracked_free").replaceAll("@realloc", "@tracked_realloc");
  if (sanitizer.length) trackedIr = trackedIr.replace(/ nounwind(?=[^{}\n]* \{)/g, " nounwind sanitize_address");
  writeFileSync(ir, trackedIr);
  const host = join(temporary, "host.c");
  writeFileSync(host, `
#undef NDEBUG
#include <assert.h>
#include <math.h>
#include <stdint.h>
#include <stdlib.h>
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
    const native = join(temporary, `native-${optimization}`);
    execute(clang, ["-std=c11", `-O${optimization}`, "-Wno-override-module", "-DTRACKING", ...sanitizer,
      host, ir, "-lm", "-o", native]);
    execute(native, []);
    for (const [index, name] of traps.entries()) {
      assert.notEqual(execute(native, [String(index)], false).status, 0, `native ${name}`);
    }

    const object = join(temporary, `computations-${optimization}.o`);
    const linked = join(temporary, `object-host-${optimization}`);
    cli(["build", fixture, "--emit", "object", `-O${optimization}`, "-o", object]);
    execute(clang, ["-std=c11", ...sanitizer, host, object, "-lm", "-o", linked]);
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
    assert.equal(cli(["run", "examples/computations", `-O${optimization}`]).stdout, "42\n");
    console.log(`Computations -O${optimization}: ${cases.length} native/WASM results, ${traps.length} traps, deterministic output, owned memory reclaimed`);
  }

  // W31: top-level control statements before the first `let!` / `do!` in direct-style entry code.
  const entryDir = join(temporary, "entry-before-bind");
  mkdirSync(entryDir);
  const entryMain = join(entryDir, "Main.tz");
  const entryChecks = [
    ["let mut n = 0\nwhile n < 3 do\n    n = n + 1\ndo! IO.writeln $\"n={n}\"\nn\n", "n=3\n3\n"],
    ["for k in [1, 2] do\n    do! IO.writeln $\"k={k}\"\ndo! IO.writeln \"done\"\n0\n", "k=1\nk=2\ndone\n0\n"],
    ["let mut n = 0\nif n == 0 then\n    n = 4\ndo! IO.writeln $\"n={n}\"\nn\n", "n=4\n4\n"],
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
    ["do Debug.print \"w38\"\nIO.writeln \"y\"\n", "y\n"],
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
    ["let f = \\() ->\n    let n = 5\n    do Debug.print \"w43\"\n    n\ndo! IO.writeln (to_string (f ()))\n0", "5\n"],
    ["let f = \\(c: Maybe<i64>) ->\n    do Debug.print \"w43\"\n    match c with\n    | Some v ->\n        do Debug.print \"some\"\n        v\n    | None -> 0\ndo! IO.writeln (to_string (f (Maybe.Some 3)))\n0", "3\n"],
    ["let c = true\nlet v =\n    if c then\n        do Debug.print \"w43\"\n        1\n    else\n        0\ndo! IO.writeln (to_string v)\n0", "1\n"],
    ["let f = \\(c: bool) ->\n    do Debug.print \"w43\"\n    match c with\n    | true ->\n        do! IO.writeln \"t\"\n        1\n    | false -> 0\ndo! IO.writeln (to_string (f true))\n0", "t\n1\n"],
    // W46: bare `do` without binds ending in `if` or `while` runs directly.
    ["let f = \\c ->\n    do Debug.print \"w43\"\n    if c then 1 else 2\ndo! IO.writeln (to_string (f true) + \",\" + to_string (f false))\n0", "1,2\n"],
    ["let f = \\() ->\n    let mut n = 0\n    do Debug.print \"w43\"\n    while n < 3 do\n        n = n + 1\n        Debug.print (to_string n)\nf ()\ndo! IO.writeln \"ok\"\n0", "ok\n"],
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
    ["let mut n = 0\ndo Debug.print \"w46\"\nwhile n < 3 do\n    n = n + 1\n    Debug.print (to_string n)\n", "", /w46[\s\S]*1[\s\S]*2[\s\S]*3/],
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
    assert.equal(cli(["run", depthProject, `-O${optimization}`]).stdout, "42\n");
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
    assert.equal(cli(["run", budgetProject, `-O${optimization}`]).stdout, `${expectedBudget}\n`);
    const wasm = join(temporary, `budget-${optimization}.wasm`);
    cli(["build", budgetProject, "--target", "wasm32", `-O${optimization}`, "-o", wasm]);
    const { instance } = await WebAssembly.instantiate(readFileSync(wasm));
    assert.equal(instance.exports.tz_budget(1n), expectedBudget);
  }

  // PR03: 300 two-`let!` Maybe chains need about 2,400 workers, more than the budget of 1,024. The chains of the
  // first functions are specialized completely and the rest keep the generic path; every result stays the same.
  const chainsProject = join(temporary, "chains");
  mkdirSync(chainsProject);
  const chainCount = 300;
  const chainSource = `def pick :: i64 -> i64 -> Maybe<i64>
fn pick state salt = if (state & 7) == 0 then None else Some (state ^ salt)
${Array.from({ length: chainCount }, (_, index) => `def step${index} :: i64 -> i64 -> i64
fn step${index} state salt = Maybe.default_value (-1) (Maybe { let! a = pick (state + ${index}) salt; let! b = pick a salt; return a + b })`).join("\n")}
export def chains :: i64 -> i64
fn chains state = {
    let mut total = 0;
    ${Array.from({ length: chainCount }, (_, index) => `total = total + step${index} state ${index % 5 + 1};`).join("\n    ")}
    total
}
chains 5
`;
  writeFileSync(join(chainsProject, "Main.tz"), chainSource);
  const chainsIr = join(temporary, "chains.ll");
  // The workers are counted in the `-O0` text: `-O1` and above keep one definition of the workers that are equal
  // (PB15), and the budget is spent before that.
  cli(["build", chainsProject, "--emit", "llvm", "-O0", "-o", chainsIr]);
  assert.equal(readFileSync(chainsIr, "utf8").match(/^define internal .*@tz\.specialized\./gm).length, 1024, "the chains use the whole worker budget");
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
    assert.equal(cli(["run", chainsProject, `-O${optimization}`]).stdout, `${chainTotal(5n)}\n`);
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
  assert.equal(cli(["run", largeProject, "-O3"]).stdout, "true\n");
  const largeWasm = join(temporary, "large.wasm");
  cli(["build", largeProject, "--target", "wasm32", "-O3", "-o", largeWasm]);
  const { instance } = await WebAssembly.instantiate(readFileSync(largeWasm));
  for (const name of ["array_for", "owned_capture"]) {
    assert.equal(instance.exports[`tz_ce_${name}`](262144n, 42n), instance.exports[`tz_direct_${name}`](262144n, 42n));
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
fn parity_deep n = Maybe.default_value 0 (even_m n)
def rec count_down :: i64 -> Maybe<i64>
fn rec count_down n =
    if n == 0 then Some 7
    else Maybe.bind (\m -> count_down m) (Some (n - 1))
export def bind_deep :: i64 -> i64
fn bind_deep n = Maybe.default_value 0 (count_down n)
def rec even_l :: i64 -> Maybe<i64> = \n -> if n == 0 then Some 1 else { let r = odd_l (n - 1); r }
and odd_l :: i64 -> Maybe<i64> = \n -> if n == 0 then None else { let r = even_l (n - 1); r }
export def parity_local_deep :: i64 -> i64
fn parity_local_deep n = Maybe.default_value 0 (even_l n)
def guard :: i64 -> (i64 -> Maybe<i64>) -> Maybe<i64>
fn guard n k = if n < 0 then None else Maybe.bind k (Some (n - 1))
def rec descend :: i64 -> Maybe<i64>
fn rec descend n =
    if n == 0 then Some 7
    else guard n (\m -> descend m)
export def guard_deep :: i64 -> i64
fn guard_deep n = Maybe.default_value 0 (descend n)
def rec self_local :: i64 -> Maybe<i64>
fn rec self_local n =
    if n == 0 then Some 7
    else { let r = self_local (n - 1); r }
export def self_local_deep :: i64 -> i64
fn self_local_deep n = Maybe.default_value 0 (self_local n)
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
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
