// NC13 Phases 2 & 3: matched wall-time benchmark of Tensor SIMD/parallel kernels, cache-tiled
// Matrix.mul / Linalg.matmul (contiguous and transposed B^T), and blocked Linalg.cholesky, with
// optional matched single-thread / multi-thread NumPy (`language: "python"`) comparison.
//
// Usage: node benchmarks/run-tensor.mjs [compiler] [--runs N] [--numpy] [--metrics directory]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { captureRun, makeRecord, median, writeRecords } from "./metrics.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const exeSuffix = process.platform === "win32" ? ".exe" : "";
const usage = "Usage: node benchmarks/run-tensor.mjs [compiler] [--runs N] [--numpy] [--metrics directory]";
const args = process.argv.slice(2);
const valued = (flag) => {
  const index = args.indexOf(flag);
  if (index < 0) return null;
  const value = args[index + 1];
  assert.ok(value !== undefined && !value.startsWith("-") && args.indexOf(flag, index + 1) < 0, usage);
  args.splice(index, 2);
  return value;
};
const metrics = valued("--metrics");
const requested = valued("--runs");
const withNumpy = args.includes("--numpy");
const positional = args.filter((arg) => arg !== "--numpy");
assert.ok(positional.length <= 1 && positional.every((arg) => !arg.startsWith("-")), usage);
const compiler = resolve(positional[0] ?? join(root, `target/release/tsuzuri${exeSuffix}`));
const runs = requested === null ? 9 : Number(requested);
assert.ok(Number.isSafeInteger(runs) && runs >= (metrics ? 9 : 1), metrics ? "--metrics needs at least 9 runs" : usage);
const context = metrics ? captureRun(metrics, { compiler, mode: "benchmark" }) : null;
const records = [];

