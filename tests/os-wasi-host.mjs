// Runs a WASI command module for tests/os.mjs: node os-wasi-host.mjs <module.wasm> <preopen name> <preopen directory> [arguments...]
// The environment is taken from TZ_WASI_ENV (a JSON object), and standard input, output, and error are the process's own.
import { openSync, readFileSync } from "node:fs";
import { WASI } from "node:wasi";

const [module, name, directory, ...args] = process.argv.slice(2);
const options = {
  version: "preview1",
  args: [module, ...args],
  env: JSON.parse(process.env.TZ_WASI_ENV ?? "{}"),
  preopens: { [name]: directory },
};
if (process.env.TZ_WASI_CLOSE_STDOUT === "1") {
  options.stdout = openSync(process.platform === "win32" ? "NUL" : "/dev/null", "w");
}
const wasi = new WASI(options);
const imports = wasi.getImportObject();
if (process.env.TZ_WASI_CLOSE_STDOUT === "1") {
  const base = imports.wasi_snapshot_preview1;
  let closed = false;
  const ensureClosed = () => {
    if (!closed) {
      closed = true;
      base.fd_close(1);
    }
  };
  imports.wasi_snapshot_preview1 = {
    ...base,
    fd_fdstat_get(fd, buf) {
      ensureClosed();
      return base.fd_fdstat_get(fd, buf);
    },
    fd_write(fd, iovs, iovsLen, nwritten) {
      ensureClosed();
      return base.fd_write(fd, iovs, iovsLen, nwritten);
    },
  };
}
const compiled = await WebAssembly.compile(readFileSync(module));
const instance = await WebAssembly.instantiate(compiled, imports);
process.exitCode = wasi.start(instance) ?? 0;
