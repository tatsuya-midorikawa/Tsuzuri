import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, "target/debug/tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";
const sanitize = process.env.TSUZURI_ASAN === "1";
const scratch = join(root, "target", "display-parse");
mkdirSync(scratch, { recursive: true });
const temporary = mkdtempSync(join(scratch, "run-"));
function execute(program, args, input) {
  const result = spawnSync(program, args, {
    cwd: root, input, encoding: "utf8", timeout: 300_000, maxBuffer: 64 * 1024 * 1024,
    env: { ...process.env, TSUZURI_CACHE_DIR: join(temporary, "cache") },
  });
  if (result.error) throw result.error;
  assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result.stdout;
}
const cli = (args) => execute(compiler, args);
const mask = (bits) => (1n << BigInt(bits)) - 1n;
const decimalFormats = [[32, 7, 23, 101], [64, 16, 53, 398], [128, 34, 113, 6176]];
function canonical(raw, kind) {
  if (kind < 4 || kind >= 16) return raw;
  const [width, precision, fraction, bias] = decimalFormats[kind - 4];
  const sign = raw >> BigInt(width - 1) ? "-" : "";
  raw &= mask(width - 1);
  const combination = Number(raw >> BigInt(width - 6));
  if (combination >= 30) return combination === 30 ? `${sign}inf` : "nan";
  let coefficient, exponent;
  if (width !== 128 && raw >> BigInt(width - 3) === 3n) {
    exponent = Number(raw >> BigInt(fraction - 2) & mask(width - fraction - 1)) - bias;
    coefficient = (raw & mask(fraction - 2)) | 1n << BigInt(fraction);
  } else {
    exponent = Number(raw >> BigInt(fraction)) - bias;
    coefficient = raw & mask(fraction);
  }
  if (coefficient >= 10n ** BigInt(precision) || (width === 128 && raw >> 125n === 3n)) coefficient = 0n;
  if (coefficient === 0n) return `${sign}0`;
  while (coefficient % 10n === 0n) { coefficient /= 10n; ++exponent; }
  return `${sign}${coefficient}e${exponent}`;
}
function checkParse(kind, text, expected, ok, raw) {
  assert.equal(ok, expected === null ? 0 : 1, `parse ${kind} ${JSON.stringify(text).slice(0, 120)}`);
  if (ok) assert.equal(canonical(raw, kind), canonical(BigInt(`0x${expected}`), kind),
    `parse ${kind} ${JSON.stringify(text).slice(0, 120)}`);
}

