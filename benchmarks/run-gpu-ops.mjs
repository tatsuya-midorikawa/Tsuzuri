// NC13 Phase 4: matched 9-sample wall-time benchmark of `Gpu.map2_relaxed`, `Gpu.reduce_relaxed`,
// and `Gpu.matmul_relaxed` across `CpuReference`, `Vulkan`, `WebGpu` (when installed), `Auto`, and
// CPU `Linalg.matmul_parallel` (`f32`), separating buffer-already-created dispatch from full host
// `from_array + op + to_array` round-trips.
//
// Usage: node benchmarks/run-gpu-ops.mjs [compiler] [--runs N] [--metrics directory]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { captureRun, makeRecord, median, writeRecords } from "./metrics.mjs";
import { primeStdCache } from "./tsuzuri-cache.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const exeSuffix = process.platform === "win32" ? ".exe" : "";
const usage = "Usage: node benchmarks/run-gpu-ops.mjs [compiler] [--runs N] [--metrics directory]";
const args = process.argv.slice(2);
const valued = flag => {
  const index = args.indexOf(flag);
  if (index < 0) return null;
  const value = args[index + 1];
  assert.ok(value !== undefined && !value.startsWith("-") && args.indexOf(flag, index + 1) < 0, usage);
  args.splice(index, 2);
  return value;
};
const metrics = valued("--metrics");
const requested = valued("--runs");
assert.ok(args.length <= 1 && args.every(arg => !arg.startsWith("-")), usage);
const compiler = resolve(args[0] ?? join(root, `target/debug/tsuzuri${exeSuffix}`));
const runs = requested === null ? 9 : Number(requested);
assert.ok(Number.isSafeInteger(runs) && runs >= (metrics ? 9 : 1), metrics ? "--metrics needs at least 9 runs" : usage);
const context = metrics ? captureRun(metrics, { compiler, mode: "benchmark" }) : null;
const records = [];