function execute(program, programArgs, env = process.env) {
  const result = spawnSync(program, programArgs, { cwd: root, encoding: "utf8", env, timeout: 600_000, maxBuffer: 16 * 1024 * 1024 });
  if (result.error) throw result.error;
  assert.equal(result.status, 0, `${program} ${programArgs.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result.stdout;
}

const tzMain = `def now_ns :: unit -> i64
fn now_ns _ =
    let! t = Time.monotonic_ns ()
    Result.get t

def emit_sample :: i64 -> i64 -> i64 -> unit
fn emit_sample id round ns =
    do! IO.writeln (to_string id + " " + to_string round + " " + to_string ns)

def main :: unit -> i32
fn main _ =
    let n512 = 512
    let ma = Matrix.init n512 n512 (\\i j -> (((i * 7 + j * 3) % 13) as f64) * 0.25 - 1.5)
    let mb = Matrix.init n512 n512 (\\i j -> (((i * 5 + j * 11) % 17) as f64) * 0.125 - 1.0)
    let ta = Tensor.init [n512, n512] (\\idx -> ((((idx / n512) * 7 + (idx % n512) * 3) % 13) as f64) * 0.25 - 1.5)
    let tb = Tensor.init [n512, n512] (\\idx -> ((((idx / n512) * 5 + (idx % n512) * 11) % 17) as f64) * 0.125 - 1.0)
    let va = Tensor.view (ref ta)
    let vb = Tensor.view (ref tb)
    let vbt = Tensor.permute [1, 0] (ref vb)
    let n384 = 384
    let spd = Tensor.init [n384, n384] (\\idx ->
        let i = idx / n384
        let j = idx % n384
        if i == j then (n384 as f64) + 4.0 else (((i + j) % 7) as f64) * 0.01)
    let vspd = Tensor.view (ref spd)
    let n1m = 1048576
    let x1m = Tensor.init [n1m] (\\i -> ((i % 97) as f64) * 0.01 - 0.5)
    let y1m = Tensor.init [n1m] (\\i -> ((i % 89) as f64) * 0.01 + 1.0)
    let vx = Tensor.view (ref x1m)
    let vy = Tensor.view (ref y1m)
    let mut out1m = new [f64](n1m, \\_ -> 0.0)
    let mut dst1m = Tensor.borrow_mut [n1m] (ref mut out1m)
    let g1k = Tensor.init [1024, 1024] (\\i -> ((i % 97) as f64) * 0.01)
    let vg = Tensor.view (ref g1k)
    let mut sink = 0.0
    for round in -1i64 ..< ${runs} do
        let s0 = now_ns ()
        let c0 = Matrix.mul (ref ma) (ref mb)
        let e0 = now_ns ()

        let s1 = now_ns ()
        let c1 = Matrix.mul_parallel (ref ma) (ref mb)
        let e1 = now_ns ()
        assert ((Matrix.to_array c0)[17] == (Matrix.to_array c1)[17])

        let s2 = now_ns ()
        let r_mm = match Linalg.matmul (ref va) (ref vbt) with | Ok t -> t | Error _ -> Tensor.zeros [0]
        let e2 = now_ns ()

        let s3 = now_ns ()
        let r_mmp = match Linalg.matmul_parallel (ref va) (ref vbt) with | Ok t -> t | Error _ -> Tensor.zeros [0]
        let e3 = now_ns ()
        assert ((Tensor.as_array (ref r_mm))[17] == (Tensor.as_array (ref r_mmp))[17])

        let s4 = now_ns ()
        let r_ch = match Linalg.cholesky (ref vspd) with | Ok t -> t | Error _ -> Tensor.zeros [0]
        let e4 = now_ns ()

        let s5 = now_ns ()
        let r_ex = Tensor.exp (ref vx)
        let e5 = now_ns ()

        let s6 = now_ns ()
        let r_exp = Tensor.exp_parallel (ref vx)
        let e6 = now_ns ()
        assert ((Tensor.as_array (ref r_ex))[31] == (Tensor.as_array (ref r_exp))[31])

        let s7 = now_ns ()
        let _ = Tensor.add_into (ref vx) (ref vy) (ref mut dst1m)
        let e7 = now_ns ()

        let s8 = now_ns ()
        let _ = Tensor.add_into_parallel (ref vx) (ref vy) (ref mut dst1m)
        let e8 = now_ns ()

        let s9 = now_ns ()
        let r_s0 = Tensor.sum_axis 0 (ref vg)
        let e9 = now_ns ()

        let s10 = now_ns ()
        let r_s0p = Tensor.sum_axis_parallel 0 (ref vg)
        let e10 = now_ns ()
        assert ((Tensor.as_array (ref r_s0))[9] == (Tensor.as_array (ref r_s0p))[9])

        let s11 = now_ns ()
        let r_mmc = match Linalg.matmul (ref va) (ref vb) with | Ok t -> t | Error _ -> Tensor.zeros [0]
        let e11 = now_ns ()

        let s12 = now_ns ()
        let r_mmcp = match Linalg.matmul_parallel (ref va) (ref vb) with | Ok t -> t | Error _ -> Tensor.zeros [0]
        let e12 = now_ns ()
        assert ((Tensor.as_array (ref r_mmc))[17] == (Tensor.as_array (ref r_mmcp))[17])

        sink = sink + (Tensor.as_array (ref r_ch))[0]
        if round >= 0 then
            emit_sample 0 round (e0 - s0)
            emit_sample 1 round (e1 - s1)
            emit_sample 2 round (e2 - s2)
            emit_sample 3 round (e3 - s3)
            emit_sample 4 round (e4 - s4)
            emit_sample 5 round (e5 - s5)
            emit_sample 6 round (e6 - s6)
            emit_sample 7 round (e7 - s7)
            emit_sample 8 round (e8 - s8)
            emit_sample 9 round (e9 - s9)
            emit_sample 10 round (e10 - s10)
            emit_sample 11 round (e11 - s11)
            emit_sample 12 round (e12 - s12)
    sink = sink + out1m[0]
    if Math.is_nan sink then 1 else 0
`;

const spec = [
  ["matrix-mul-512", 512 * 512, "serial"],
  ["matrix-mul-512", 512 * 512, "parallel"],
  ["linalg-matmul-bt-512", 512 * 512, "serial"],
  ["linalg-matmul-bt-512", 512 * 512, "parallel"],
  ["linalg-cholesky-384", 384 * 384, "blocked"],
  ["tensor-exp-1m", 1048576, "serial"],
  ["tensor-exp-1m", 1048576, "parallel"],
  ["tensor-add-into-1m", 1048576, "serial"],
  ["tensor-add-into-1m", 1048576, "parallel"],
  ["tensor-sum-axis0-1024x1024", 1048576, "serial"],
  ["tensor-sum-axis0-1024x1024", 1048576, "parallel"],
  ["linalg-matmul-512", 512 * 512, "serial"],
  ["linalg-matmul-512", 512 * 512, "parallel"],
];

const temporary = mkdtempSync(join(tmpdir(), "tsuzuri-tensor-bench-"));
try {
  writeFileSync(join(temporary, "Tsuzuri.toml"), '[package]\nname = "tensor-bench"\nversion = "0.1.0"\nedition = "2028"\n');
  writeFileSync(join(temporary, "Main.tz"), tzMain);
  const exe = join(temporary, `tensor-bench${exeSuffix}`);
  execute(compiler, ["build", temporary, "-O3", "-o", exe]);
  const buckets = Array.from({ length: spec.length }, () => []);
  for (const line of execute(exe, []).trim().split("\n")) {
    const [id, , ns] = line.trim().split(/\s+/).map(Number);
    buckets[id].push(ns / 1e6);
  }
  for (let i = 0; i < spec.length; i++) {
    const [workload, size, variant] = spec[i];
    const samples = buckets[i];
    const sorted = [...samples].sort((a, b) => a - b);
    console.log(`${workload} (${variant}): median ${median(samples).toFixed(3)} ms (min ${sorted[0].toFixed(3)} ms, max ${sorted.at(-1).toFixed(3)} ms, ${samples.length} samples)`);
    if (context) {
      records.push(makeRecord(context, {
        suite: "tensor", workload, size, language: "tsuzuri", variant, opt: "O3", metric: "wall_time", samples,
      }));
    }
  }
  if (withNumpy) {
    const pyScript = `
import os, time, numpy as np
runs = ${runs}
a = np.fromfunction(lambda i, j: ((i * 7 + j * 3) % 13) * 0.25 - 1.5, (512, 512), dtype=np.float64)
b = np.fromfunction(lambda i, j: ((i * 5 + j * 11) % 17) * 0.125 - 1.0, (512, 512), dtype=np.float64)
bt = b.T
idx = np.arange(384, dtype=np.float64)
ii, jj = np.meshgrid(idx, idx, indexing="ij")
spd = np.where(ii == jj, 388.0, ((ii + jj) % 7) * 0.01)
x1m = ((np.arange(1048576) % 97) * 0.01 - 0.5).astype(np.float64)
y1m = ((np.arange(1048576) % 89) * 0.01 + 1.0).astype(np.float64)
out1m = np.zeros_like(x1m)
g1k = ((np.arange(1048576) % 97) * 0.01).astype(np.float64).reshape(1024, 1024)
def bench(name, size, fn):
    fn()
    s = []
    for _ in range(runs):
        t0 = time.perf_counter_ns()
        fn()
        s.append((time.perf_counter_ns() - t0) / 1e6)
    print(name, size, " ".join(f"{v:.6f}" for v in s))
bench("linalg-matmul-512", 262144, lambda: a @ b)
bench("linalg-matmul-bt-512", 262144, lambda: a @ bt)
bench("linalg-cholesky-384", 147456, lambda: np.linalg.cholesky(spd))
bench("tensor-exp-1m", 1048576, lambda: np.exp(x1m))
bench("tensor-add-into-1m", 1048576, lambda: np.add(x1m, y1m, out=out1m))
bench("tensor-sum-axis0-1024x1024", 1048576, lambda: g1k.sum(axis=0))
`;
    const pythonCmd = process.env.PYTHON ?? (process.platform === "win32" ? "python" : "python3");
    const singleEnv = {
      ...process.env,
      OMP_NUM_THREADS: "1",
      OPENBLAS_NUM_THREADS: "1",
      MKL_NUM_THREADS: "1",
      VECLIB_MAXIMUM_THREADS: "1",
    };
    for (const line of execute(pythonCmd, ["-c", pyScript], singleEnv).trim().split("\n")) {
      const parts = line.trim().split(/\s+/);
      const workload = parts[0], size = Number(parts[1]), samples = parts.slice(2).map(Number);
      console.log(`numpy 1-thread ${workload}: median ${median(samples).toFixed(3)} ms`);
      if (context) {
        records.push(makeRecord(context, {
          suite: "tensor", workload, size, language: "python", variant: "numpy-1t", opt: "none", metric: "wall_time", samples,
        }));
      }
    }
  }
  if (metrics) console.log(`metrics: ${writeRecords(metrics, "tensor", records)}`);
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
