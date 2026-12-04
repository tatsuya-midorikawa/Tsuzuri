// Optional integration test against a real Microsoft.Windows.SDK.Win32Metadata
// `Windows.Win32.winmd` (not committed to the repository due to Windows SDK license).
//
// Usage:
//   node tests/bindgen_winmd.mjs <path/to/tsuzuri> <path/to/Windows.Win32.winmd>
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { spawnSync } from "node:child_process";

const compiler = resolve(process.argv[2] ?? "target/debug/tsuzuri");
const winmdArg = process.argv[3];
if (!winmdArg) {
  console.log("bindgen_winmd: skipped (pass path to Windows.Win32.winmd as 2nd argument)");
  process.exit(0);
}
const winmdPath = resolve(winmdArg);
const winmdBytes = readFileSync(winmdPath);
const winmdSha256 = createHash("sha256").update(winmdBytes).digest("hex");

function run(program, args, expectZero = true) {
  const result = spawnSync(program, args, { encoding: "utf8", timeout: 120_000, maxBuffer: 16 * 1024 * 1024 });
  assert.ifError(result.error);
  if (expectZero) {
    assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  }
  return result;
}

const directory = mkdtempSync(join(tmpdir(), "tsuzuri-bindgen-winmd-"));
try {
  const apiPath = join(directory, "api.txt");
  writeFileSync(apiPath, [
    "RegisterClassExW",
    "CreateWindowExW",
    "DefWindowProcW",
    "GetMessageW",
    "TranslateMessage",
    "DispatchMessageW",
    "PostQuitMessage",
    "DestroyWindow",
    "SetTimer",
    "GetModuleHandleW",
    "WM_*",
    "",
  ].join("\n"));

  const appDir = join(directory, "app");
  const win32Dir = join(appDir, "Win32");
  mkdirSync(appDir, { recursive: true });

  const gen = run(compiler, ["bindgen", "--winmd", winmdPath, "--api", apiPath, "-o", win32Dir]);
  const skippedLines = gen.stderr.split(/\r?\n/).filter((l) => l.includes("warning[W2002]"));

  // Count generated files and declarations.
  let fileCount = 0;
  let externCount = 0;
  let constCount = 0;
  function walk(dir) {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const full = join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.name.endsWith(".tz")) {
        fileCount++;
        const text = readFileSync(full, "utf8");
        assert.ok(!/^@trusted\b/m.test(text), `generated file must not mark declarations @trusted: ${full}`);
        externCount += (text.match(/^extern /gm) ?? []).length;
        constCount += (text.match(/^const /gm) ?? []).length;
      }
    }
  }
  walk(win32Dir);
  assert.ok(fileCount > 0, "expected generated .tz modules");
  assert.ok(externCount >= 10, `expected >= 10 extern declarations, got ${externCount}`);
  assert.ok(constCount >= 100, `expected >= 100 WM_* constants, got ${constCount}`);

  // Write a real Win32 GUI program that registers a class, creates a window, starts a 20ms timer
  // whose callback calls PostQuitMessage, pumps GetMessageW until WM_QUIT (0), fails on API
  // errors, destroys the window, and exits 0.
  writeFileSync(join(appDir, "Main.tz"), [
    "def wnd_proc :: Win32::Foundation.HWND -> i32u -> i64u -> i64 -> i64",
    "fn wnd_proc hwnd msg wp lp =",
    "    if msg == Win32::UI::WindowsAndMessaging.WM_DESTROY then",
    "        Win32::UI::WindowsAndMessaging.post_quit_message 0i32",
    "        0i64",
    "    else",
    "        Win32::UI::WindowsAndMessaging.def_window_proc_w hwnd msg wp lp",
    "",
    "def on_timer :: Win32::Foundation.HWND -> i32u -> i64u -> i32u -> unit",
    "fn on_timer _h _m _id _t = Win32::UI::WindowsAndMessaging.post_quit_message 0i32",
    "",
    "def main :: unit -> i32 = \\() ->",
    "    let cls = ZString.literal \"TsuzuriW27TestClass\"",
    "    let title = ZString.literal \"Tsuzuri W27\"",
    "    let wc = Win32::UI::WindowsAndMessaging.WNDCLASSEXW {",
    "        cb_size: 80i32u,",
    "        style: 0i32u,",
    "        lpfn_wnd_proc: FnPtr.of wnd_proc,",
    "        cb_cls_extra: 0i32,",
    "        cb_wnd_extra: 0i32,",
    "        h_instance: Maybe.None,",
    "        h_icon: Maybe.None,",
    "        h_cursor: Maybe.None,",
    "        hbr_background: Maybe.None,",
    "        lpsz_menu_name: Maybe.None,",
    "        lpsz_class_name: Maybe.Some (ref cls),",
    "        h_icon_sm: Maybe.None",
    "    }",
    "    let (atom, _err1) = Win32::UI::WindowsAndMessaging.register_class_ex_w (ref wc)",
    "    if atom == 0i16u then",
    "        1i32",
    "    else",
    "        let (hwnd, _err2) = Win32::UI::WindowsAndMessaging.create_window_ex_w 0i32u (Maybe.Some (ref cls)) (Maybe.Some (ref title)) 0i32u 0i32 0i32 100i32 100i32 Maybe.None Maybe.None Maybe.None 0i64",
    "        let (tid, _err3) = Win32::UI::WindowsAndMessaging.set_timer (Maybe.Some hwnd) 1i64u 20i32u on_timer",
    "        if tid == 0i64u then",
    "            let _ = Win32::UI::WindowsAndMessaging.destroy_window hwnd",
    "            2i32",
    "        else",
    "            let mut msg = Win32::UI::WindowsAndMessaging.MSG {",
    "                hwnd: Maybe.None,",
    "                message: 0i32u,",
    "                w_param: 0i64u,",
    "                l_param: 0i64,",
    "                time: 0i32u,",
    "                pt: Win32::Foundation.POINT { x: 0i32, y: 0i32 }",
    "            }",
    "            let mut exit_code = 3i32",
    "            let mut running = true",
    "            while running do",
    "                let (got, _err4) = Win32::UI::WindowsAndMessaging.get_message_w (ref mut msg) Maybe.None 0i32u 0i32u",
    "                if got == 0i32 then",
    "                    exit_code = 0i32",
    "                    running = false",
    "                elif got < 0i32 then",
    "                    exit_code = 4i32",
    "                    running = false",
    "                else",
    "                    let _ = Win32::UI::WindowsAndMessaging.translate_message (ref msg)",
    "                    let _ = Win32::UI::WindowsAndMessaging.dispatch_message_w (ref msg)",
    "                    ()",
    "            let _ = Win32::UI::WindowsAndMessaging.destroy_window hwnd",
    "            exit_code",
    "",
  ].join("\n"));

  run(compiler, ["check", appDir]);

  if (process.platform === "win32") {
    const exePath = join(directory, "w27-gui.exe");
    run(compiler, ["build", appDir, "--no-cache", "-o", exePath]);
    const ran = run(exePath, []);
    assert.equal(ran.status, 0);
    console.log(`bindgen_winmd: winmd sha256=${winmdSha256} files=${fileCount} externs=${externCount} consts=${constCount} skipped=${skippedLines.length} (Windows GUI run passed)`);
  } else {
    console.log(`bindgen_winmd: winmd sha256=${winmdSha256} files=${fileCount} externs=${externCount} consts=${constCount} skipped=${skippedLines.length} (check passed)`);
  }
} finally {
  rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
}
