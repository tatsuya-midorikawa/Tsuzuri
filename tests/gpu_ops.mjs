// End-to-end verification for NC13 Phase 4 (`Gpu.map2`, `Gpu.map2_relaxed`, `Gpu.reduce`,
// `Gpu.reduce_relaxed`, `Gpu.matmul`, `Gpu.matmul_relaxed`) across `CpuReference`, `Vulkan`,
// `WebGpu`, `Auto`, `Cuda`/`Metal` (`Unavailable`), and `wasm32`.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const compiler = resolve(process.argv[2] ?? "target/debug/tsuzuri");
const exeSuffix = process.platform === "win32" ? ".exe" : "";
const scratch = mkdtempSync(join(tmpdir(), "tsuzuri-gpu-ops-"));
const cacheDir = join(scratch, "cache");

function run(cmd, args, { env = {}, expectOk = true } = {}) {
  const res = spawnSync(cmd, args, {
    encoding: "utf8",
    env: { ...process.env, TSUZURI_CACHE_DIR: cacheDir, ...env },
    timeout: 180_000,
  });
  if (res.error) throw res.error;
  if (expectOk && res.status !== 0) {
    throw new Error(`${cmd} ${args.join(" ")} exited with ${res.status}:\n${res.stdout}\n${res.stderr}`);
  }
  return res;
}

function findWebGpuLib() {
  if (process.env.TSUZURI_WEBGPU_LIBRARY) return process.env.TSUZURI_WEBGPU_LIBRARY;
  const candidates =
    process.platform === "darwin"
      ? ["/opt/homebrew/lib/libwgpu_native.dylib", "/usr/local/lib/libwgpu_native.dylib"]
      : process.platform === "linux"
        ? ["/usr/local/lib/libwgpu_native.so", "/usr/lib/libwgpu_native.so"]
        : [];
  return candidates.find(p => existsSync(p)) ?? null;
}