try {
  const reference = JSON.parse(execute("python3", ["tests/display_parse_reference.py"]));
  for (const [widthIndex, bits] of [8, 16, 32, 64, 128].entries()) {
    for (const signed of [false, true]) {
      const kind = (signed ? 16 : 24) + widthIndex;
      const minimum = signed ? -(1n << BigInt(bits - 1)) : 0n;
      const maximum = (1n << BigInt(bits - Number(signed))) - 1n;
      const addDecimal = (text) => {
        const valid = /^[+-]?[0-9](?:_?[0-9])*$/.test(text) && (signed || !text.startsWith("-"));
        const value = valid ? BigInt(text.replaceAll("_", "")) : null;
        const expected = value !== null && value >= minimum && value <= maximum
          ? BigInt.asUintN(bits, value).toString(16) : null;
        reference.parses.push([kind, text, expected]);
      };
      for (let position = 0; position < 8; ++position) {
        for (let byte = 0; byte < 256; ++byte) {
          const text = "12345678";
          addDecimal(text.slice(0, position) + String.fromCharCode(byte) + text.slice(position + 1));
        }
      }
      for (const value of [minimum, minimum - 1n, maximum, maximum + 1n, 0n, 7n]) {
        const negative = value < 0n;
        const digits = (negative ? -value : value).toString();
        for (const length of [7, 8, 9, 15, 16, 17, 19, 20, 38, 39, 40, 4095]) {
          const text = digits.padStart(length, "0");
          addDecimal((negative ? "-" : "") + text);
          if (length < 4095) addDecimal((negative ? "-" : "+") + `${text.slice(0, 8)}_${text.slice(8)}`);
        }
      }
    }
  }
  const f64Bits = (x) => {
    const view = new DataView(new ArrayBuffer(8));
    view.setFloat64(0, x, true);
    return view.getBigUint64(0, true);
  };
  const f32Bits = (x) => {
    const view = new DataView(new ArrayBuffer(4));
    view.setFloat32(0, x, true);
    return BigInt(view.getUint32(0, true));
  };
  // PM25: differential boundary + ties matrix comparing tsuzuri_soft_format_fixed,
  // tsuzuri_soft_format_exponent, and tsuzuri_soft_format_fixed_small against tsuzuri_soft_format_spec.
  const specCases = [];
  const addSpec = (kind, raw, style, plus, precision) => {
    const checkSmall = style === 1 && kind <= 2 && precision <= 22 ? 1 : 0;
    specCases.push([kind, raw & mask(64), raw >> 64n, style, plus, precision, checkSmall]);
  };
  const f16Bounds = [
    0x0000n, 0x8000n, 0x0001n, 0x8001n, 0x03ffn, 0x83ffn, 0x0400n, 0x8400n,
    0x7bffn, 0xfbffn, 0x7c00n, 0xfc00n, 0x7e00n, 0xfe00n, 0x7c01n, 0xfdffn,
    0x2e66n, 0x3800n, 0x3c00n, 0x3e00n, 0x4100n, 0x4300n, 0x3000n, 0x3600n,
  ];
  const f32Bounds = [
    0x00000000n, 0x80000000n, 0x00000001n, 0x80000001n, 0x007fffffn, 0x807fffffn,
    0x00800000n, 0x80800000n, 0x7f7fffffn, 0xff7fffffn, 0x7f800000n, 0xff800000n,
    0x7fc00000n, 0xffc00000n, 0x7f800001n, 0xffd55555n,
    f32Bits(0.1), f32Bits(1e-7), f32Bits(1e21), f32Bits(1e22), f32Bits(-1e-30),
    f32Bits(0.5), f32Bits(1.5), f32Bits(2.5), f32Bits(0.125), f32Bits(0.375),
    f32Bits(2 ** 23 - 1), f32Bits(2 ** 23), f32Bits(2 ** 24), f32Bits(2 ** 127),
  ];
  const f64Bounds = [
    0x0000000000000000n, 0x8000000000000000n, 0x0000000000000001n, 0x8000000000000001n,
    0x000fffffffffffffn, 0x800fffffffffffffn, 0x0010000000000000n, 0x8010000000000000n,
    0x7fefffffffffffffn, 0xffefffffffffffffn, 0x7ff0000000000000n, 0xfff0000000000000n,
    0x7ff8000000000000n, 0xfff8000000000000n, 0x7ff0000000000001n, 0xfffdeadbeef01234n,
    f64Bits(0.1), f64Bits(1e-7), f64Bits(1e21), f64Bits(1e22), f64Bits(-1e-300),
    f64Bits(2 ** 53 - 1), f64Bits(2 ** 53), f64Bits(2 ** 53 + 2),
    f64Bits(2 ** 74), f64Bits(2 ** 75), f64Bits(2 ** 76),
    f64Bits((2 ** 53 - 1) * 2 ** 75), f64Bits(2 ** 127), f64Bits(2 ** 128), f64Bits(2 ** 1023),
    // Exact k=127 vs k=128 boundary for precision 22 in tsuzuri_soft_format_fixed_small:
    f64Bits((2 ** 53 - 1) * 2 ** -127), f64Bits((2 ** 53 - 1) * 2 ** -128),
    f64Bits(-(2 ** 53 - 1) * 2 ** -127), f64Bits(-(2 ** 53 - 1) * 2 ** -128),
  ];
  const f128Bounds = [
    0n, 1n << 127n, 1n, (1n << 127n) | 1n,
    (1n << 112n) - 1n, 1n << 112n,
    (0x3fffn << 112n), (0xbfffn << 112n), (0x3ffen << 112n), (0x3ffdn << 112n),
    (0x7ffen << 112n) | ((1n << 112n) - 1n),
    0x7fffn << 112n, 0xffffn << 112n,
    (0x7fffn << 112n) | (1n << 111n), (0xffffn << 112n) | (1n << 111n), (0x7fffn << 112n) | 7n,
  ];
  const d128Bounds = [
    0n, 1n << 127n,
    (6176n << 113n) | 0n, (1n << 127n) | (6176n << 113n) | 0n,
    (6176n << 113n) | 1n, (6175n << 113n) | 15n, (6175n << 113n) | 25n,
    (6173n << 113n) | 125n, (6173n << 113n) | 375n,
    (1n << 127n) | (6175n << 113n) | 5n,
    30n << 122n, (1n << 127n) | (30n << 122n),
    31n << 122n, (1n << 127n) | (31n << 122n), (31n << 122n) | 42n,
  ];
  const specPrecisions = [...Array.from({ length: 24 }, (_, p) => p), 30, 100];
  for (const [kind, values] of [[0, f16Bounds], [1, f32Bounds], [2, f64Bounds], [3, f128Bounds], [6, d128Bounds]]) {
    for (const raw of values) {
      for (const precision of specPrecisions) {
        for (const style of [1, 2]) {
          for (const plus of [0, 1]) addSpec(kind, raw, style, plus, precision);
        }
      }
    }
  }
  for (const raw of [0n, 0x8000000000000000n, f64Bits(0.1), f64Bits(-1e-300), f64Bits(1.5), 0x7fefffffffffffffn, 0x7ff0000000000000n, 0x7ff8000000000000n]) {
    for (const style of [1, 2]) {
      for (const plus of [0, 1]) addSpec(2, raw, style, plus, 4096);
    }
  }
  // Exact binary ties x = (2j + 1) / 2^(N + 1) for j = 0..1000 across precisions N = 0..8, plus N = 9..22.
  for (let precision = 0; precision <= 8; ++precision) {
    const scale = 2 ** -(precision + 1);
    for (let j = 0; j <= 1000; ++j) {
      const x = (2 * j + 1) * scale;
      addSpec(2, f64Bits(x), 1, j & 1, precision);
      if (j <= 20) addSpec(2, f64Bits(-x), 1, 0, precision);
      if (j <= 64 && precision <= 5) addSpec(1, f32Bits(x), 1, j & 1, precision);
    }
  }
  for (let precision = 9; precision <= 22; ++precision) {
    const scale = 2 ** -(precision + 1);
    for (const j of [0, 1, 2, 3, 4, 5, 17, 100, 1000, 65535]) {
      addSpec(2, f64Bits((2 * j + 1) * scale), 1, j & 1, precision);
      addSpec(2, f64Bits(-(2 * j + 1) * scale), 1, 0, precision);
    }
  }
  const protocol = reference.formats.map(([kind, hex]) => {
    const raw = BigInt(`0x${hex}`);
    return `f ${kind} ${(raw & mask(64)).toString(16)} ${(raw >> 64n).toString(16)}\n`;
  }).join("") + reference.parses.map(([kind, text]) =>
    `p ${kind} ${Buffer.from(text).toString("hex") || "-"}\n`).join("") +
    specCases.map(([kind, lo, hi, style, plus, precision, checkSmall]) =>
      `s ${kind} ${lo.toString(16)} ${hi.toString(16)} ${style} ${plus} ${precision} ${checkSmall}\n`).join("");
  const runtime = join(root, "src/runtime/numeric.ll");
  const harness = join(root, "tests/display_parse_runtime.c");
  for (const optimization of [0, 3]) {
    const native = join(temporary, `runtime-O${optimization}${process.platform === "win32" ? ".exe" : ""}`);
    execute(clang, [`-O${optimization}`, "-Wno-override-module",
      ...(sanitize ? ["-fsanitize=address,undefined", "-fno-omit-frame-pointer"] : []),
      harness, sanitize ? join(root, "src/runtime/numeric.c") : runtime,
      ...(process.platform === "win32" ? [join(root, "src/runtime/wasm.ll")] : []), "-o", native]);
    const timings = execute(native, [], "F 27 10 2a 0\nP 27 10 3432\n").replaceAll("\r\n", "\n").trim().split("\n");
    assert.equal(timings.length, 2);
    for (const [index, checksum] of ["1040", "430"].entries()) {
      const [milliseconds, actual] = timings[index].split(" ");
      assert.ok(Number.isFinite(Number(milliseconds)) && Number(milliseconds) >= 0);
      assert.equal(actual, checksum, "runtime timing protocol checksum");
    }
    const lines = execute(native, [], protocol).replaceAll("\r\n", "\n").trimEnd().split("\n");
    assert.equal(lines.length, reference.formats.length + reference.parses.length + specCases.length);
    let index = 0;
    for (const [kind, hex, expected] of reference.formats) {
      assert.equal(lines[index++], expected, `native O${optimization}: format ${kind} ${hex}`);
    }
    for (const [kind, text, expected] of reference.parses) {
      const [ok, raw] = lines[index++].split(" ");
      checkParse(kind, text, expected, Number(ok), BigInt(`0x${raw}`));
    }
    for (const [kind, lo, hi, style, plus, precision, checkSmall] of specCases) {
      assert.equal(lines[index++], "0",
        `native O${optimization}: spec kind=${kind} lo=${lo.toString(16)} hi=${hi.toString(16)} style=${style} plus=${plus} prec=${precision} small=${checkSmall}`);
    }

    const wasm = join(temporary, `runtime-O${optimization}.wasm`);
    execute(clang, [
      "--target=wasm32-unknown-unknown", `-O${optimization}`, "-ffreestanding", "-fno-builtin",
      "-Wno-override-module", "-mbulk-memory", "-nostdlib", harness, runtime,
      join(root, "src/runtime/wasm.ll"), "-Wl,--no-entry", "-Wl,--export-memory",
      "-Wl,-z,stack-size=1048576", "-Wl,--max-memory=16777216",
      ...["input_pointer", "output_pointer", "result_low", "result_high", "format_value", "parse_value", "check_spec_entry"]
        .map((name) => `-Wl,--export=${name}`),
      "-o", wasm,
    ]);
    const module = new WebAssembly.Module(readFileSync(wasm));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    const api = new WebAssembly.Instance(module).exports;
    const memory = new Uint8Array(api.memory.buffer);
    const decoder = new TextDecoder();
    for (const [kind, hex, expected] of reference.formats) {
      const raw = BigInt(`0x${hex}`);
      const length = api.format_value(kind, raw & mask(64), raw >> 64n);
      assert.ok(length > 0 && length <= 128);
      const pointer = api.output_pointer();
      assert.equal(decoder.decode(memory.subarray(pointer, pointer + length)), expected,
        `WASM O${optimization}: format ${kind} ${hex}`);
    }
    for (const [kind, text, expected] of reference.parses) {
      const bytes = Buffer.from(text);
      memory.set(bytes, api.input_pointer());
      const ok = api.parse_value(kind, bytes.length);
      const raw = BigInt.asUintN(64, api.result_low()) | BigInt.asUintN(64, api.result_high()) << 64n;
      checkParse(kind, text, expected, ok, raw);
    }
    for (const [kind, lo, hi, style, plus, precision, checkSmall] of specCases) {
      assert.equal(api.check_spec_entry(kind, lo, hi, style, plus, precision, checkSmall), 0,
        `WASM O${optimization}: spec kind=${kind} lo=${lo.toString(16)} hi=${hi.toString(16)} style=${style} plus=${plus} prec=${precision} small=${checkSmall}`);
    }
    assert.ok(api.memory.buffer.byteLength <= 16 * 1024 * 1024);
    console.log(`display/parse O${optimization}: ${reference.formats.length} exact displays, ${reference.parses.length} parse/round-trip, ${specCases.length} spec-entry differential cases on native/WASM`);
  }

  if (!process.argv.includes("--runtime-only")) {
    execute(process.execPath, [join(root, "tests/features.mjs"), compiler, "display_parse"]);
    const userFunctionsOnly = (ir) => {
      const out = [];
      let skip = false;
      for (const line of ir.replaceAll("\r\n", "\n").split("\n")) {
        if (line.startsWith("define weak hidden ") || (line.startsWith("define hidden ") && line.includes("@tz.weak."))) skip = true;
        if (!skip) out.push(line);
        if (skip && line === "}") skip = false;
      }
      return out.join("\n");
    };
    for (const [name, source, expected, symbol, forbidden] of [
      // A float's text is parsed by the numeric runtime, an integer's by the integer runtime in the module.
      ["parse-only", 'export def value :: i64\nfn value = { let text = "42"; let n: Maybe<f64> = Parse.parse (ref text); int (Maybe.get n) }', 42, "tsuzuri_soft_parse", []],
      ["integer-parse", 'export def value :: i64\nfn value = { let text = "42"; let n: Maybe<i64> = Parse.parse (ref text); Maybe.get n }', 42, "tz.integer.parse", []],
      ["display-only", "export def value :: i64\nfn value = (str 4.5).length", 3, "tsuzuri_soft_format", []],
      ["fixed-small-only", 'export def value :: i64\nfn value = ($"{1.25:.6f}").length', 8, "tsuzuri_soft_format_fixed_small", ["tsuzuri_soft_format_spec", "tsuzuri_soft_format_fixed", "tsuzuri_soft_format_exponent"]],
      ["fixed-wide-only", 'export def value :: i64\nfn value = ($"{1.25:.23f}").length', 25, "tsuzuri_soft_format_fixed", ["tsuzuri_soft_format_spec", "tsuzuri_soft_format_fixed_small", "tsuzuri_soft_format_exponent"]],
      ["exponent-only", 'export def value :: i64\nfn value = ($"{1.25:.3e}").length', 7, "tsuzuri_soft_format_exponent", ["tsuzuri_soft_format_spec", "tsuzuri_soft_format_fixed", "tsuzuri_soft_format_fixed_small"]],
      // An integer's text comes from the integer formatter in the module, with no numeric runtime.
      ["integer-display", "export def value :: i64\nfn value = (str 42).length + (str (-7i8)).length", 4, "tz.integer.format", []],
    ]) {
      const directory = join(temporary, name);
      mkdirSync(directory);
      writeFileSync(join(directory, "Main.tz"), source);
      const ir = join(directory, "program.ll");
      cli(["build", directory, "--emit", "llvm", "-o", ir]);
      const text = readFileSync(ir, "utf8");
      const userText = userFunctionsOnly(text);
      assert.match(userText, new RegExp(`call \\S+ @${symbol.replaceAll(".", "\\.")}\\(`), `${name}: ${symbol}`);
      for (const avoid of forbidden) {
        assert.doesNotMatch(userText, new RegExp(`call \\S+ @${avoid.replaceAll(".", "\\.")}\\(`), `${name}: must not call ${avoid}`);
      }
      if (symbol.startsWith("tz.integer.")) assert.ok(!text.includes("tsuzuri_soft_"), "the numeric runtime is not linked");
      const host = join(directory, "host.c");
      writeFileSync(host, `#undef NDEBUG\n#include <assert.h>\nextern long long tz_value(void);\nint main(void) { assert(tz_value() == ${expected}); }\n`);
      for (const optimization of [0, 3]) {
        const native = join(directory, `host-O${optimization}${process.platform === "win32" ? ".exe" : ""}`);
        execute(clang, [`-O${optimization}`, "-Wno-override-module", host, ir, "-o", native]);
        execute(native, []);
        const wasm = join(directory, `program-O${optimization}.wasm`);
        cli(["build", directory, "--target", "wasm32", `-O${optimization}`, "-o", wasm]);
        const module = new WebAssembly.Module(readFileSync(wasm));
        assert.deepEqual(WebAssembly.Module.imports(module), []);
        assert.equal(new WebAssembly.Instance(module).exports.tz_value(), BigInt(expected));
      }
    }
    const consoleDirectory = join(temporary, "console");
    mkdirSync(consoleDirectory);
    const source = join(consoleDirectory, "Main.tz");
    for (const [expression, expected] of reference.console) {
      for (const value of [expression, `str (${expression})`]) {
        writeFileSync(source, value);
        for (const optimization of [0, 3]) {
          assert.equal(cli(["run", source, `-O${optimization}`]), `${expected}\n`, value);
        }
      }
    }
    for (const [expression, expected] of [["()", ""], ["str ()", "()\n"]]) {
      writeFileSync(source, expression);
      assert.equal(cli(["run", source]), expected);
    }
    console.log("Display/Parse: shared console format, custom instances, owned cleanup, and standalone links passed");
  }
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