function execute(program, programArgs, env = process.env) {
  const result = spawnSync(program, programArgs, {
    cwd: root,
    encoding: "utf8",
    env,
    timeout: 600_000,
    maxBuffer: 16 * 1024 * 1024,
  });
  if (result.error) throw result.error;
  assert.equal(result.status, 0, `${program} ${programArgs.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}

const CASES = [
  ["gpu-matmul-f32-512", 512 * 512 * 512, "cpu-reference"],
  ["gpu-matmul-f32-512", 512 * 512 * 512, "linalg-matmul-parallel"],
  ["gpu-matmul-f32-512", 512 * 512 * 512, "vulkan-warm"],
  ["gpu-matmul-f32-512", 512 * 512 * 512, "vulkan-roundtrip"],
  ["gpu-matmul-f32-1024", 1024 * 1024 * 1024, "linalg-matmul-parallel"],
  ["gpu-matmul-f32-1024", 1024 * 1024 * 1024, "vulkan-warm"],
  ["gpu-matmul-f32-1024", 1024 * 1024 * 1024, "vulkan-roundtrip"],
  ["gpu-matmul-f32-1024", 1024 * 1024 * 1024, "auto"],
  ["gpu-map2-f32-1m", 1048576, "cpu-reference"],
  ["gpu-map2-f32-1m", 1048576, "vulkan"],
  ["gpu-reduce-f32-1m", 1048576, "cpu-reference"],
  ["gpu-reduce-f32-1m", 1048576, "vulkan"],
];

const tzMain = `def now_ns :: unit -> i64
fn now_ns _ =
    let! t = Time.mono ()
    Result.get t

def emit_sample :: i64 -> i64 -> i64 -> unit
fn emit_sample case_id round elapsed_ns =
    if round >= 0 then
        do! IO.puts (str case_id + "\\t" + str round + "\\t" + str elapsed_ns)

def main :: unit -> i32
fn main _unit =
    let cpu = Result.get (Gpu.request Gpu.CpuReference)
    let auto_dev = Result.get (Gpu.request Gpu.Auto)
    let has_vk = Result.is_ok (ref (Gpu.request Gpu.Vulkan))

    let n512 = 512i64
    let a512 = Array.init (n512 * n512) (\\i -> (((i % 13) - 6) as f32) * 0.125f32)
    let b512 = Array.init (n512 * n512) (\\i -> (((i % 11) - 5) as f32) * 0.25f32)
    let ca512 = Gpu.from_array (ref cpu) (ref a512)
    let cb512 = Gpu.from_array (ref cpu) (ref b512)
    let ta512 = Tensor.of_array [n512, n512] (Array.copy (ref a512))
    let tb512 = Tensor.of_array [n512, n512] (Array.copy (ref b512))
    let va512 = Tensor.view (ref ta512)
    let vb512 = Tensor.view (ref tb512)

    let n1k = 1024i64
    let a1k = Array.init (n1k * n1k) (\\i -> (((i % 13) - 6) as f32) * 0.125f32)
    let b1k = Array.init (n1k * n1k) (\\i -> (((i % 11) - 5) as f32) * 0.25f32)
    let ta1k = Tensor.of_array [n1k, n1k] (Array.copy (ref a1k))
    let tb1k = Tensor.of_array [n1k, n1k] (Array.copy (ref b1k))
    let va1k = Tensor.view (ref ta1k)
    let vb1k = Tensor.view (ref tb1k)
    let aa1k = Gpu.from_array (ref auto_dev) (ref a1k)
    let ab1k = Gpu.from_array (ref auto_dev) (ref b1k)

    let n1m = 1048576i64
    let x1m = Array.init n1m (\\i -> (((i % 97) - 48) as f32) * 0.01f32)
    let y1m = Array.init n1m (\\i -> (((i % 89) - 44) as f32) * 0.01f32)
    let cx1m = Gpu.from_array (ref cpu) (ref x1m)
    let cy1m = Gpu.from_array (ref cpu) (ref y1m)

    let mut sink = 0.0f32

    for round in -1i64 ..< ${runs}i64 do
        let t0 = now_ns ()
        let c0 = Gpu.to_array (Gpu.matmul_relaxed (ref cpu) n512 n512 n512 (ref ca512) (ref cb512))
        let t1 = now_ns ()
        emit_sample 0 round (t1 - t0)
        sink = sink + c0[0]

        let t2 = now_ns ()
        let c1 = Result.get (Linalg.matmul_parallel (ref va512) (ref vb512))
        let t3 = now_ns ()
        emit_sample 1 round (t3 - t2)
        let vc1_t = Tensor.view (ref c1)
        sink = sink + deref (Tensor.at [0, 0] (ref vc1_t))

        let t4 = now_ns ()
        let c4 = Result.get (Linalg.matmul_parallel (ref va1k) (ref vb1k))
        let t5 = now_ns ()
        emit_sample 4 round (t5 - t4)
        let vc4_t = Tensor.view (ref c4)
        sink = sink + deref (Tensor.at [0, 0] (ref vc4_t))

        let t8 = now_ns ()
        let m0 = Gpu.to_array (Gpu.map2_relaxed (ref cpu) (\\u v -> u * v + 0.25f32) (ref cx1m) (ref cy1m))
        let t9 = now_ns ()
        emit_sample 8 round (t9 - t8)
        sink = sink + m0[0]

        let t10 = now_ns ()
        let r0 = Gpu.reduce_relaxed (ref cpu) 0.0f32 (\\u v -> u + v) (ref cx1m)
        let t11 = now_ns ()
        emit_sample 10 round (t11 - t10)
        sink = sink + r0

    if has_vk then
        let vk = Result.get (Gpu.request Gpu.Vulkan)
        let ga512 = Gpu.from_array (ref vk) (ref a512)
        let gb512 = Gpu.from_array (ref vk) (ref b512)
        let ga1k = Gpu.from_array (ref vk) (ref a1k)
        let gb1k = Gpu.from_array (ref vk) (ref b1k)
        let gx1m = Gpu.from_array (ref vk) (ref x1m)
        let gy1m = Gpu.from_array (ref vk) (ref y1m)
        // Warm pipelines once before timed rounds, and verify Vulkan actually ran matmul (PR49).
        let _w0 = Gpu.matmul_relaxed (ref vk) n512 n512 n512 (ref ga512) (ref gb512)
        let vk_dispatched = match Gpu.last_backend () with
            | Gpu.Vulkan -> true
            | _ -> false
        assert vk_dispatched
        let _w1 = Gpu.map2_relaxed (ref vk) (\\u v -> u * v + 0.25f32) (ref gx1m) (ref gy1m)
        let _w2 = Gpu.reduce_relaxed (ref vk) 0.0f32 (\\u v -> u + v) (ref gx1m)

        let mut auto_tag = 0i32
        for round in -1i64 ..< ${runs}i64 do
            let v0 = now_ns ()
            let vc0 = Gpu.matmul_relaxed (ref vk) n512 n512 n512 (ref ga512) (ref gb512)
            let v1 = now_ns ()
            emit_sample 2 round (v1 - v0)
            let vc0_arr = Gpu.to_array vc0
            sink = sink + vc0_arr[0]

            let v2 = now_ns ()
            let ra512 = Gpu.from_array (ref vk) (ref a512)
            let rb512 = Gpu.from_array (ref vk) (ref b512)
            let r_arr512 = Gpu.to_array (Gpu.matmul_relaxed (ref vk) n512 n512 n512 (ref ra512) (ref rb512))
            let v3 = now_ns ()
            emit_sample 3 round (v3 - v2)
            sink = sink + r_arr512[0]

            let v4 = now_ns ()
            let vc1 = Gpu.matmul_relaxed (ref vk) n1k n1k n1k (ref ga1k) (ref gb1k)
            let v5 = now_ns ()
            emit_sample 5 round (v5 - v4)
            let vc1_arr = Gpu.to_array vc1
            sink = sink + vc1_arr[0]

            let v6 = now_ns ()
            let ra1k = Gpu.from_array (ref vk) (ref a1k)
            let rb1k = Gpu.from_array (ref vk) (ref b1k)
            let r_arr1k = Gpu.to_array (Gpu.matmul_relaxed (ref vk) n1k n1k n1k (ref ra1k) (ref rb1k))
            let v7 = now_ns ()
            emit_sample 6 round (v7 - v6)
            sink = sink + r_arr1k[0]

            let v8 = now_ns ()
            let ac1 = Gpu.matmul_relaxed (ref auto_dev) n1k n1k n1k (ref aa1k) (ref ab1k)
            let v9 = now_ns ()
            emit_sample 7 round (v9 - v8)
            auto_tag = match Gpu.last_backend () with
                | Gpu.WebGpu -> 1
                | Gpu.Vulkan -> 2
                | _ -> 0
            let ac1_arr = Gpu.to_array ac1
            sink = sink + ac1_arr[0]

            let v10 = now_ns ()
            let vm = Gpu.map2_relaxed (ref vk) (\\u v -> u * v + 0.25f32) (ref gx1m) (ref gy1m)
            let v11 = now_ns ()
            emit_sample 9 round (v11 - v10)
            let vm_arr = Gpu.to_array vm
            sink = sink + vm_arr[0]

            let v12 = now_ns ()
            let vr = Gpu.reduce_relaxed (ref vk) 0.0f32 (\\u v -> u + v) (ref gx1m)
            let v13 = now_ns ()
            emit_sample 11 round (v13 - v12)
            sink = sink + vr

        let auto_name = match auto_tag with
            | 1 -> "WebGpu"
            | 2 -> "Vulkan"
            | _ -> "CpuReference"
        do! IO.puts ("auto_backend\\t" + auto_name)

    if sink == -999999999.0f32 then 1 else 0
`;

const work = mkdtempSync(join(tmpdir(), "tsuzuri-gpu-ops-bench-"));
try {
  const projDir = join(work, "proj");
  const cacheDir = join(work, "cache");
  mkdirSync(projDir, { recursive: true });
  const tzPath = join(projDir, "Main.tz");
  const exePath = join(work, `bench${exeSuffix}`);
  writeFileSync(tzPath, tzMain);

  // PX05 / PR49: prime dedicated std+runtime cache, then run a project-cold build and assert it
  // accepted reduced std-summary analysis (`std-summary-reduced`).
  primeStdCache({
    compiler,
    base: cacheDir,
    project: projDir,
    args: ["-O3", "--no-server"],
    work,
    cwd: root,
  });
  const built = execute(
    compiler,
    ["build", projDir, "-O3", "--no-server", "-o", exePath],
    { ...process.env, TSUZURI_CACHE_DIR: cacheDir, TSUZURI_TIME_PASSES: "1" },
  );
  assert.match(
    built.stderr,
    /"name":"std-summary-reduced"/,
    `run-gpu-ops: expected std-summary-reduced on primed cache:\n${built.stderr}`,
  );

  const stdout = execute(exePath, []).stdout;
  const byCase = new Map();
  let autoBackend = null;
  for (const line of stdout.trim().split("\n")) {
    if (!line) continue;
    if (line.startsWith("auto_backend\t")) {
      autoBackend = line.split("\t")[1];
      continue;
    }
    const [cidStr, , nsStr] = line.split("\t");
    const cid = Number(cidStr);
    const ms = Number(nsStr) / 1e6;
    if (!byCase.has(cid)) byCase.set(cid, []);
    byCase.get(cid).push(ms);
  }

  console.log(`NC13 Phase 4 GPU Ops Benchmark (${runs} samples, -O3):`);
  for (let i = 0; i < CASES.length; i++) {
    const [workload, size, variant] = CASES[i];
    const samples = byCase.get(i);
    if (!samples || samples.length === 0) continue;
    const med = median(samples);
    const suffix = variant === "auto" && autoBackend ? ` [backend: ${autoBackend}]` : "";
    console.log(`  ${`${workload} (${variant})`.padEnd(46)} median = ${med.toFixed(3)} ms${suffix}`);
    if (context) {
      records.push(
        makeRecord(context, {
          suite: "gpu-ops",
          workload,
          size,
          language: "tsuzuri",
          variant,
          opt: "O3",
          metric: "wall_time",
          samples,
        }),
      );
    }
  }
  if (metrics) console.log(`metrics: ${writeRecords(metrics, "gpu-ops", records)}`);
} finally {
  rmSync(work, { recursive: true, force: true });
}