const CORE_PROGRAM = `
def approx_eq :: f32 -> f32 -> f32 -> bool
fn approx_eq a b tol =
    let d = if a >= b then a - b else b - a
    d <= tol

def check_ops :: ref Gpu.Device -> i32 -> unit
fn check_ops dev expected_backend =
    // 1. map2: equal length, left broadcast (1 x N), right broadcast (N x 1), empty (0 x 0)
    let a = Gpu.from_array dev (ref [10, 20, 30, 40, 50])
    let b = Gpu.from_array dev (ref [1, 2, 3, 4, 5])
    let c = Gpu.to_array (Gpu.map2 dev (\\x y -> x * 2 + y) (ref a) (ref b))
    assert (c == [21, 42, 63, 84, 105])
    if expected_backend != 0 then
        let code = match Gpu.last_backend () with
            | Gpu.WebGpu -> 1
            | Gpu.Vulkan -> 2
            | _ -> 0
        assert (code == expected_backend)

    let scalar = Gpu.from_array dev (ref [100])
    let lb = Gpu.to_array (Gpu.map2 dev (\\s v -> s + v) (ref scalar) (ref b))
    assert (lb == [101, 102, 103, 104, 105])
    let rb = Gpu.to_array (Gpu.map2 dev (\\v s -> v - s) (ref a) (ref scalar))
    assert (rb == [-90, -80, -70, -60, -50])

    let empty_arr: [i32] = []
    let empty_buf = Gpu.from_array dev (ref empty_arr)
    let empty_out = Gpu.to_array (Gpu.map2 dev (\\x y -> x + y) (ref empty_buf) (ref empty_buf))
    assert (empty_out.length == 0)

    // Unsigned 32-bit wrapping map2
    let ua = Gpu.from_array dev (ref [4000000000i32u, 10i32u])
    let ub = Gpu.from_array dev (ref [500000000i32u, 20i32u])
    let uc = Gpu.to_array (Gpu.map2 dev (\\x y -> x + y) (ref ua) (ref ub))
    assert (uc == [205032704i32u, 30i32u])

    // Wildcard lambda parameters across init, map, map2 (left/right/both), and reduce (G67)
    let w_init = Gpu.to_array (Gpu.init dev 4 (\\_ -> 7i32u))
    assert (w_init == [7i32u, 7i32u, 7i32u, 7i32u])
    let w_map = Gpu.to_array (Gpu.map dev (\\_ -> 9i32u) (Gpu.init dev 4 (\\_ -> 7i32u)))
    assert (w_map == [9i32u, 9i32u, 9i32u, 9i32u])
    let w_left = Gpu.to_array (Gpu.map2 dev (\\_ y -> y * 2) (ref a) (ref b))
    assert (w_left == [2, 4, 6, 8, 10])
    let w_right = Gpu.to_array (Gpu.map2 dev (\\x _ -> x + 1) (ref a) (ref b))
    assert (w_right == [11, 21, 31, 41, 51])
    let w_both = Gpu.to_array (Gpu.map2 dev (\\_ _ -> 42) (ref a) (ref b))
    assert (w_both == [42, 42, 42, 42, 42])
    assert (Gpu.reduce dev 99 (\\acc _ -> acc) (ref a) == 99)
    assert (Gpu.reduce dev 99 (\\_ elem -> elem) (ref a) == 40)
    assert (Gpu.reduce dev 99 (\\_ _ -> 77) (ref a) == 77)
    let wrap_in = [-2147483648, 2147483647, -1, 0, 1]
    let wrap_expected = [-2147483647, -2147483648, 0, 1, 2]
    let ms_out = Gpu.to_array (Gpu.map dev (\\x -> { let mut cur = x; match { cur = cur + 1; cur } with | _ -> cur }) (Gpu.from_array dev (ref wrap_in)))
    assert (ms_out == wrap_expected)
    let mu_out = Gpu.to_array (Gpu.map dev (\\x -> { let mut cur = x; match { cur = cur + 1; () } with | _ -> cur }) (Gpu.from_array dev (ref wrap_in)))
    assert (mu_out == wrap_expected)

    // Heterogeneous relaxed map2 (f32 + i32 -> f32)
    let fa = Gpu.from_array dev (ref [1.5f32, 2.5f32, 3.5f32, 4.5f32])
    let ib = Gpu.from_array dev (ref [2, 4, 6, 8])
    let fc = Gpu.to_array (Gpu.map2_relaxed dev (\\x k -> x * (k as f32) + 0.25f32) (ref fa) (ref ib))
    assert (approx_eq fc[0] 3.25f32 0.0001f32)
    assert (approx_eq fc[1] 10.25f32 0.0001f32)
    assert (approx_eq fc[2] 21.25f32 0.0001f32)
    assert (approx_eq fc[3] 36.25f32 0.0001f32)

    // 2. reduce: N = 0, 1, 255, 256, 257 (2 passes), 65537 (3 passes!)
    assert (Gpu.reduce dev 42 (\\x y -> x + y) (ref empty_buf) == 42)
    let one_buf = Gpu.from_array dev (ref [19])
    assert (Gpu.reduce dev 5 (\\x y -> x + y) (ref one_buf) == 24)

    for n in [255i64, 256i64, 257i64, 65537i64] do
        let arr = Array.init n (\\i -> ((i % 13) - 6) as i32)
        let expected = Array.fold (\\acc x -> acc + x) 10 (ref arr)
        let gbuf = Gpu.from_array dev (ref arr)
        let got = Gpu.reduce dev 10 (\\x y -> x + y) (ref gbuf)
        assert (got == expected)

    // Max reduction
    let m_arr = Array.init 1000 (\\i -> (((i * 73) % 997) - 500) as i32)
    let m_exp = Array.fold (\\a x -> if a > x then a else x) (-10000) (ref m_arr)
    let m_buf = Gpu.from_array dev (ref m_arr)
    assert (Gpu.reduce dev (-10000) (\\a x -> if a > x then a else x) (ref m_buf) == m_exp)

    // Relaxed f32 reduce across 3 passes (65537 lanes) vs CPU reference
    let cpu_ref = Result.get (Gpu.request Gpu.CpuReference)
    let farr = Array.init 65537 (\\i -> (((i % 17) - 8) as f32) * 0.125f32)
    let fbuf_dev = Gpu.from_array dev (ref farr)
    let fbuf_cpu = Gpu.from_array (ref cpu_ref) (ref farr)
    let fred_dev = Gpu.reduce_relaxed dev 1.5f32 (\\x y -> x + y) (ref fbuf_dev)
    let fred_cpu = Gpu.reduce_relaxed (ref cpu_ref) 1.5f32 (\\x y -> x + y) (ref fbuf_cpu)
    assert (approx_eq fred_dev fred_cpu 0.01f32)

    // 3. matmul & matmul_relaxed: 0x0x0, 3x0x4 (k=0 -> zeros), non-tile-aligned boundaries around 16 and 64,
    //    1xN / Nx1, k=1000, and full-grid 1000^3 & 1024^3 exact verification (PR51)
    let z0 = Gpu.to_array (Gpu.matmul dev 0 0 0 (ref empty_buf) (ref empty_buf))
    assert (z0.length == 0)
    let zk = Gpu.to_array (Gpu.matmul dev 3 0 4 (ref empty_buf) (ref empty_buf))
    assert (zk.length == 12 && Array.forall (\\v -> v == 0) (ref zk))

    // Hand-checked tiny matrix: [[1, 2, 3], [4, 5, 6]] x [[7, 8], [9, 10], [11, 12]] = [[58, 64], [139, 154]]
    let hl = Gpu.from_array dev (ref [1, 2, 3, 4, 5, 6])
    let hr = Gpu.from_array dev (ref [7, 8, 9, 10, 11, 12])
    assert (Gpu.to_array (Gpu.matmul dev 2 3 2 (ref hl) (ref hr)) == [58, 64, 139, 154])

    let shapes_m = [1i64, 1i64, 129i64, 15i64, 16i64, 17i64, 63i64, 64i64, 65i64, 65i64, 64i64, 127i64, 128i64, 129i64, 17i64]
    let shapes_k = [1i64, 17i64, 17i64, 15i64, 16i64, 35i64, 7i64, 9i64, 15i64, 17i64, 64i64, 63i64, 16i64, 65i64, 1000i64]
    let shapes_n = [1i64, 129i64, 1i64, 15i64, 16i64, 19i64, 65i64, 64i64, 63i64, 65i64, 65i64, 129i64, 128i64, 127i64, 65i64]
    for s_idx in 0i64 ..< shapes_m.length do
        let m1 = shapes_m[s_idx]
        let k1 = shapes_k[s_idx]
        let n1 = shapes_n[s_idx]
        let la = Array.init (m1 * k1) (\\i -> ((i * 7 + 3) % 23 - 11) as i32)
        let rb2 = Array.init (k1 * n1) (\\i -> ((i * 11 + 5) % 19 - 9) as i32)
        let gl = Gpu.from_array dev (ref la)
        let gr = Gpu.from_array dev (ref rb2)
        let cl = Gpu.from_array (ref cpu_ref) (ref la)
        let cr = Gpu.from_array (ref cpu_ref) (ref rb2)
        let prod_dev = Gpu.to_array (Gpu.matmul dev m1 k1 n1 (ref gl) (ref gr))
        let prod_cpu = Gpu.to_array (Gpu.matmul (ref cpu_ref) m1 k1 n1 (ref cl) (ref cr))
        assert (prod_dev == prod_cpu)

        // Unsigned 32-bit wrapping matmul on key tile boundaries
        if s_idx == 0 || s_idx == 5 || s_idx == 8 || s_idx == 9 || s_idx == 13 then
            let ula = Array.init (m1 * k1) (\\i -> ((i * 2654435761 + 17) as i32u))
            let urb = Array.init (k1 * n1) (\\i -> ((i * 1664525 + 1013904223) as i32u))
            let ugl = Gpu.from_array dev (ref ula)
            let ugr = Gpu.from_array dev (ref urb)
            let ucl = Gpu.from_array (ref cpu_ref) (ref ula)
            let ucr = Gpu.from_array (ref cpu_ref) (ref urb)
            assert (Gpu.to_array (Gpu.matmul dev m1 k1 n1 (ref ugl) (ref ugr)) == Gpu.to_array (Gpu.matmul (ref cpu_ref) m1 k1 n1 (ref ucl) (ref ucr)))

        let fla = Array.init (m1 * k1) (\\i -> (((i * 5 + 1) % 17 - 8) as f32) * 0.25f32)
        let frb = Array.init (k1 * n1) (\\i -> (((i * 9 + 2) % 13 - 6) as f32) * 0.5f32)
        let fgl = Gpu.from_array dev (ref fla)
        let fgr = Gpu.from_array dev (ref frb)
        let fcl = Gpu.from_array (ref cpu_ref) (ref fla)
        let fcr = Gpu.from_array (ref cpu_ref) (ref frb)
        let fprod_dev = Gpu.to_array (Gpu.matmul_relaxed dev m1 k1 n1 (ref fgl) (ref fgr))
        let fprod_cpu = Gpu.to_array (Gpu.matmul_relaxed (ref cpu_ref) m1 k1 n1 (ref fcl) (ref fcr))
        assert (fprod_dev.length == fprod_cpu.length)
        for idx in 0i64 ..< fprod_dev.length do
            assert (approx_eq fprod_dev[idx] fprod_cpu[idx] 0.005f32)

    // Full-grid 1000^3 (non-multiple of 64 and 16) and 1024^3 (exact multiple) verified on every element
    // via separable exact closed form: A[i,p] = ai(i) + ap(p), B[p,j] = bp(p) + bj(j).
    if expected_backend != 0 then
        for big_n in [1000i64, 1024i64] do
            let mut s_ap = 0i32
            let mut s_bp = 0i32
            let mut s_apbp = 0i32
            for p in 0i64 ..< big_n do
                let ap = ((p % 5) - 2) as i32
                let bp = (((p % 3) - 1) * 2) as i32
                s_ap = s_ap + ap
                s_bp = s_bp + bp
                s_apbp = s_apbp + ap * bp
            let bia = Array.init (big_n * big_n) (\\idx -> (((idx / big_n) % 13) - 6 + ((idx % big_n) % 5) - 2) as i32)
            let bib = Array.init (big_n * big_n) (\\idx -> ((((idx / big_n) % 3) - 1) * 2 + ((idx % big_n) % 11) - 5) as i32)
            let bgl = Gpu.from_array dev (ref bia)
            let bgr = Gpu.from_array dev (ref bib)
            let bgc = Gpu.to_array (Gpu.matmul dev big_n big_n big_n (ref bgl) (ref bgr))
            assert (bgc.length == big_n * big_n)
            for row in 0i64 ..< big_n do
                let ai = ((row % 13) - 6) as i32
                let row_off = row * big_n
                for col in 0i64 ..< big_n do
                    let bj = ((col % 11) - 5) as i32
                    let want = (big_n as i32) * ai * bj + ai * s_bp + bj * s_ap + s_apbp
                    assert (bgc[row_off + col] == want)
            let bfa = Array.init (big_n * big_n) (\\idx -> (bia[idx] as f32))
            let bfb = Array.init (big_n * big_n) (\\idx -> (bib[idx] as f32))
            let bfgl = Gpu.from_array dev (ref bfa)
            let bfgr = Gpu.from_array dev (ref bfb)
            let bfgc = Gpu.to_array (Gpu.matmul_relaxed dev big_n big_n big_n (ref bfgl) (ref bfgr))
            assert (bfgc.length == big_n * big_n)
            for row in 0i64 ..< big_n do
                let ai = ((row % 13) - 6) as i32
                let row_off = row * big_n
                for col in 0i64 ..< big_n do
                    let bj = ((col % 11) - 5) as i32
                    let want = ((big_n as i32) * ai * bj + ai * s_bp + bj * s_ap + s_apbp) as f32
                    assert (approx_eq bfgc[row_off + col] want 1.0f32)

def main :: [string] -> i32
fn main args =
    // Cuda and Metal always return Error Unavailable
    assert (Result.is_err (ref (Gpu.request Gpu.Cuda)))
    assert (Result.is_err (ref (Gpu.request Gpu.Metal)))

    if args.length == 0 || args[0] == "cpu" then
        let dev = Result.get (Gpu.request Gpu.CpuReference)
        check_ops (ref dev) 0
        0
    elif args[0] == "vulkan" then
        match Gpu.request Gpu.Vulkan with
        | Result.Ok dev ->
            check_ops (ref dev) 2
            20
        | Result.Error _ -> 10
    elif args[0] == "webgpu" then
        match Gpu.request Gpu.WebGpu with
        | Result.Ok dev ->
            check_ops (ref dev) 1
            21
        | Result.Error _ -> 11
    elif args[0] == "auto" then
        let dev = Result.get (Gpu.request Gpu.Auto)
        check_ops (ref dev) 0
        // Small 8x8x8 matmul_relaxed should stay on CPU when TSUZURI_GPU_AUTO_MIN_WORK is unset
        let s_a = Gpu.from_array (ref dev) (ref (Array.init 64 (\\_ -> 1.0f32)))
        let s_b = Gpu.from_array (ref dev) (ref (Array.init 64 (\\_ -> 2.0f32)))
        let _s_c = Gpu.matmul_relaxed (ref dev) 8 8 8 (ref s_a) (ref s_b)
        let small_backend = match Gpu.last_backend () with
            | Gpu.Vulkan -> 2
            | _ -> 0
        // Large 1024x1024x1024 matmul_relaxed (~2.15e9 ops -> 64.4 ms CPU estimate > 37 ms cold start)
        // selects Vulkan automatically on unified-memory integrated GPUs!
        let n = 1024i64
        let l_a = Gpu.from_array (ref dev) (ref (Array.init (n * n) (\\i -> ((i % 7) as f32) * 0.25f32)))
        let l_b = Gpu.from_array (ref dev) (ref (Array.init (n * n) (\\i -> ((i % 5) as f32) * 0.5f32)))
        let l_c = Gpu.to_array (Gpu.matmul_relaxed (ref dev) n n n (ref l_a) (ref l_b))
        assert (l_c.length == n * n)
        let large_backend = match Gpu.last_backend () with
            | Gpu.Vulkan -> 2
            | _ -> 0
        small_backend * 10 + large_backend
    else
        1
`;

