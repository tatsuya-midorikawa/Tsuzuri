// Shared std-and-runtime cache helpers for Tsuzuri build benchmarks (PX05).
// A "std-warm" cache holds only the cache root marker `.tsuzuri-cache`, `runtime/`, `tools/`,
// and `frontend/std-*.tzs` primed by building the measured program into a throwaway cache, with
// no project entries (`units/`, `thinlto/`, `inputs/`, whole-build entries, or `frontend/{p,m,s}-*`).

import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readdirSync, rmSync } from "node:fs";
import { platform } from "node:os";
import { join } from "node:path";

const exeSuffix = platform() === "win32" ? ".exe" : "";
const STD_SUMMARY_RE = /^std-.*\.tzs$/;
let primeSequence = 0;

export function listRuntimeEntries(cacheDir) {
  const dir = join(cacheDir, "runtime");
  if (!existsSync(dir)) return new Set();
  return new Set(readdirSync(dir));
}

export function listStdSummaries(cacheDir) {
  const dir = join(cacheDir, "frontend");
  if (!existsSync(dir)) return new Set();
  return new Set(readdirSync(dir).filter((name) => STD_SUMMARY_RE.test(name)));
}

/**
 * Copies only `.tsuzuri-cache`, `runtime/` (rejecting `.lock-*`), `tools/`, and
 * `frontend/std-*.tzs` from `src` into `dst`, preserving any existing entries in `dst`.
 * Returns the snapshot of `dst`'s `runtime/` entries and `frontend/std-*.tzs` names.
 */
export function mergeStdCache(src, dst) {
  const marker = join(src, ".tsuzuri-cache");
  if (!existsSync(marker)) {
    throw new Error(`missing cache root marker .tsuzuri-cache in ${src}`);
  }
  const srcRuntime = join(src, "runtime");
  let runtimeEntries = null;
  if (existsSync(srcRuntime)) {
    runtimeEntries = readdirSync(srcRuntime);
    const locks = runtimeEntries.filter((name) => name.startsWith(".lock-")).sort();
    if (locks.length > 0) {
      throw new Error(`refusing to copy runtime cache with lock file(s) (GA18): ${locks.join(", ")} in ${srcRuntime}`);
    }
  }

  mkdirSync(dst, { recursive: true });
  cpSync(marker, join(dst, ".tsuzuri-cache"));

  if (runtimeEntries !== null) {
    const dstRuntime = join(dst, "runtime");
    mkdirSync(dstRuntime, { recursive: true });
    for (const name of runtimeEntries) {
      cpSync(join(srcRuntime, name), join(dstRuntime, name), { recursive: true });
    }
  }

  const srcTools = join(src, "tools");
  if (existsSync(srcTools)) {
    cpSync(srcTools, join(dst, "tools"), { recursive: true });
  }

  const srcFrontend = join(src, "frontend");
  if (existsSync(srcFrontend)) {
    const stdFiles = readdirSync(srcFrontend, { withFileTypes: true })
      .filter((entry) => entry.isFile() && STD_SUMMARY_RE.test(entry.name));
    if (stdFiles.length > 0) {
      const dstFrontend = join(dst, "frontend");
      mkdirSync(dstFrontend, { recursive: true });
      for (const entry of stdFiles) {
        cpSync(join(srcFrontend, entry.name), join(dstFrontend, entry.name));
      }
    }
  }

  return {
    runtime: listRuntimeEntries(dst),
    stdSummaries: listStdSummaries(dst),
  };
}

/**
 * Builds `project` with `args` into a fresh throwaway cache under `work`, merges only
 * `.tsuzuri-cache`, `runtime/`, `tools/`, and `frontend/std-*.tzs` into `base`, and
 * removes the throwaway cache directory.
 */
export function primeStdCache({ compiler, base, project, args, env = process.env, work, cwd }) {
  const primeDir = join(work, `tz-prime-${++primeSequence}`);
  const primeCache = join(primeDir, "cache");
  const isWasm = args.includes("wasm32");
  const primeOut = join(primeDir, isWasm ? "prime.wasm" : `prime${exeSuffix}`);
  mkdirSync(primeDir, { recursive: true });
  const cmdArgs = ["build", project, ...args, "-o", primeOut];
  try {
    const child = spawnSync(compiler, cmdArgs, {
      cwd,
      env: { ...env, LC_ALL: "C", TSUZURI_CACHE_DIR: primeCache },
      encoding: "utf8",
      timeout: 600_000,
      maxBuffer: 256 * 1024 * 1024,
    });
    if (child.error) {
      throw new Error(`primeStdCache: ${compiler} ${cmdArgs.join(" ")}: ${child.error.message}`, { cause: child.error });
    }
    if (child.status !== 0) {
      throw Object.assign(
        new Error(`primeStdCache: ${compiler} ${cmdArgs.join(" ")} exited with ${child.status ?? child.signal}:\n${child.stdout}${child.stderr}`),
        { status: child.status, signal: child.signal, stdout: child.stdout, stderr: child.stderr },
      );
    }
    if (/cache disabled/i.test(child.stderr ?? "")) {
      throw new Error(`primeStdCache: cache was disabled while priming ${project}:\n${child.stderr}`);
    }
    return mergeStdCache(primeCache, base);
  } finally {
    rmSync(primeDir, { recursive: true, force: true });
  }
}

/**
 * Copies only `.tsuzuri-cache`, `runtime/`, `tools/`, and `frontend/std-*.tzs` from `base`
 * into a fresh `dst` directory and returns the snapshot of `dst/runtime/` and `dst/frontend/std-*.tzs`.
 */
export function copyStdCache(base, dst) {
  rmSync(dst, { recursive: true, force: true });
  return mergeStdCache(base, dst);
}

/**
 * Verifies after a timed std-warm build that cache warnings did not occur and that neither
 * `dst/runtime/` entries nor `dst/frontend/std-*.tzs` entries changed during the build.
 */
export function checkStdCacheBuild({ stderr, dst, snapshot, label = "std-warm build" }) {
  const errText = stderr ?? "";
  if (/cache disabled/i.test(errText)) {
    throw new Error(`${label}: stderr reported cache disabled:\n${errText}`);
  }

  const afterRuntime = listRuntimeEntries(dst);
  const addedRuntime = [...afterRuntime].filter((name) => !snapshot.runtime.has(name)).sort();
  const removedRuntime = [...snapshot.runtime].filter((name) => !afterRuntime.has(name)).sort();
  if (addedRuntime.length > 0 || removedRuntime.length > 0) {
    throw new Error(
      `${label}: runtime/ entries changed during build (before=${snapshot.runtime.size}, after=${afterRuntime.size}, added=[${addedRuntime.join(", ")}], removed=[${removedRuntime.join(", ")}])`,
    );
  }

  const afterStd = listStdSummaries(dst);
  const addedStd = [...afterStd].filter((name) => !snapshot.stdSummaries.has(name)).sort();
  const removedStd = [...snapshot.stdSummaries].filter((name) => !afterStd.has(name)).sort();
  if (addedStd.length > 0 || removedStd.length > 0) {
    throw new Error(
      `${label}: frontend/std-*.tzs entries changed during build (before=${snapshot.stdSummaries.size}, after=${afterStd.size}, added=[${addedStd.join(", ")}], removed=[${removedStd.join(", ")}])`,
    );
  }
}
