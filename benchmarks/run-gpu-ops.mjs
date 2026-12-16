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
  ["gpu-matmul-f32-64", 64 * 64 * 64, "cpu-reference"],
  ["gpu-matmul-f32-64", 64 * 64 * 64, "vulkan-warm"],
  ["gpu-matmul-f32-64", 64 * 64 * 64, "vulkan-roundtrip"],
  ["gpu-matmul-f32-128", 128 * 128 * 128, "cpu-reference"],
  ["gpu-matmul-f32-128", 128 * 128 * 128, "vulkan-warm"],
  ["gpu-matmul-f32-128", 128 * 128 * 128, "vulkan-roundtrip"],
  ["gpu-matmul-f32-256", 256 * 256 * 256, "cpu-reference"],
  ["gpu-matmul-f32-256", 256 * 256 * 256, "vulkan-warm"],
  ["gpu-matmul-f32-256", 256 * 256 * 256, "vulkan-roundtrip"],
  ["gpu-matmul-f32-2048", 2048 * 2048 * 2048, "vulkan-warm"],
  ["gpu-matmul-f32-2048", 2048 * 2048 * 2048, "vulkan-roundtrip"],
  ["gpu-matmul-i32-512", 512 * 512 * 512, "cpu-reference"],
  ["gpu-matmul-i32-512", 512 * 512 * 512, "vulkan-warm"],
  ["gpu-matmul-i32-512", 512 * 512 * 512, "vulkan-roundtrip"],
  ["gpu-matmul-i32-1024", 1024 * 1024 * 1024, "vulkan-warm"],
  ["gpu-matmul-i32-1024", 1024 * 1024 * 1024, "vulkan-roundtrip"],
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

    let n64 = 64i64
    let a64 = Array.init (n64 * n64) (\\i -> (((i % 13) - 6) as f32) * 0.125f32)
    let b64 = Array.init (n64 * n64) (\\i -> (((i % 11) - 5) as f32) * 0.25f32)
    let ca64 = Gpu.from_array (ref cpu) (ref a64)
    let cb64 = Gpu.from_array (ref cpu) (ref b64)

    let n128 = 128i64
    let a128 = Array.init (n128 * n128) (\\i -> (((i % 13) - 6) as f32) * 0.125f32)
    let b128 = Array.init (n128 * n128) (\\i -> (((i % 11) - 5) as f32) * 0.25f32)
    let ca128 = Gpu.from_array (ref cpu) (ref a128)
    let cb128 = Gpu.from_array (ref cpu) (ref b128)

    let n256 = 256i64
    let a256 = Array.init (n256 * n256) (\\i -> (((i % 13) - 6) as f32) * 0.125f32)
    let b256 = Array.init (n256 * n256) (\\i -> (((i % 11) - 5) as f32) * 0.25f32)
    let ca256 = Gpu.from_array (ref cpu) (ref a256)
    let cb256 = Gpu.from_array (ref cpu) (ref b256)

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

    let n2k = 2048i64
    let a2k = Array.init (n2k * n2k) (\\i -> (((i % 13) - 6) as f32) * 0.125f32)
    let b2k = Array.init (n2k * n2k) (\\i -> (((i % 11) - 5) as f32) * 0.25f32)

    let ia512 = Array.init (n512 * n512) (\\i -> ((i % 13) - 6) as i32)
    let ib512 = Array.init (n512 * n512) (\\i -> ((i % 11) - 5) as i32)
    let cia512 = Gpu.from_array (ref cpu) (ref ia512)
    let cib512 = Gpu.from_array (ref cpu) (ref ib512)
    let ia1k = Array.init (n1k * n1k) (\\i -> ((i % 13) - 6) as i32)
    let ib1k = Array.init (n1k * n1k) (\\i -> ((i % 11) - 5) as i32)

    let n1m = 1048576i64
    let x1m = Array.init n1m (\\i -> (((i % 97) - 48) as f32) * 0.01f32)
    let y1m = Array.init n1m (\\i -> (((i % 89) - 44) as f32) * 0.01f32)
    let cx1m = Gpu.from_array (ref cpu) (ref x1m)
    let cy1m = Gpu.from_array (ref cpu) (ref y1m)

    let mut sink = 0.0f32

    for round in -1i64 ..< ${runs}i64 do
        let ts0 = now_ns ()
        let cs64 = Gpu.to_array (Gpu.matmul_relaxed (ref cpu) n64 n64 n64 (ref ca64) (ref cb64))
        let ts1 = now_ns ()
        emit_sample 12 round (ts1 - ts0)
        sink = sink + cs64[0]

        let ts2 = now_ns ()
        let cs128 = Gpu.to_array (Gpu.matmul_relaxed (ref cpu) n128 n128 n128 (ref ca128) (ref cb128))
        let ts3 = now_ns ()
        emit_sample 15 round (ts3 - ts2)
        sink = sink + cs128[0]

        let ts4 = now_ns ()
        let cs256 = Gpu.to_array (Gpu.matmul_relaxed (ref cpu) n256 n256 n256 (ref ca256) (ref cb256))
        let ts5 = now_ns ()
        emit_sample 18 round (ts5 - ts4)
        sink = sink + cs256[0]

        let t0 = now_ns ()
        let c0 = Gpu.to_array (Gpu.matmul_relaxed (ref cpu) n512 n512 n512 (ref ca512) (ref cb512))
        let t1 = now_ns ()
        emit_sample 0 round (t1 - t0)
        sink = sink + c0[0]

        let ti0 = now_ns ()
        let ci512 = Gpu.to_array (Gpu.matmul (ref cpu) n512 n512 n512 (ref cia512) (ref cib512))
        let ti1 = now_ns ()
        emit_sample 23 round (ti1 - ti0)
        sink = sink + (ci512[0] as f32)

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
        let ga64 = Gpu.from_array (ref vk) (ref a64)
        let gb64 = Gpu.from_array (ref vk) (ref b64)
        let ga128 = Gpu.from_array (ref vk) (ref a128)
        let gb128 = Gpu.from_array (ref vk) (ref b128)
        let ga256 = Gpu.from_array (ref vk) (ref a256)
        let gb256 = Gpu.from_array (ref vk) (ref b256)
        let ga512 = Gpu.from_array (ref vk) (ref a512)
        let gb512 = Gpu.from_array (ref vk) (ref b512)
        let ga1k = Gpu.from_array (ref vk) (ref a1k)
        let gb1k = Gpu.from_array (ref vk) (ref b1k)
        let ga2k = Gpu.from_array (ref vk) (ref a2k)
        let gb2k = Gpu.from_array (ref vk) (ref b2k)
        let gia512 = Gpu.from_array (ref vk) (ref ia512)
        let gib512 = Gpu.from_array (ref vk) (ref ib512)
        let gia1k = Gpu.from_array (ref vk) (ref ia1k)
        let gib1k = Gpu.from_array (ref vk) (ref ib1k)
        let gx1m = Gpu.from_array (ref vk) (ref x1m)
        let gy1m = Gpu.from_array (ref vk) (ref y1m)
        // Warm pipelines once before timed rounds, and verify Vulkan actually ran matmul (PR49).
        let _w0 = Gpu.matmul_relaxed (ref vk) n512 n512 n512 (ref ga512) (ref gb512)
        let vk_dispatched = match Gpu.last_backend () with
            | Gpu.Vulkan -> true
            | _ -> false
        assert vk_dispatched
        let _wi = Gpu.matmul (ref vk) n512 n512 n512 (ref gia512) (ref gib512)
        let _w1 = Gpu.map2_relaxed (ref vk) (\\u v -> u * v + 0.25f32) (ref gx1m) (ref gy1m)
        let _w2 = Gpu.reduce_relaxed (ref vk) 0.0f32 (\\u v -> u + v) (ref gx1m)

        let mut auto_tag = 0i32
        for round in -1i64 ..< ${runs}i64 do
            let vs0 = now_ns ()
            let vc64 = Gpu.matmul_relaxed (ref vk) n64 n64 n64 (ref ga64) (ref gb64)
            let vs1 = now_ns ()
            emit_sample 13 round (vs1 - vs0)
            let vc64_arr = Gpu.to_array vc64
            sink = sink + vc64_arr[0]

            let vs2 = now_ns ()
            let ra64 = Gpu.from_array (ref vk) (ref a64)
            let rb64 = Gpu.from_array (ref vk) (ref b64)
            let r_arr64 = Gpu.to_array (Gpu.matmul_relaxed (ref vk) n64 n64 n64 (ref ra64) (ref rb64))
            let vs3 = now_ns ()
            emit_sample 14 round (vs3 - vs2)
            sink = sink + r_arr64[0]

            let vs4 = now_ns ()
            let vc128 = Gpu.matmul_relaxed (ref vk) n128 n128 n128 (ref ga128) (ref gb128)
            let vs5 = now_ns ()
            emit_sample 16 round (vs5 - vs4)
            let vc128_arr = Gpu.to_array vc128
            sink = sink + vc128_arr[0]

            let vs6 = now_ns ()
            let ra128 = Gpu.from_array (ref vk) (ref a128)
            let rb128 = Gpu.from_array (ref vk) (ref b128)
            let r_arr128 = Gpu.to_array (Gpu.matmul_relaxed (ref vk) n128 n128 n128 (ref ra128) (ref rb128))
            let vs7 = now_ns ()
            emit_sample 17 round (vs7 - vs6)
            sink = sink + r_arr128[0]

            let vs8 = now_ns ()
            let vc256 = Gpu.matmul_relaxed (ref vk) n256 n256 n256 (ref ga256) (ref gb256)
            let vs9 = now_ns ()
            emit_sample 19 round (vs9 - vs8)
            let vc256_arr = Gpu.to_array vc256
            sink = sink + vc256_arr[0]

            let vs10 = now_ns ()
            let ra256 = Gpu.from_array (ref vk) (ref a256)
            let rb256 = Gpu.from_array (ref vk) (ref b256)
            let r_arr256 = Gpu.to_array (Gpu.matmul_relaxed (ref vk) n256 n256 n256 (ref ra256) (ref rb256))
            let vs11 = now_ns ()
            emit_sample 20 round (vs11 - vs10)
            sink = sink + r_arr256[0]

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

            let vl0 = now_ns ()
            let vc2k = Gpu.matmul_relaxed (ref vk) n2k n2k n2k (ref ga2k) (ref gb2k)
            let vl1 = now_ns ()
            emit_sample 21 round (vl1 - vl0)
            let vc2k_arr = Gpu.to_array vc2k
            sink = sink + vc2k_arr[0]

            let vl2 = now_ns ()
            let ra2k = Gpu.from_array (ref vk) (ref a2k)
            let rb2k = Gpu.from_array (ref vk) (ref b2k)
            let r_arr2k = Gpu.to_array (Gpu.matmul_relaxed (ref vk) n2k n2k n2k (ref ra2k) (ref rb2k))
            let vl3 = now_ns ()
            emit_sample 22 round (vl3 - vl2)
            sink = sink + r_arr2k[0]

            let vi0 = now_ns ()
            let vic512 = Gpu.matmul (ref vk) n512 n512 n512 (ref gia512) (ref gib512)
            let vi1 = now_ns ()
            emit_sample 24 round (vi1 - vi0)
            let vic512_arr = Gpu.to_array vic512
            sink = sink + (vic512_arr[0] as f32)

            let vi2 = now_ns ()
            let ria512 = Gpu.from_array (ref vk) (ref ia512)
            let rib512 = Gpu.from_array (ref vk) (ref ib512)
            let ri_arr512 = Gpu.to_array (Gpu.matmul (ref vk) n512 n512 n512 (ref ria512) (ref rib512))
            let vi3 = now_ns ()
            emit_sample 25 round (vi3 - vi2)
            sink = sink + (ri_arr512[0] as f32)

            let vi4 = now_ns ()
            let vic1k = Gpu.matmul (ref vk) n1k n1k n1k (ref gia1k) (ref gib1k)
            let vi5 = now_ns ()
            emit_sample 26 round (vi5 - vi4)
            let vic1k_arr = Gpu.to_array vic1k
            sink = sink + (vic1k_arr[0] as f32)

            let vi6 = now_ns ()
            let ria1k = Gpu.from_array (ref vk) (ref ia1k)
            let rib1k = Gpu.from_array (ref vk) (ref ib1k)
            let ri_arr1k = Gpu.to_array (Gpu.matmul (ref vk) n1k n1k n1k (ref ria1k) (ref rib1k))
            let vi7 = now_ns ()
            emit_sample 27 round (vi7 - vi6)
            sink = sink + (ri_arr1k[0] as f32)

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