const I64_VULKAN_PROGRAM = `
def main :: unit -> i32
fn main _unit =
    match Gpu.request Gpu.Vulkan with
    | Result.Error _ -> 10
    | Result.Ok dev ->
        let cpu = Result.get (Gpu.request Gpu.CpuReference)
        let a = Array.init 513 (\\i -> (i * 1000000000i64) - 200000000000i64)
        let b = Array.init 513 (\\i -> (i * 300000000i64) + 7i64)
        let ga = Gpu.from_array (ref dev) (ref a)
        let gb = Gpu.from_array (ref dev) (ref b)
        let ca = Gpu.from_array (ref cpu) (ref a)
        let cb = Gpu.from_array (ref cpu) (ref b)
        let gm = Gpu.to_array (Gpu.map2 (ref dev) (\\x y -> x + y * 3i64) (ref ga) (ref gb))
        let cm = Gpu.to_array (Gpu.map2 (ref cpu) (\\x y -> x + y * 3i64) (ref ca) (ref cb))
        assert (gm == cm)
        let gr = Gpu.reduce (ref dev) 99i64 (\\x y -> x + y) (ref ga)
        let cr = Gpu.reduce (ref cpu) 99i64 (\\x y -> x + y) (ref ca)
        assert (gr == cr)
        let shapes_m = [1i64, 19i64, 63i64, 64i64, 65i64, 129i64]
        let shapes_k = [1i64, 7i64, 8i64, 9i64, 17i64, 65i64]
        let shapes_n = [1i64, 21i64, 65i64, 64i64, 63i64, 127i64]
        for s_idx in 0i64 ..< shapes_m.length do
            let mm = shapes_m[s_idx]
            let kk = shapes_k[s_idx]
            let nn = shapes_n[s_idx]
            let ma = Array.init (mm * kk) (\\i -> ((i % 17) - 8) * 100000000i64)
            let mb = Array.init (kk * nn) (\\i -> ((i % 13) - 6) * 100000000i64)
            let gma = Gpu.from_array (ref dev) (ref ma)
            let gmb = Gpu.from_array (ref dev) (ref mb)
            let cma = Gpu.from_array (ref cpu) (ref ma)
            let cmb = Gpu.from_array (ref cpu) (ref mb)
            assert (Gpu.to_array (Gpu.matmul (ref dev) mm kk nn (ref gma) (ref gmb)) == Gpu.to_array (Gpu.matmul (ref cpu) mm kk nn (ref cma) (ref cmb)))
            let uma = Array.init (mm * kk) (\\i -> ((i * 6364136223846793005i64 + 17i64) as i64u))
            let umb = Array.init (kk * nn) (\\i -> ((i * 2862933555777941757i64 + 31i64) as i64u))
            let ugma = Gpu.from_array (ref dev) (ref uma)
            let ugmb = Gpu.from_array (ref dev) (ref umb)
            let ucma = Gpu.from_array (ref cpu) (ref uma)
            let ucmb = Gpu.from_array (ref cpu) (ref umb)
            assert (Gpu.to_array (Gpu.matmul (ref dev) mm kk nn (ref ugma) (ref ugmb)) == Gpu.to_array (Gpu.matmul (ref cpu) mm kk nn (ref ucma) (ref ucmb)))
        20
`;

const F16_WEBGPU_PROGRAM = `
def main :: unit -> i32
fn main _unit =
    match Gpu.request Gpu.WebGpu with
    | Result.Error _ -> 11
    | Result.Ok dev ->
        let cpu = Result.get (Gpu.request Gpu.CpuReference)
        let a = Array.init 300 (\\i -> ((i % 11) - 5) as f16)
        let b = Array.init 300 (\\i -> ((i % 7) - 3) as f16)
        let ga = Gpu.from_array (ref dev) (ref a)
        let gb = Gpu.from_array (ref dev) (ref b)
        let ca = Gpu.from_array (ref cpu) (ref a)
        let cb = Gpu.from_array (ref cpu) (ref b)
        let gm = Gpu.to_array (Gpu.map2_relaxed (ref dev) (\\x y -> x + y) (ref ga) (ref gb))
        let cm = Gpu.to_array (Gpu.map2_relaxed (ref cpu) (\\x y -> x + y) (ref ca) (ref cb))
        assert (gm == cm)
        let gr = Gpu.reduce_relaxed (ref dev) (0 as f16) (\\x y -> x + y) (ref ga)
        let cr = Gpu.reduce_relaxed (ref cpu) (0 as f16) (\\x y -> x + y) (ref ca)
        let diff = (gr as f32) - (cr as f32)
        assert ((if diff >= 0.0f32 then diff else -diff) <= 0.25f32)
        let h_m = [1i64, 17i64, 63i64, 64i64, 65i64]
        let h_k = [1i64, 19i64, 17i64, 16i64, 65i64]
        let h_n = [1i64, 15i64, 65i64, 64i64, 63i64]
        for s_idx in 0i64 ..< h_m.length do
            let mm = h_m[s_idx]
            let kk = h_k[s_idx]
            let nn = h_n[s_idx]
            let ma = Array.init (mm * kk) (\\i -> ((i % 5) - 2) as f16)
            let mb = Array.init (kk * nn) (\\i -> ((i % 5) - 2) as f16)
            let gma = Gpu.from_array (ref dev) (ref ma)
            let gmb = Gpu.from_array (ref dev) (ref mb)
            let cma = Gpu.from_array (ref cpu) (ref ma)
            let cmb = Gpu.from_array (ref cpu) (ref mb)
            assert (Gpu.to_array (Gpu.matmul_relaxed (ref dev) mm kk nn (ref gma) (ref gmb)) == Gpu.to_array (Gpu.matmul_relaxed (ref cpu) mm kk nn (ref cma) (ref cmb)))
        21
`;

const STRICT_F32_PROGRAM = `
def check_strict_f32_matmul :: ref Gpu.Device -> unit
fn check_strict_f32_matmul dev =
    let cpu = Result.get (Gpu.request Gpu.CpuReference)
    // 1. NoContraction discriminator: -(1 + 2^-11) * 1 + (1 + 2^-12)^2
    //    Exact FMA gives +2^-24 (~5.96e-8); strict round-then-add gives +0.0f32!
    let a0 = -2049.0f32 / 2048.0f32
    let a1 = 4097.0f32 / 4096.0f32
    let lhs = Gpu.from_array dev (ref [a0, a1])
    let rhs = Gpu.from_array dev (ref [1.0f32, a1])
    let nc = Gpu.to_array (Gpu.matmul dev 1 2 1 (ref lhs) (ref rhs))
    assert (nc[0] == 0.0f32 && !(Math.signbit nc[0]))

    // 2. Inf, NaN, and signed-zero preservation across strict map2 / reduce / matmul
    let pos_inf = 1.0f32 / 0.0f32
    let neg_inf = -1.0f32 / 0.0f32
    let qnan = 0.0f32 / 0.0f32
    let neg_zero = -0.0f32
    let sp_l = Gpu.from_array dev (ref [pos_inf, 1.0f32, neg_inf, 0.0f32, qnan, 1.0f32])
    let sp_r = Gpu.from_array dev (ref [2.0f32, 3.0f32])
    let sp_out = Gpu.to_array (Gpu.matmul dev 3 2 1 (ref sp_l) (ref sp_r))
    assert (Math.is_infinite sp_out[0] && sp_out[0] > 0.0f32)
    assert (Math.is_infinite sp_out[1] && sp_out[1] < 0.0f32)
    assert (Math.is_nan sp_out[2])

    let nz_buf = Gpu.from_array dev (ref [neg_zero, neg_zero])
    let nz_map = Gpu.to_array (Gpu.map2 dev (\\x y -> x + y) (ref nz_buf) (ref nz_buf))
    assert (nz_map[0] == 0.0f32 && Math.signbit nz_map[0])
    let nz_red = Gpu.reduce dev neg_zero (\\x y -> x + y) (ref nz_buf)
    assert (nz_red == 0.0f32 && Math.signbit nz_red)

    // 3. Subnormal, overflow, signed-zero products, and non-associative boundary shapes (19x35x21, 65x65x63)
    //    match CpuReference bit-for-bit
    let subnormal = 1.40129846e-45f32
    let huge = 3.0e38f32
    let edge_l = Gpu.from_array dev (ref [subnormal, 0.0f32, -0.0f32, 0.0f32, huge, huge])
    let edge_r = Gpu.from_array dev (ref [1.0f32, 1.0f32])
    let edge_out = Gpu.to_array (Gpu.matmul dev 3 2 1 (ref edge_l) (ref edge_r))
    let edge_cl = Gpu.from_array (ref cpu) (ref [subnormal, 0.0f32, -0.0f32, 0.0f32, huge, huge])
    let edge_cr = Gpu.from_array (ref cpu) (ref [1.0f32, 1.0f32])
    let edge_ref = Gpu.to_array (Gpu.matmul (ref cpu) 3 2 1 (ref edge_cl) (ref edge_cr))
    for idx in 0i64 ..< 3i64 do
        assert (edge_out[idx] == edge_ref[idx] && Math.signbit edge_out[idx] == Math.signbit edge_ref[idx])

    let sm = [19i64, 65i64]
    let sk = [35i64, 65i64]
    let sn = [21i64, 63i64]
    for s_idx in 0i64 ..< sm.length do
        let mm = sm[s_idx]
        let kk = sk[s_idx]
        let nn = sn[s_idx]
        let ma = Array.init (mm * kk) (\\i ->
            if i % 5 == 0 then 1000000.0f32
            elif i % 5 == 1 then -1000000.0f32
            else (((i * 7 + 3) % 19 - 9) as f32) * 0.125f32)
        let mb = Array.init (kk * nn) (\\i -> (((i * 11 + 5) % 17 - 8) as f32) * 0.25f32 + 1.0f32)
        let gma = Gpu.from_array dev (ref ma)
        let gmb = Gpu.from_array dev (ref mb)
        let cma = Gpu.from_array (ref cpu) (ref ma)
        let cmb = Gpu.from_array (ref cpu) (ref mb)
        let gprod = Gpu.to_array (Gpu.matmul dev mm kk nn (ref gma) (ref gmb))
        let cprod = Gpu.to_array (Gpu.matmul (ref cpu) mm kk nn (ref cma) (ref cmb))
        assert (gprod.length == cprod.length)
        for idx in 0i64 ..< gprod.length do
            assert (gprod[idx] == cprod[idx] && Math.signbit gprod[idx] == Math.signbit cprod[idx])

def main :: unit -> i32
fn main _unit =
    let cpu = Result.get (Gpu.request Gpu.CpuReference)
    check_strict_f32_matmul (ref cpu)
    let auto_dev = Result.get (Gpu.request Gpu.Auto)
    check_strict_f32_matmul (ref auto_dev)
    match Gpu.request Gpu.Vulkan with
    | Result.Error _ ->
        let stayed_cpu = match Gpu.last_backend () with
            | Gpu.CpuReference -> true
            | _ -> false
        assert stayed_cpu
        10
    | Result.Ok vk ->
        check_strict_f32_matmul (ref vk)
        20
`;

const WASM_WEBGPU_PROGRAM = `
export def run_all :: i32 -> i32
fn run_all x =
    let dev = Result.get (Gpu.request Gpu.Auto)
    let a = Gpu.from_array (ref dev) (ref [1, 2, 3, 4])
    let b = Gpu.from_array (ref dev) (ref [5, 6, 7, 8])
    let s = Gpu.map2 (ref dev) (\\u v -> u + v) (ref a) (ref b)
    let r = Gpu.reduce (ref dev) 0 (\\u v -> u + v) (ref s)
    let p = Gpu.to_array (Gpu.matmul (ref dev) 2 2 2 (ref a) (ref b))
    let wi = Gpu.to_array (Gpu.init (ref dev) 4 (\\_ -> 7i32u))
    assert (wi == [7i32u, 7i32u, 7i32u, 7i32u])
    let wl = Gpu.to_array (Gpu.map2 (ref dev) (\\_ v -> v) (ref a) (ref b))
    assert (wl == [5, 6, 7, 8])
    assert (Result.is_err (ref (Gpu.request Gpu.Vulkan)))
    r + p[0] + p[3] + x
`;

try {
  let checks = 0;
  const notes = [];

  // PR49: prime the scratch cache with `check` so every E2E build exercises the warm std-summary
  // path (`std-summary-reduced`) that users hit by default.
  {
    const primeDir = join(scratch, "prime");
    mkdirSync(primeDir, { recursive: true });
    writeFileSync(join(primeDir, "Main.tz"), CORE_PROGRAM);
    run(compiler, ["check", primeDir, "--no-server"]);
  }

  for (const opt of ["-O0", "-O3"]) {
    const dir = join(scratch, `core${opt}`);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "Main.tz"), CORE_PROGRAM);
    const bin = join(dir, `core${exeSuffix}`);
    const buildRes = run(compiler, ["build", dir, opt, "--no-server", "-o", bin], {
      env: { TSUZURI_TIME_PASSES: "1" },
    });
    assert.match(buildRes.stderr, /"name":"std-summary-reduced"/, `gpu_ops core${opt}: expected warm std-summary-reduced build`);

    // 1. CpuReference
    run(bin, ["cpu"]);
    checks++;

    // 2. Vulkan (real device if present)
    const vkRes = run(bin, ["vulkan"], { expectOk: false });
    assert.ok(vkRes.status === 20 || vkRes.status === 10, `unexpected vulkan status ${vkRes.status}: ${vkRes.stderr}`);
    if (vkRes.status === 20) {
      if (opt === "-O3") notes.push("Vulkan dispatch verified");
      // Auto mode: small stays on CPU (0), large 1024^3 matmul offloads to Vulkan (2) -> exit 2 on integrated unified-memory GPUs (or 0 on discrete/software)
      const autoRes = run(bin, ["auto"], { expectOk: false });
      assert.ok(autoRes.status === 2 || autoRes.status === 0, `unexpected auto status ${autoRes.status}: ${autoRes.stderr}`);
      if (autoRes.status === 2 && opt === "-O3") notes.push("Auto matmul 1024^3 selected Vulkan");
      // Auto with TSUZURI_GPU_AUTO_MIN_WORK=0 forces Vulkan on both small & large when unified-memory GPU is present
      const forcedRes = run(bin, ["auto"], { env: { TSUZURI_GPU_AUTO_MIN_WORK: "0" }, expectOk: false });
      assert.ok(forcedRes.status === 22 || forcedRes.status === 0, `unexpected forced auto status ${forcedRes.status}`);
    } else if (opt === "-O3") {
      notes.push("Vulkan unavailable on host");
    }
    checks++;

    // 3. WebGPU (real wgpu-native if present)
    const wgpuLib = findWebGpuLib();
    if (wgpuLib) {
      const wgRes = run(bin, ["webgpu"], { env: { TSUZURI_WEBGPU_LIBRARY: wgpuLib }, expectOk: false });
      assert.ok(wgRes.status === 21 || wgRes.status === 11, `unexpected webgpu status ${wgRes.status}: ${wgRes.stderr}`);
      if (wgRes.status === 21 && opt === "-O3") notes.push("WebGPU dispatch verified");
      checks++;
    }
  }

  // 4. Vulkan 64-bit integer kernels (`i64` map2, reduce, matmul)
  {
    const dir = join(scratch, "vk64");
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "Main.tz"), I64_VULKAN_PROGRAM);
    const bin = join(dir, `vk64${exeSuffix}`);
    run(compiler, ["build", dir, "-O3", "-o", bin]);
    const res = run(bin, [], { expectOk: false });
    assert.ok(res.status === 20 || res.status === 10, `unexpected vk64 status ${res.status}: ${res.stderr}`);
    if (res.status === 20) notes.push("Vulkan i64 map2/reduce/matmul verified");
    checks++;
  }

  // 4b. Strict f32 numerical guarantees (`NoContraction`, `Inf`/`NaN`, `-0.0`, bit-exact vs CpuReference) at -O0 and -O3
  for (const opt of ["-O0", "-O3"]) {
    const dir = join(scratch, `vkstrictf32${opt}`);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "Main.tz"), STRICT_F32_PROGRAM);
    const bin = join(dir, `vkstrictf32${exeSuffix}`);
    run(compiler, ["build", dir, opt, "-o", bin]);
    const res = run(bin, [], { expectOk: false });
    assert.ok(res.status === 20 || res.status === 10, `unexpected vkstrictf32 status ${res.status}: ${res.stderr}`);
    if (res.status === 20 && opt === "-O3") notes.push("Vulkan strict f32 NoContraction/Inf/NaN/-0.0 verified");
    checks++;
  }

  // 5. WebGPU f16 (`shader-f16`) map2_relaxed, reduce_relaxed, matmul_relaxed
  {
    const wgpuLib = findWebGpuLib();
    if (wgpuLib) {
      const dir = join(scratch, "wgpuf16");
      mkdirSync(dir, { recursive: true });
      writeFileSync(join(dir, "Main.tz"), F16_WEBGPU_PROGRAM);
      const bin = join(dir, `wgpuf16${exeSuffix}`);
      run(compiler, ["build", dir, "-O3", "-o", bin]);
      const res = run(bin, [], { env: { TSUZURI_WEBGPU_LIBRARY: wgpuLib }, expectOk: false });
      assert.ok(res.status === 21 || res.status === 11, `unexpected wgpuf16 status ${res.status}: ${res.stderr}`);
      if (res.status === 21) notes.push("WebGPU f16 map2/reduce/matmul verified");
      checks++;
    }
  }

  // 6. Trap checks on invalid buffer shapes
  for (const [label, body] of [
    ["map2 mismatch", "let dev = Result.get (Gpu.request Gpu.CpuReference)\nlet a = Gpu.from_array (ref dev) (ref [1, 2])\nlet b = Gpu.from_array (ref dev) (ref [1, 2, 3])\nlet _ = Gpu.map2 (ref dev) (\\x y -> x + y) (ref a) (ref b)\n0"],
    ["matmul mismatch", "let dev = Result.get (Gpu.request Gpu.CpuReference)\nlet a = Gpu.from_array (ref dev) (ref [1, 2, 3, 4])\nlet b = Gpu.from_array (ref dev) (ref [1, 2, 3])\nlet _ = Gpu.matmul (ref dev) 2 2 2 (ref a) (ref b)\n0"],
  ]) {
    const dir = join(scratch, label.replace(/\s+/g, "_"));
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "Main.tz"), `def main :: unit -> i32\nfn main _unit =\n    ${body.replace(/\n/g, "\n    ")}\n`);
    const bin = join(dir, `trap${exeSuffix}`);
    run(compiler, ["build", dir, "-o", bin]);
    const res = run(bin, [], { expectOk: false });
    assert.notEqual(res.status, 0, `${label} must trap`);
    checks++;
  }

  // 7. WASM default (zero GPU imports, Auto runs CPU reference) & --wasm-feature webgpu imports
  {
    const dir = join(scratch, "wasm_ops");
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "Main.tz"), WASM_WEBGPU_PROGRAM);
    const wasmDefault = join(dir, "default.wasm");
    run(compiler, ["build", dir, "--target", "wasm32", "-O3", "-o", wasmDefault]);
    const modDefault = new WebAssembly.Module(readFileSync(wasmDefault));
    assert.deepEqual(WebAssembly.Module.imports(modDefault), []);
    const inst = new WebAssembly.Instance(modDefault);
    // s = [6, 8, 10, 12] -> r = 36; p = [[19, 22], [43, 50]] -> p[0]=19, p[3]=50 -> 36 + 19 + 50 = 105
    assert.equal(inst.exports.tz_run_all(0), 105);
    checks++;

    // Now reference WebGpu explicitly with --wasm-feature webgpu and verify imports
    const wgpuWasmSrc = `
export def run_wgpu :: i32 -> i32
fn run_wgpu z =
    match Gpu.request Gpu.WebGpu with
    | Result.Error _ -> -1
    | Result.Ok dev ->
        let a = Gpu.from_array (ref dev) (ref [1, 2, 3, 4])
        let b = Gpu.from_array (ref dev) (ref [5, 6, 7, 8])
        let s = Gpu.map2 (ref dev) (\\x y -> x + y) (ref a) (ref b)
        let r = Gpu.reduce (ref dev) 0 (\\x y -> x + y) (ref s)
        let p = Gpu.to_array (Gpu.matmul (ref dev) 2 2 2 (ref a) (ref b))
        r + p[0] + z
`;
    writeFileSync(join(dir, "Main.tz"), wgpuWasmSrc);
    const wasmWebGpu = join(dir, "webgpu.wasm");
    run(compiler, ["build", dir, "--target", "wasm32", "--wasm-feature", "webgpu", "-O3", "-o", wasmWebGpu]);
    const imports = WebAssembly.Module.imports(new WebAssembly.Module(readFileSync(wasmWebGpu)))
      .map(e => `${e.module}.${e.name}`)
      .sort();
    assert.deepEqual(imports, [
      "tsuzuri_gpu.open",
      "tsuzuri_gpu.run_map2",
      "tsuzuri_gpu.run_matmul",
      "tsuzuri_gpu.run_reduce",
    ]);
    checks++;
  }

  console.log(`GPU Phase 4 ops: ${checks} checks passed (${notes.join("; ")})`);
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
