import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import {
  chmodSync, closeSync, createWriteStream, existsSync, lstatSync, mkdirSync, mkdtempSync, openSync, readFileSync, readSync, readdirSync, readlinkSync, realpathSync, rmSync, statSync, symlinkSync, truncateSync, utimesSync, writeFileSync, writeSync,
} from "node:fs";
import os, { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

// E2E for the standard File, Dir, Env, Time, Random, Path, and Os modules (E08). Native programs run
// as real executables in per-case directories; expectations come from Node's fs and os modules, and the
// PCG reference is an independent BigInt implementation checked against the published pcg-c-basic output.
const compiler = resolve(process.argv[2] ?? "target/release/tsuzuri");
const clang = process.env.TSUZURI_CLANG ?? "clang";
const root = mkdtempSync(join(tmpdir(), "tsuzuri-os-"));
const errno = os.constants.errno;
const optimizations = ["-O0", "-O3"];

function execute(program, args, options = {}, success = true) {
  const result = spawnSync(program, args, { encoding: "utf8", timeout: 180_000, maxBuffer: 16 * 1024 * 1024, ...options });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}

// Helpers every program shares. Matching on results lives here, in pure functions, because an
// IO block's own loops and matches are computations.
const prelude = `
def unit_text :: own Result<unit, Os.Error> -> string
fn unit_text result =
    match result with
    | Result.Ok _ -> "ok"
    | Result.Error error -> Os.message (ref error)

def text_text :: own Result<string, Os.Error> -> string
fn text_text result =
    match result with
    | Result.Ok text -> "ok:" + text
    | Result.Error error -> Os.message (ref error)

def digits :: ref [ubyte] -> string
fn digits bytes =
    let mut out = ""
    let mut index = 0
    while index < bytes.length do
        if index > 0 then out = out + ","
        out = out + str (bytes[index] as i64)
        index = index + 1
    out

def bytes_text :: own Result<[ubyte], Os.Error> -> string
fn bytes_text result =
    match result with
    | Result.Ok bytes -> "ok:" + digits (ref bytes)
    | Result.Error error -> Os.message (ref error)

def names_text :: own Result<[string], Os.Error> -> string
fn names_text result =
    match result with
    | Result.Ok names ->
        let separator = "|"
        "ok:" + str names.length + ":" + String.join (ref separator) (ref names)
    | Result.Error error -> Os.message (ref error)

def option_text :: own Result<Maybe<string>, Os.Error> -> string
fn option_text result =
    match result with
    | Result.Ok (Maybe.Some value) -> "some:" + value
    | Result.Ok Maybe.None -> "none"
    | Result.Error error -> Os.message (ref error)

def length_text :: own Result<[ubyte], Os.Error> -> string
fn length_text result =
    match result with
    | Result.Ok bytes -> "length:" + str bytes.length
    | Result.Error error -> Os.message (ref error)

def say :: own string -> IO<unit>
fn say text = IO.puts text
`;

const builds = new Map();
/** Writes \`source\` as Main.tz and returns a function that builds it once per optimization. */
function program(name, source) {
  const directory = join(root, `project-${name}`);
  mkdirSync(directory, { recursive: true });
  writeFileSync(join(directory, "Main.tz"), source + prelude);
  return optimization => {
    const key = `${name}${optimization}`;
    if (!builds.has(key)) {
      const executable = join(directory, `program${optimization}`);
      execute(compiler, ["build", directory, optimization, "-o", executable]);
      builds.set(key, executable);
    }
    return builds.get(key);
  };
}

/** A fresh case directory for one run of one optimization. */
function scratch(name, optimization) {
  const directory = join(root, `case-${name}${optimization}`);
  rmSync(directory, { recursive: true, force: true });
  mkdirSync(directory, { recursive: true });
  return directory;
}

function run(executable, cwd, { args = [], env = {}, status = 0 } = {}) {
  const result = execute(executable, args, { cwd, env: { ...process.env, ...env } }, false);
  assert.equal(result.status, status, `${executable}\n${result.stdout}\n${result.stderr}`);
  return result;
}

const message = (text, code) => (code ? `${text} (os error ${code})` : text);
const lines = result => result.stdout.split("\n").slice(0, -1);
const bytesText = buffer => `ok:${[...buffer].join(",")}`;

const wholeReadCountingSource = `
def measure :: own string -> IO<string>
fn measure name = IO {
    let start = Alloc.snapshot ()
    let! loaded = File.read_all name
    let used = Alloc.since start
    let len = match loaded with
        | Result.Ok bytes -> bytes.length
        | Result.Error _ -> -1
    return str len + ":" + str used.allocs + ":" + str used.reallocs + ":" + str used.frees + ":" + str used.bytes
}

def main :: unit -> i32 = \\() ->
    let! full = measure "full.bin"
    let! empty = measure "none.bin"
    do! say full
    do! say empty
    0
` + prelude;

function checkWholeReadCounting(outLines) {
  assert.equal(outLines.length, 2);
  const parse = line => line.split(":").map(Number);
  const [fullLen, fullAllocs, fullReallocs, fullFrees, fullBytes] = parse(outLines[0]);
  const [emptyLen, emptyAllocs, emptyReallocs, emptyFrees, emptyBytes] = parse(outLines[1]);
  assert.equal(fullLen, 100_000);
  assert.equal(emptyLen, 0);
  assert.equal(fullAllocs - emptyAllocs, 1);
  assert.equal(fullReallocs - emptyReallocs, 0);
  assert.equal(fullFrees - emptyFrees, 0);
  assert.equal(fullBytes - emptyBytes, 100_000);
}

const pm27BoundarySource = `
def check_same :: own string -> IO<bool>
fn check_same path = IO {
    let! r_reads = File.reads (strdup (ref path))
    let! r_raw = File.read_all path
    let r_copy = match r_raw with
        | Result.Error err -> Result.Error err
        | Result.Ok bytes -> Os.decode bytes
    return match (r_reads, r_copy) with
        | (Result.Ok a, Result.Ok b) ->
            let eq = a == b && a.length == b.length
            let h = Hash.hash (ref a) == Hash.hash (ref b)
            let u16 = String.to_u16 (strdup (ref a)) == String.to_u16 (strdup (ref b))
            let u8a = Utf8String.of_str (ref a)
            let u8b = Utf8String.of_str (ref b)
            eq && h && u16 && u8a == u8b
        | (Result.Error ea, Result.Error eb) ->
            ea.code == 0i32 && eb.code == 0i32
                && (match ea.kind with | Os.InvalidEncoding -> true | _ -> false)
                && (match eb.kind with | Os.InvalidEncoding -> true | _ -> false)
        | _ -> false
}

def main :: unit -> i32 = \\() ->
    let names = [
        "a0", "a1", "a15", "a16", "a17", "a4096", "a1m",
        "nul", "del", "bad80", "cafe", "jp", "emoji",
        "long_nul", "long_del", "long_bad80", "long_cafe", "long_jp", "long_emoji"
    ]
    let mut all_ok = true
    for i in 0i64 ..= names.length - 1 do
        let! ok = check_same (strdup (ref names[i]))
        if !ok then
            do! IO.puts ("mismatch:" + strdup (ref names[i]))
            all_ok = false
    let! sample = File.reads "a16"
    match sample with
    | Result.Ok t -> do! IO.puts t
    | Result.Error _ -> all_ok = false
    if all_ok then 0i32 else 1i32
`;

function writePm27BoundaryFixtures(dir) {
  const longPrefix = Buffer.alloc(32, 0x61);
  writeFileSync(join(dir, "a0"), Buffer.alloc(0));
  writeFileSync(join(dir, "a1"), Buffer.from("x"));
  writeFileSync(join(dir, "a15"), Buffer.from("abcdefghijklmno"));
  writeFileSync(join(dir, "a16"), Buffer.from("abcdefghijklmnop"));
  writeFileSync(join(dir, "a17"), Buffer.from("abcdefghijklmnopq"));
  writeFileSync(join(dir, "a4096"), Buffer.alloc(4096, 0x7a));
  writeFileSync(join(dir, "a1m"), Buffer.alloc(1024 * 1024, 0x6d));
  writeFileSync(join(dir, "nul"), Buffer.from([0x00]));
  writeFileSync(join(dir, "del"), Buffer.from([0x7f]));
  writeFileSync(join(dir, "bad80"), Buffer.from([0x80]));
  writeFileSync(join(dir, "cafe"), Buffer.from([0xc3, 0xa9]));
  writeFileSync(join(dir, "jp"), Buffer.from([0xe6, 0x97, 0xa5]));
  writeFileSync(join(dir, "emoji"), Buffer.from([0xf0, 0x9f, 0x98, 0x80]));
  writeFileSync(join(dir, "long_nul"), Buffer.concat([longPrefix, Buffer.from([0x00])]));
  writeFileSync(join(dir, "long_del"), Buffer.concat([longPrefix, Buffer.from([0x7f])]));
  writeFileSync(join(dir, "long_bad80"), Buffer.concat([longPrefix, Buffer.from([0x80])]));
  writeFileSync(join(dir, "long_cafe"), Buffer.concat([longPrefix, Buffer.from([0xc3, 0xa9])]));
  writeFileSync(join(dir, "long_jp"), Buffer.concat([longPrefix, Buffer.from([0xe6, 0x97, 0xa5])]));
  writeFileSync(join(dir, "long_emoji"), Buffer.concat([longPrefix, Buffer.from([0xf0, 0x9f, 0x98, 0x80])]));
}

const pm27CountingSource = `
def count_reads :: ref string -> IO<(i64 * i64 * i64 * i64)>
fn count_reads path = IO {
    let s0 = Alloc.snapshot ()
    let! res = File.reads (strdup path)
    let len = match res with | Result.Ok t -> t.length | Result.Error _ -> -1
    let u = Alloc.since s0
    return (len, u.allocs, u.frees, u.bytes)
}

def count_read_decode :: ref string -> IO<(i64 * i64 * i64 * i64)>
fn count_read_decode path = IO {
    let s0 = Alloc.snapshot ()
    let! raw = File.read_all (strdup path)
    let res = match raw with | Result.Ok b -> Os.decode b | Result.Error e -> Result.Error e
    let len = match res with | Result.Ok t -> t.length | Result.Error _ -> -1
    let u = Alloc.since s0
    return (len, u.allocs, u.frees, u.bytes)
}

def main :: unit -> i32 = \\() ->
    let! (l1, a1, f1, b1) = count_reads (ref "a1")
    let! (l1c, a1c, f1c, b1c) = count_read_decode (ref "a1")
    let! (l15, a15, f15, b15) = count_reads (ref "a15")
    let! (l15c, a15c, f15c, b15c) = count_read_decode (ref "a15")
    let! (l16, a16, f16, b16) = count_reads (ref "a16")
    let! (l16c, a16c, f16c, b16c) = count_read_decode (ref "a16")
    let! (lc, ac, fc, bc) = count_reads (ref "cafe19")
    let! (lcc, acc, fcc, bcc) = count_read_decode (ref "cafe19")
    let! (lb, ab, fb, bb) = count_reads (ref "bad21")
    let! (lbc, abc, fbc, bbc) = count_read_decode (ref "bad21")
    let! opened = File.open "f100" File.Read
    let (d6_allocs, d6_frees, d6_bytes, d6_len) = match opened with
        | Result.Error _ -> (-1, -1, -1, -1)
        | Result.Ok handle ->
            let! raw_res = File.read handle 4096
            let! _cl = File.close handle
            match raw_res with
            | Result.Error _ -> (-2, -2, -2, -2)
            | Result.Ok bytes ->
                let s_dec = Alloc.snapshot ()
                let dec = Os.decode bytes
                let u_dec = Alloc.since s_dec
                let dec_len = match dec with | Result.Ok t -> t.length | Result.Error _ -> -3
                (u_dec.allocs, u_dec.frees, u_dec.bytes, dec_len)
    do! IO.puts $"a1:{l1 == l1c}:{a1c - a1}:{f1c - f1}:{b1c - b1}:{a1 == f1}"
    do! IO.puts $"a15:{l15 == l15c}:{a15c - a15}:{f15c - f15}:{b15c - b15}:{a15 == f15}"
    do! IO.puts $"a16:{l16 == l16c}:{a16c - a16}:{f16c - f16}:{b16c - b16}:{a16 == f16}"
    do! IO.puts $"cafe:{lc == lcc}:{acc - ac}:{fcc - fc}:{bcc - bc}:{ac == fc}"
    do! IO.puts $"bad:{lb == lbc}:{abc - ab}:{fbc - fb}:{bbc - bb}:{ab == fb}"
    do! IO.puts $"d6:{d6_len}:{d6_allocs}:{d6_frees}:{d6_bytes}"
    0i32
`;

function writePm27CountingFixtures(dir) {
  writeFileSync(join(dir, "a1"), "x");
  writeFileSync(join(dir, "a15"), "abcdefghijklmno");
  writeFileSync(join(dir, "a16"), "abcdefghijklmnop");
  writeFileSync(join(dir, "cafe19"), Buffer.from("caf\u00e9 au lait 12345", "utf8"));
  writeFileSync(join(dir, "bad21"), Buffer.concat([Buffer.from("01234567890123456789"), Buffer.from([0x80])]));
  writeFileSync(join(dir, "f100"), Buffer.alloc(100, 0x61));
}

const pm27NativeCountingExpected = [
  "a1:true:0:0:0:true",
  "a15:true:0:0:0:true",
  "a16:true:1:1:16:true",
  "cafe:true:0:0:0:true",
  "bad:true:0:0:0:true",
  "d6:100:1:1:100",
];

async function runWindowsSuite() {
  const isBundledClang = /tsuzuri-clang(?:\.exe)?$/i.test(clang);
  const cFlags = isBundledClang
    ? ["-D_CRT_SECURE_NO_WARNINGS"]
    : [`--target=${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`, "-fuse-ld=lld", "-D_CRT_SECURE_NO_WARNINGS"];
  const refSource = fileURLToPath(new URL("./os_windows_reference.c", import.meta.url));
  const refBin = join(root, "os_windows_reference.exe");
  execute(clang, [...cFlags, "-O1", refSource, "-o", refBin]);

  const winProgram = (name, source) => {
    const directory = join(root, `win-${name}`);
    mkdirSync(directory, { recursive: true });
    writeFileSync(join(directory, "Main.tz"), source + prelude);
    return optimization => {
      const key = `win-${name}${optimization}`;
      if (!builds.has(key)) {
        const executable = join(directory, `program${optimization}.exe`);
        execute(compiler, ["build", directory, "--no-cache", optimization, "-o", executable]);
        builds.set(key, executable);
      }
      return builds.get(key);
    };
  };

  // 1. File round trips, append, raw bytes, remove, IO+OS linking
  const files = winProgram("files", `
def main :: unit -> i32 = \\() ->
    let _lazy = File.writes "lazy.txt" "never"
    let! first = File.writes "keep.txt" "h\\u00e9llo\\n"
    do! say (unit_text first)
    let! bytes = File.read_all "keep.txt"
    do! say (bytes_text bytes)
    let! appended = File.append "keep.txt" "w\\u00f6rld"
    do! say (unit_text appended)
    let! text = File.reads "keep.txt"
    do! say (text_text text)
    let! raw = File.write_all "raw.bin" [0ubyte, 1ubyte, 255ubyte, 10ubyte]
    do! say (unit_text raw)
    let! raw_back = File.read_all "raw.bin"
    do! say (bytes_text raw_back)
    let! removed = File.rm "raw.bin"
    do! say (unit_text removed)
    let! gone = File.read_all "raw.bin"
    do! say (bytes_text gone)
    0
`);

  // 2-6. Failure kinds and Win32 error codes (NotFound 2, PermissionDenied 5 & 32, InvalidInput 0, InvalidEncoding 0)
  const failures = winProgram("failures", `
def main :: unit -> i32 = \\() ->
    let! missing = File.reads "missing.txt"
    do! say (text_text missing)
    let! locked = File.read_all "locked.txt"
    do! say (bytes_text locked)
    let! ro_write = File.writes "readonly.txt" "x"
    do! say (unit_text ro_write)
    let! ro_remove = File.rm "readonly.txt"
    do! say (unit_text ro_remove)
    let! bad_utf8 = File.reads "bad.bin"
    do! say (text_text bad_utf8)
    let! read_dir = File.read_all "sub"
    do! say (bytes_text read_dir)
    let! nul_path = File.reads "a\\0b"
    do! say (text_text nul_path)
    0
`);

  // 7-8. Directories, UTF-8 byte order, empty path, long path (> 260 chars), junction (Symlink), Dir.walk
  const dirs = winProgram("dirs", `
def clone_str :: ref string -> string
fn clone_str s = Maybe.get (String.slice 0 s.length s)

def main :: Array<string> -> i32 = \\args ->
    let long_path = clone_str (ref args[0])
    let! created = Dir.make "made"
    do! say (unit_text created)
    let! dup = Dir.make "made"
    do! say (unit_text dup)
    let! listed = Dir.ls "tree"
    do! say (names_text listed)
    let! empty_path = Dir.ls ""
    do! say (names_text empty_path)
    let! long_w = File.writes (clone_str (ref long_path)) "deep-ok"
    do! say (unit_text long_w)
    let! long_r = File.reads long_path
    do! say (text_text long_r)
    let! jmeta = File.lstat "junc"
    do! say (match jmeta with
        | Result.Ok m -> match m.kind with | File.Symlink -> "junc:link" | _ -> "junc:other"
        | Result.Error e -> Os.message (ref e))
    let! walked = Dir.walk "walkroot"
    do! say (names_text walked)
    let! rm_junc_dir = Dir.rm "junc"
    do! say (unit_text rm_junc_dir)
    let! rm_junc_file = File.rm "junc"
    do! say (unit_text rm_junc_file)
    let! rm_made = Dir.rm "made"
    do! say (unit_text rm_made)
    0
`);

  // 9. Env.args (same split as main), Env.var, Env.cwd
  const envProg = winProgram("env", `
def main :: Array<string> -> i32 = \\main_args ->
    let! env_args = Env.args ()
    let sep = "|"
    let main_joined = String.join (ref sep) (ref main_args)
    let env_joined = match env_args with
        | Result.Ok xs -> String.join (ref sep) (ref xs)
        | Result.Error e -> "ERR:" + Os.message (ref e)
    do! say ("same:" + str (main_joined == env_joined) + ":" + env_joined)
    let! present = Env.var "TZ_W11_VAR"
    do! say (option_text present)
    let! empty_v = Env.var "TZ_W11_EMPTY"
    do! say (option_text empty_v)
    let! missing = Env.var "TZ_W11_MISSING_999"
    do! say (option_text missing)
    let! bad_eq = Env.var "A=B"
    do! say (option_text bad_eq)
    let! cwd = Env.cwd ()
    do! say (text_text cwd)
    let! osv = Env.os ()
    do! say (text_text osv)
    let! exe = Env.exe ()
    do! say (text_text exe)
    0
`);

  // 10-11. Clocks, sleep_ms, Random
  const clockRand = winProgram("clockrand", `
def main :: unit -> i32 = \\() ->
    let! t0 = Time.mono ()
    let! slept = Time.msleep 50
    let! t1 = Time.mono ()
    let! u = Time.unix ()
    let! rnd = Random.bytes 32
    let! bad_rnd = Random.bytes (-1)
    let! bad_sleep = Time.msleep (-1)
    do! say (unit_text slept)
    do! say (str (Result.get t1 - Result.get t0))
    do! say (str (Result.get u))
    do! say (length_text rnd)
    do! say (length_text bad_rnd)
    do! say (unit_text bad_sleep)
    0
`);

  // 17 & 19. File.Handle & metadata
  const handlesMeta = winProgram("handles", `
def main :: unit -> i32 = \\() ->
    let! wh = File.open "h.bin" File.Write
    do! match wh with
    | Result.Ok h -> IO {
        let! w1 = File.write h [97ubyte, 98ubyte, 99ubyte]
        let! fl = File.flush h
        let! c1 = File.close h
        let! c2 = File.close h
        do! say (unit_text w1 + "," + unit_text fl + "," + unit_text c1 + "," + unit_text c2)
      }
    | Result.Error e -> say (Os.message (ref e))
    let! dup = File.open "h.bin" File.CreateNew
    do! say (match dup with | Result.Ok _ -> "unexpected-ok" | Result.Error e -> Os.message (ref e))
    let! rh = File.open "h.bin" File.Read
    do! match rh with
    | Result.Ok h -> IO {
        let! b1 = File.read h 2
        let! b2 = File.read h 4
        let! b3 = File.read h 4
        let! c2 = File.close h
        do! say (bytes_text b1 + "|" + bytes_text b2 + "|" + bytes_text b3 + "|" + unit_text c2)
      }
    | Result.Error e -> say (Os.message (ref e))
    let! meta = File.stat "h.bin"
    do! say (match meta with
        | Result.Ok m ->
            let k = match m.kind with | File.Regular -> "file" | File.Directory -> "dir" | File.Symlink -> "link" | File.Other -> "other"
            k + ":" + str m.size + ":" + str m.modified_ns
        | Result.Error e -> Os.message (ref e))
    0
`);

  // 21. Phase 2: Process.run (quoting, stdin/stdout/stderr, exit codes, .bat/.cmd rejection, PATH-only, concurrent tzroutines)
  const procProg = winProgram("proc", `
def text_of :: ref [ubyte] -> string
fn text_of bytes =
    match Os.decode (Array.sub 0 bytes.length bytes) with
    | Result.Ok text -> text
    | Result.Error _ -> "<bad>"

def run_summary :: own Result<Process.Output, Os.Error> -> string
fn run_summary result =
    match result with
    | Result.Ok out ->
        "ok:" + str out.code + ":" + str out.signal + ":" + text_of (ref out.stdout) + ":" + text_of (ref out.stderr)
    | Result.Error e -> "err:" + Os.message (ref e)

def clone_str :: ref string -> string
fn clone_str s = Maybe.get (String.slice 0 s.length s)

def main :: Array<string> -> i32 = \\args ->
    let node_bin = clone_str (ref args[0])
    let! echoed = Process.run (clone_str (ref node_bin)) ["-e", "process.stdout.write(JSON.stringify(process.argv.slice(1)))", "--", "a b", "", "c\\"d", "e\\\\", "f\\\\\\\\\\"g", "tab\\t", "\\u00fc"] []
    do! say (run_summary echoed)
    let! piped = Process.run (clone_str (ref node_bin)) ["-e", "const chunks=[];process.stdin.on('data',c=>chunks.push(c));process.stdin.on('end',()=>{process.stdout.write(Buffer.concat(chunks).toString('utf8').toUpperCase());process.stderr.write('err!');process.exit(3);});"] [104ubyte, 105ubyte]
    do! say (run_summary piped)
    let! bat1 = Process.run "x.bat" [] []
    do! say (run_summary bat1)
    let! bat2 = Process.run "X.CMD" [] []
    do! say (run_summary bat2)
    let! bat3 = Process.run "x.bat." [] []
    do! say (run_summary bat3)
    let! bat4 = Process.run "x.bat " [] []
    do! say (run_summary bat4)
    let! cwd_only = Process.run "evil_cwd_only" [] []
    do! say (run_summary cwd_only)
    let! bat_path_only = Process.run "onlybat" [] []
    do! say (run_summary bat_path_only)
    // Concurrent tzroutines: a 1500ms child and an instant child must not block each other on inherited pipe handles.
    let order: Channel<string> = Channel.make 2
    let slow_ch = Channel.share order
    let fast_ch = Channel.share order
    let node1 = clone_str (ref node_bin)
    let node2 = clone_str (ref node_bin)
    tzroutine {
        let! _ = Process.run node1 ["-e", "setTimeout(()=>process.stdout.write('slow'),1500)"] []
        Channel.send slow_ch "slow"
    }
    tzroutine {
        let! _ = Process.run node2 ["-e", "process.stdout.write('fast')"] []
        Channel.send fast_ch "fast"
    }
    let first = Maybe.get (Channel.recv order)
    let second = Maybe.get (Channel.recv order)
    do! say ("order:" + first + "," + second)
    0
`);

  // 22. E27: File.read_into / File.write_slice (zero-alloc) & standard streams (binary, close protection)
  const winBufDir = join(root, "win-bufio");
  mkdirSync(winBufDir, { recursive: true });
  writeFileSync(join(winBufDir, "Main.tz"), `
def main :: unit -> i32 = \\() ->
    let mut wbuf = new [ubyte](4096, \\i -> ((i * 31 + 7) % 256) as ubyte)
    let! wh = File.open "chunks.bin" File.Write
    let w_handle = Result.get wh
    let w_start = Alloc.snapshot ()
    let mut w_ok = true
    let mut chunk = 0
    while chunk < 100 do
        match File.write_slice w_handle (ref wbuf) with
        | Result.Ok _ -> ()
        | Result.Error _ -> w_ok = false
        chunk = chunk + 1
    let w_used = Alloc.since w_start
    let w_empty = unit_text (File.write_slice w_handle (ref wbuf[0 ..< 0]))
    let w_bad_read = match File.read_into w_handle (ref mut wbuf) with
        | Result.Ok _ -> "unexpected"
        | Result.Error e -> Os.message (ref e)
    let! _wc = File.close w_handle
    let mut rbuf = Array.create 4096 0ubyte
    let! rh = File.open "chunks.bin" File.Read
    let r_handle = Result.get rh
    let r_start = Alloc.snapshot ()
    let mut total = 0
    let mut r_ok = true
    let mut done = false
    while !done do
        match File.read_into r_handle (ref mut rbuf) with
        | Result.Ok 0 -> done = true
        | Result.Ok n ->
            let mut idx = 0
            while idx < n do
                if rbuf[idx] != (((total + idx) % 4096 * 31 + 7) % 256) as ubyte then r_ok = false
                idx = idx + 1
            total = total + n
        | Result.Error _ ->
            r_ok = false
            done = true
    let r_used = Alloc.since r_start
    let r_zero_buf = match File.read_into r_handle (ref mut rbuf[0 ..< 0]) with
        | Result.Ok _ -> "unexpected"
        | Result.Error e -> Os.message (ref e)
    let r_bad_write = unit_text (File.write_slice r_handle (ref rbuf))
    let! _rc = File.close r_handle
    do! say ("w:" + str w_ok + ":" + str w_used.allocs + ":" + str w_used.bytes)
    do! say ("r:" + str r_ok + ":" + str total + ":" + str r_used.allocs + ":" + str r_used.bytes)
    do! say (w_empty + "|" + w_bad_read + "|" + r_zero_buf + "|" + r_bad_write)
    0
` + prelude);
  const winBufProg = optimization => {
    const key = `win-bufio${optimization}`;
    if (!builds.has(key)) {
      const executable = join(winBufDir, `program${optimization}.exe`);
      execute(compiler, ["build", winBufDir, "--no-cache", "--allocator", "counting", optimization, "-o", executable]);
      builds.set(key, executable);
    }
    return builds.get(key);
  };
  const winStdEcho = winProgram("stdecho", `
def main :: unit -> i32 = \\() ->
    let input = File.stdin ()
    let output = File.stdout ()
    let err = File.stderr ()
    let mut buf = Array.create 17 0ubyte
    let mut done = false
    let mut failed = false
    while !done do
        match File.read_into input (ref mut buf) with
        | Result.Ok 0 -> done = true
        | Result.Ok n ->
            match File.write_slice output (ref buf[0 ..< n]) with
            | Result.Ok _ -> ()
            | Result.Error _ ->
                failed = true
                done = true
        | Result.Error _ ->
            failed = true
            done = true
    let marker = [0ubyte, 26ubyte, 13ubyte, 10ubyte, 255ubyte]
    match File.write_slice err (ref marker) with
    | Result.Ok _ -> ()
    | Result.Error _ -> failed = true
    if failed then 1i32 else 0i32
`);
  const winStdClose = winProgram("stdclose", `
def main :: unit -> i32 = \\() ->
    let! c0 = File.close (File.stdin ())
    let! c1 = File.close (File.stdout ())
    let! c2 = File.close (File.stderr ())
    let mut buf = [0ubyte, 0ubyte, 0ubyte, 0ubyte]
    let bad_w = unit_text (File.write_slice (File.stdin ()) (ref [1ubyte]))
    let bad_r1 = match File.read_into (File.stdout ()) (ref mut buf) with | Result.Ok _ -> "ok" | Result.Error e -> Os.message (ref e)
    let bad_r2 = match File.read_into (File.stderr ()) (ref mut buf) with | Result.Ok _ -> "ok" | Result.Error e -> Os.message (ref e)
    let after_w = unit_text (File.write_slice (File.stdout ()) (ref [65ubyte, 66ubyte, 10ubyte]))
    let after_e = unit_text (File.write_slice (File.stderr ()) (ref [69ubyte, 10ubyte]))
    do! say (unit_text c0 + "|" + unit_text c1 + "|" + unit_text c2)
    do! say (bad_w + "|" + bad_r1 + "|" + bad_r2 + "|" + after_w + "|" + after_e)
    0
`);

  for (const optimization of optimizations) {
    // 1. Files
    {
      const cwd = scratch("w-files", optimization);
      const out = lines(run(files(optimization), cwd));
      assert.deepEqual(out, [
        "ok",
        bytesText(Buffer.from("héllo\n")),
        "ok",
        "ok:héllo",
        "wörld",
        "ok",
        "ok:0,1,255,10",
        "ok",
        message("not found", 2),
      ]);
      assert.equal(existsSync(join(cwd, "lazy.txt")), false);
      assert.equal(readFileSync(join(cwd, "keep.txt"), "utf8"), "héllo\nwörld");
    }

    // 2-6. Failures
    {
      const cwd = scratch("w-failures", optimization);
      writeFileSync(join(cwd, "locked.txt"), "secret");
      writeFileSync(join(cwd, "readonly.txt"), "ro");
      chmodSync(join(cwd, "readonly.txt"), 0o444);
      writeFileSync(join(cwd, "bad.bin"), Buffer.from([0x80, 0xff]));
      mkdirSync(join(cwd, "sub"));
      const holder = spawn(refBin, ["hold", join(cwd, "locked.txt")], { stdio: ["pipe", "pipe", "pipe"] });
      await new Promise((res, rej) => {
        holder.stdout.once("data", () => res());
        holder.once("error", rej);
        holder.once("exit", code => rej(new Error(`holder exited early: ${code}`)));
      });
      try {
        const out = lines(run(failures(optimization), cwd));
        assert.deepEqual(out, [
          message("not found", 2),
          message("permission denied", 32),
          message("permission denied", 5),
          message("permission denied", 5),
          "invalid encoding",
          "invalid input",
          "invalid input",
        ]);
      } finally {
        holder.stdin.end();
        await new Promise(res => holder.once("exit", res));
        chmodSync(join(cwd, "readonly.txt"), 0o666);
      }
    }

    // 7-8. Dirs, long paths, junctions, Dir.walk
    {
      const cwd = scratch("w-dirs", optimization);
      mkdirSync(join(cwd, "tree"));
      writeFileSync(join(cwd, "tree", "b.txt"), "1");
      writeFileSync(join(cwd, "tree", "a.txt"), "2");
      writeFileSync(join(cwd, "tree", "ä.txt"), "3");
      mkdirSync(join(cwd, "targetdir"));
      writeFileSync(join(cwd, "targetdir", "inside.txt"), "x");
      symlinkSync(join(cwd, "targetdir"), join(cwd, "junc"), "junction");
      mkdirSync(join(cwd, "walkroot", "sub"), { recursive: true });
      writeFileSync(join(cwd, "walkroot", "a.txt"), "a");
      writeFileSync(join(cwd, "walkroot", "sub", "b.txt"), "b");
      symlinkSync(join(cwd, "targetdir"), join(cwd, "walkroot", "linkdir"), "junction");

      // > 260 character deep path
      let deepDir = cwd;
      for (let i = 0; i < 6; i++) {
        deepDir = join(deepDir, `segment_${i}_${"x".repeat(42)}`);
        mkdirSync(deepDir, { recursive: true });
      }
      const deepFile = join(deepDir, "deep.txt");
      assert.ok(deepFile.length > 260);

      const expectedTree = readdirSync(join(cwd, "tree"))
        .sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)))
        .join("|");
      const out = lines(run(dirs(optimization), cwd, { args: [deepFile] }));
      assert.deepEqual(out, [
        "ok",
        message("already exists", 183),
        `ok:3:${expectedTree}`,
        message("not found", 3),
        "ok",
        "ok:deep-ok",
        "junc:link",
        "ok:4:a.txt|linkdir|sub|sub/b.txt",
        "not found",
        "ok",
        "ok",
      ]);
      assert.equal(existsSync(join(cwd, "junc")), false);
      assert.equal(existsSync(join(cwd, "targetdir", "inside.txt")), true);
    }

    // 9. Env
    {
      const cwd = realpathSync.native(scratch("w-env", optimization));
      const out = lines(run(envProg(optimization), cwd, {
        args: ["alpha", "beta gamma", "C:\\dir\\", "a\"b", "C:\\dir with space\\"],
        env: { TZ_W11_VAR: "hello-win", TZ_W11_EMPTY: "" },
      }));
      assert.deepEqual(out.slice(0, 6), [
        "same:true:alpha|beta gamma|C:\\dir\\|a\"b|C:\\dir with space\\",
        "some:hello-win",
        "some:",
        "none",
        "invalid input",
        `ok:${cwd}`,
      ]);
      assert.match(out[6], /^ok:\d+\.\d+\.\d+$/);
      // M15: Env.exe is the path that GetModuleFileNameW reports, which Windows does not
      // normalize (a short name or another letter case may differ), so the file system compares the two.
      assert.match(out[7], /^ok:(?:[A-Za-z]:\\|\\\\)/);
      assert.equal(
        realpathSync.native(out[7].slice(3)).toLowerCase(),
        realpathSync.native(envProg(optimization)).toLowerCase(),
      );
    }

    // 10-11. Clocks & Random
    {
      const cwd = scratch("w-clock", optimization);
      const beforeMs = Date.now();
      const out = lines(run(clockRand(optimization), cwd));
      assert.equal(out[0], "ok");
      assert.ok(BigInt(out[1]) >= 45_000_000n, `sleep elapsed ${out[1]}`);
      const unixMs = Number(BigInt(out[2]) / 1_000_000n);
      assert.ok(Math.abs(unixMs - beforeMs) < 60_000, `unix_ns drift ${unixMs - beforeMs}`);
      assert.equal(out[3], "length:32");
      assert.equal(out[4], "invalid input");
      assert.equal(out[5], "invalid input");
    }

    // 17 & 19. Handles & Metadata
    {
      const cwd = scratch("w-handles", optimization);
      const out = lines(run(handlesMeta(optimization), cwd));
      assert.equal(out[0], `ok,ok,ok,${message("invalid input", 6)}`);
      assert.equal(out[1], message("already exists", 80));
      assert.equal(out[2], "ok:97,98|ok:99|ok:|ok");
      const st = statSync(join(cwd, "h.bin"), { bigint: true });
      const parts = out[3].split(":");
      assert.equal(parts[0], "file");
      assert.equal(parts[1], String(st.size));
      const diff = BigInt(parts[2]) - st.mtimeNs;
      assert.ok(diff >= -10_000_000n && diff <= 10_000_000n, `mtime diff ${diff}`);
    }

    // 21. Phase 2 Process.run
    {
      const cwd = scratch("w-proc", optimization);
      const binDir = join(cwd, "pathbin");
      mkdirSync(binDir);
      writeFileSync(join(cwd, "x.bat"), "@echo bad > marker.txt\r\n");
      writeFileSync(join(cwd, "X.CMD"), "@echo bad > marker.txt\r\n");
      writeFileSync(join(cwd, "evil_cwd_only.exe"), "not-a-real-exe");
      writeFileSync(join(binDir, "onlybat.bat"), "@echo bad > marker.txt\r\n");
      const out = lines(run(procProg(optimization), cwd, {
        args: [process.execPath],
        env: { PATH: `${binDir};${process.env.PATH ?? ""}`, TSUZURI_MAXPROCS: "2" },
      }));
      assert.equal(out[0], `ok:0:0:${JSON.stringify(["a b", "", 'c"d', "e\\", 'f\\\\"g', "tab\t", "\u00fc"])}:`);
      assert.equal(out[1], "ok:3:0:HI:err!");
      assert.equal(out[2], "err:invalid input");
      assert.equal(out[3], "err:invalid input");
      assert.equal(out[4], "err:invalid input");
      assert.equal(out[5], "err:invalid input");
      assert.equal(out[6], `err:${message("not found", 2)}`);
      assert.equal(out[7], `err:${message("not found", 2)}`);
      assert.equal(out[8], "order:fast,slow");
      assert.equal(existsSync(join(cwd, "marker.txt")), false);
    }

    // 22. E27: File.read_into / write_slice zero-alloc + binary stdin/stdout/stderr + close guard
    {
      const cwd = scratch("w-bufio", optimization);
      const out = lines(run(winBufProg(optimization), cwd));
      assert.equal(out[0], "w:true:0:0");
      assert.equal(out[1], "r:true:409600:0:0");
      assert.equal(out[2], `ok|${message("invalid input", 6)}|invalid input|${message("invalid input", 6)}`);

      const payload = Buffer.from([
        0x00, 0x1a, 0x0d, 0x0a, 0x0a, 0x0d, 0x80, 0xfe, 0xff,
        ...Array.from({ length: 256 }, (_, i) => i),
        0x1a, 0x00, 0x0d, 0x0a, 0x41,
      ]);
      const echoed = spawnSync(winStdEcho(optimization), [], { cwd, input: payload, timeout: 180_000 });
      assert.ifError(echoed.error);
      assert.equal(echoed.status, 0);
      assert.deepEqual(echoed.stdout, payload, "Windows binary stdin/stdout round-trip must not translate CRLF or truncate at Ctrl-Z");
      assert.deepEqual(echoed.stderr, Buffer.from([0x00, 0x1a, 0x0d, 0x0a, 0xff]));

      const guarded = spawnSync(winStdClose(optimization), [], { cwd, encoding: "utf8", timeout: 180_000 });
      assert.ifError(guarded.error);
      assert.equal(guarded.status, 0);
      assert.deepEqual(lines(guarded), [
        "AB",
        "invalid input|invalid input|invalid input",
        `${message("invalid input", 6)}|${message("invalid input", 6)}|${message("invalid input", 6)}|ok|ok`,
      ]);
      assert.equal(guarded.stderr, "E\n");
    }
  }
  // 23. E24: BufIo.BufReader / BufIo.BufWriter over File.Handle on Windows
  const winE24Dir = join(root, "win-e24-bufio");
  mkdirSync(winE24Dir, { recursive: true });
  writeFileSync(join(winE24Dir, "Main.tz"), `
def main :: unit -> i32 = \\() ->
    let! opened_w = File.open "e24.bin" File.Write
    let mut bw = BufIo.writer_cap 64 (Result.get opened_w)
    let hdr = Utf8String.to_bytes u8"alpha\\r\\nbeta\\n\\r\\n"
    let trailer = [13ubyte, 10ubyte, 90ubyte, 88ubyte]
    let w_snap = Alloc.snapshot ()
    let _ = BufIo.write_bytes (ref hdr) (ref mut bw)
    for i in 0 ..< 200 do
        let _ = BufIo.write_byte ((65 + (i % 26)) as ubyte) (ref mut bw)
    let _ = BufIo.write_bytes (ref trailer) (ref mut bw)
    let w_delta = Alloc.since w_snap
    let wh = Result.get (BufIo.into_winner bw)
    let! _ = File.close wh

    let! opened_r = File.open "e24.bin" File.Read
    let mut br = BufIo.reader_cap 32 (Result.get opened_r)
    let mut line: Vec<ubyte> = Vec.with_cap 256
    let r_snap = Alloc.snapshot ()
    let ok1 = Result.get (BufIo.read_line 64 (ref mut line) (ref mut br))
    let l1 = Vec.len (ref line)
    Vec.clear_mut (ref mut line)
    let ok2 = Result.get (BufIo.read_line 64 (ref mut line) (ref mut br))
    let l2 = Vec.len (ref line)
    Vec.clear_mut (ref mut line)
    let ok3 = Result.get (BufIo.read_line 64 (ref mut line) (ref mut br))
    let l3 = Vec.len (ref line)
    Vec.clear_mut (ref mut line)
    let ok4 = Result.get (BufIo.read_line 256 (ref mut line) (ref mut br))
    let l4 = Vec.len (ref line)
    let mut tail = [0ubyte, 0ubyte]
    let ex_res = BufIo.read_exact (ref mut tail[0 ..< 2]) (ref mut br)
    let ex_ok = Result.is_ok (ref ex_res)
    let r_delta = Alloc.since r_snap
    let rh = BufIo.into_rinner br
    let! _ = File.close rh
    do! IO.puts $"e24:{ok1 && ok2 && ok3 && ok4 && ex_ok}:{l1},{l2},{l3},{l4}:{tail[0]},{tail[1]}:{w_delta.allocs}:{r_delta.allocs}"
    0
`);
  for (const optimization of optimizations) {
    const exe = join(winE24Dir, `e24${optimization}.exe`);
    execute(compiler, ["build", winE24Dir, "--allocator", "counting", optimization, "-o", exe]);
    const cwd = scratch("w-e24", optimization);
    assert.deepEqual(lines(run(exe, cwd)), ["e24:true:5,4,0,200:90,88:0:0"]);
  }
  // 24. PM23: single-buffer whole-file read allocates exact file size once under --allocator counting.
  const winWholeDir = join(root, "win-pm23-whole");
  mkdirSync(winWholeDir, { recursive: true });
  writeFileSync(join(winWholeDir, "Main.tz"), wholeReadCountingSource);
  for (const optimization of optimizations) {
    const exe = join(winWholeDir, `whole${optimization}.exe`);
    execute(compiler, ["build", winWholeDir, "--no-cache", "--allocator", "counting", optimization, "-o", exe]);
    const cwd = scratch("w-pm23-whole", optimization);
    writeFileSync(join(cwd, "full.bin"), Buffer.alloc(100_000, 0x5a));
    writeFileSync(join(cwd, "none.bin"), Buffer.alloc(0));
    checkWholeReadCounting(lines(run(exe, cwd)));
  }
  // 25. PM27: File.reads ASCII buffer adoption boundary and --allocator counting (incl. D6 Os.decode copy).
  const winPm27BoundaryDir = join(root, "win-pm27-boundary");
  mkdirSync(winPm27BoundaryDir, { recursive: true });
  writeFileSync(join(winPm27BoundaryDir, "Main.tz"), pm27BoundarySource);
  for (const optimization of optimizations) {
    const exe = join(winPm27BoundaryDir, `boundary${optimization}.exe`);
    execute(compiler, ["build", winPm27BoundaryDir, "--no-cache", optimization, "-o", exe]);
    const cwd = scratch("w-pm27-bound", optimization);
    writePm27BoundaryFixtures(cwd);
    assert.deepEqual(lines(run(exe, cwd)), ["abcdefghijklmnop"]);
  }
  const winPm27CountDir = join(root, "win-pm27-count");
  mkdirSync(winPm27CountDir, { recursive: true });
  writeFileSync(join(winPm27CountDir, "Main.tz"), pm27CountingSource);
  for (const optimization of optimizations) {
    const exe = join(winPm27CountDir, `count${optimization}.exe`);
    execute(compiler, ["build", winPm27CountDir, "--no-cache", "--allocator", "counting", optimization, "-o", exe]);
    const cwd = scratch("w-pm27-count", optimization);
    writePm27CountingFixtures(cwd);
    assert.deepEqual(lines(run(exe, cwd)), pm27NativeCountingExpected);
  }
  console.log("OS (Windows): File, Dir, Env, Time, Random, Handles, Metadata, Dir.walk, Process.run, E27 buffer/stdio, E24 BufIo, PM23 single-buffer read, and PM27 ASCII buffer adoption at -O0 and -O3 passed");
}

try {
  if (process.platform === "win32") {
    await runWindowsSuite();
  } else {
  // 1. Whole-file round trips; an action that is built but never run leaves no file; the IO and OS runtimes link together.
  const files = program("files", `
def main :: unit -> i32 = \\() ->
    let _lazy = File.writes "lazy.txt" "never"
    let! first = File.writes "keep.txt" "h\\u00e9llo\\n"
    do! say (unit_text first)
    let! bytes = File.read_all "keep.txt"
    do! say (bytes_text bytes)
    let! appended = File.append "keep.txt" "w\\u00f6rld"
    do! say (unit_text appended)
    let! text = File.reads "keep.txt"
    do! say (text_text text)
    let! raw = File.write_all "raw.bin" [0ubyte, 1ubyte, 255ubyte, 10ubyte]
    do! say (unit_text raw)
    let! gone = File.writes "gone.txt" "x"
    do! say (unit_text gone)
    let! removed = File.rm "gone.txt"
    do! say (unit_text removed)
    let! again = File.read_all "gone.txt"
    do! say (bytes_text again)
    let! twice = File.rm "gone.txt"
    do! say (unit_text twice)
    let! empty = File.writes "empty.txt" ""
    do! say (unit_text empty)
    let! none = File.read_all "empty.txt"
    do! say (bytes_text none)
    let! created = File.append "appended.txt" "one"
    do! say (unit_text created)
    0
`);
  for (const optimization of optimizations) {
    const cwd = scratch("files", optimization);
    assert.deepEqual(lines(run(files(optimization), cwd)), [
      "ok", bytesText(Buffer.from("h\u00e9llo\n")), "ok", "ok:h\u00e9llo", "w\u00f6rld", "ok", "ok", "ok",
      message("not found", errno.ENOENT), message("not found", errno.ENOENT), "ok", "ok:", "ok",
    ]);
    assert.equal(readFileSync(join(cwd, "keep.txt"), "utf8"), "h\u00e9llo\nw\u00f6rld");
    assert.deepEqual([...readFileSync(join(cwd, "raw.bin"))], [0, 1, 255, 10]);
    assert.equal(readFileSync(join(cwd, "appended.txt"), "utf8"), "one");
    assert.ok(!existsSync(join(cwd, "lazy.txt")), "an IO value that never runs touches nothing");
    assert.ok(!existsSync(join(cwd, "gone.txt")));
  }

  // 2-6. Failure kinds and their errno codes.
  const failures = program("failures", `
def main :: unit -> i32 = \\() ->
    let! missing = File.reads "missing.txt"
    do! say (text_text missing)
    let! locked = File.read_all "locked.txt"
    do! say (bytes_text locked)
    let! binary = File.reads "binary.bin"
    do! say (text_text binary)
    let! raw = File.read_all "binary.bin"
    do! say (bytes_text raw)
    let! directory = File.read_all "folder"
    do! say (bytes_text directory)
    let! nul = File.read_all "a\\0b"
    do! say (bytes_text nul)
    let! surrogate = File.writes "\\uD800" "x"
    do! say (unit_text surrogate)
    let! bad_text = File.writes "bad-text.txt" "\\uD800"
    do! say (unit_text bad_text)
    let! nul_write = File.writes "a\\0b" "x"
    do! say (unit_text nul_write)
    let! missing_parent = File.writes "nowhere/x.txt" "x"
    do! say (unit_text missing_parent)
    let! over_folder = File.writes "folder" "x"
    do! say (unit_text over_folder)
    let! unlink_folder = File.rm "folder"
    do! say (unit_text unlink_folder)
    0
`);
  const rootUser = process.getuid?.() === 0;
  for (const optimization of optimizations) {
    const cwd = scratch("failures", optimization);
    writeFileSync(join(cwd, "locked.txt"), "secret");
    chmodSync(join(cwd, "locked.txt"), 0o000);
    writeFileSync(join(cwd, "binary.bin"), Buffer.from([0xff, 0xfe, 0x41]));
    mkdirSync(join(cwd, "folder"));
    const output = lines(run(failures(optimization), cwd));
    assert.equal(output[0], message("not found", errno.ENOENT));
    if (rootUser) console.log("OS: skipping the permission case because the tests run as root");
    else assert.equal(output[1], message("permission denied", errno.EACCES));
    assert.equal(output[2], "invalid encoding");
    assert.equal(output[3], "ok:255,254,65");
    assert.equal(output[4], message("invalid input", errno.EISDIR));
    assert.equal(output[5], "invalid input");
    assert.equal(output[6], "invalid encoding");
    assert.equal(output[7], "invalid encoding");
    assert.equal(output[8], "invalid input");
    assert.equal(output[9], message("not found", errno.ENOENT));
    assert.equal(output[10], message("invalid input", errno.EISDIR));
    // unlink(2) on a directory is EPERM on macOS and EISDIR on Linux.
    assert.equal(output[11], process.platform === "darwin" ? message("permission denied", errno.EPERM) : message("invalid input", errno.EISDIR));
    assert.deepEqual(readdirSync(cwd).sort(), ["binary.bin", "folder", "locked.txt"], "failed calls create nothing");
    chmodSync(join(cwd, "locked.txt"), 0o600);
  }

  // 7-8. Directories, byte-order listing, and symbolic links.
  const directories = program("directories", `
def main :: unit -> i32 = \\() ->
    let! first = Dir.make "made"
    do! say (unit_text first)
    let! second = Dir.make "made"
    do! say (unit_text second)
    let! nested = Dir.make "none/inner"
    do! say (unit_text nested)
    let! listed = Dir.ls "listing"
    do! say (names_text listed)
    let! empty = Dir.ls "made"
    do! say (names_text empty)
    let! missing = Dir.ls "absent"
    do! say (names_text missing)
    let! file_list = Dir.ls "listing/a"
    do! say (names_text file_list)
    let! full = Dir.rm "listing"
    do! say (unit_text full)
    let! removed = Dir.rm "made"
    do! say (unit_text removed)
    let! absent = Dir.rm "made"
    do! say (unit_text absent)
    let! link_text = File.reads "target/link"
    do! say (text_text link_text)
    let! link_names = Dir.ls "target"
    do! say (names_text link_names)
    let! unlinked = File.rm "target/link"
    do! say (unit_text unlinked)
    let! survivors = Dir.ls "target"
    do! say (names_text survivors)
    let! through_link = Dir.rm "dirlink"
    do! say (unit_text through_link)
    0
`);
  const utf8Order = names => [...names].sort((left, right) => Buffer.compare(Buffer.from(left), Buffer.from(right)));
  for (const optimization of optimizations) {
    const cwd = scratch("directories", optimization);
    mkdirSync(join(cwd, "listing"));
    for (const name of ["b", "a", "A", "ab", "\u00e9", "\uff61", "\u{1f600}", "z.txt"]) writeFileSync(join(cwd, "listing", name), "");
    mkdirSync(join(cwd, "target"));
    writeFileSync(join(cwd, "target", "a.txt"), "payload");
    symlinkSync("a.txt", join(cwd, "target", "link"));
    mkdirSync(join(cwd, "realdir"));
    symlinkSync("realdir", join(cwd, "dirlink"));
    // The expectation comes from what the file system stored: HFS+ would normalize the accent.
    const sorted = utf8Order(readdirSync(join(cwd, "listing")));
    assert.ok(sorted.indexOf("\uff61") < sorted.indexOf("\u{1f600}"), "U+FF61 sorts before U+1F600 by UTF-8 bytes, unlike UTF-16 order");
    const output = lines(run(directories(optimization), cwd));
    assert.deepEqual(output.slice(0, 3), ["ok", message("already exists", errno.EEXIST), message("not found", errno.ENOENT)]);
    assert.equal(output[3], `ok:${sorted.length}:${sorted.join("|")}`);
    assert.equal(output[4], "ok:0:");
    assert.equal(output[5], message("not found", errno.ENOENT));
    assert.equal(output[6], message("not found", errno.ENOTDIR));
    assert.equal(output[7], message("other", errno.ENOTEMPTY));
    assert.equal(output[8], "ok");
    assert.equal(output[9], message("not found", errno.ENOENT));
    assert.equal(output[10], "ok:payload");
    assert.equal(output[11], "ok:2:a.txt|link");
    assert.equal(output[12], "ok");
    assert.equal(output[13], "ok:1:a.txt");
    assert.equal(output[14], message("not found", errno.ENOTDIR));
    assert.equal(readFileSync(join(cwd, "target", "a.txt"), "utf8"), "payload", "removing a link keeps its target");
    assert.ok(existsSync(join(cwd, "realdir")));
  }
  if (process.platform === "linux") {
    // A name that is not UTF-8 makes the whole listing InvalidEncoding (macOS cannot create such a name).
    const invalidNames = program("invalid-names", `
def main :: unit -> i32 = \\() ->
    let! listed = Dir.ls "invalid-names"
    do! say (names_text listed)
    0
`);
    for (const optimization of optimizations) {
      const cwd = scratch("invalid-names", optimization);
      const invalid = join(cwd, "invalid-names");
      mkdirSync(invalid);
      writeFileSync(Buffer.concat([Buffer.from(`${invalid}/`), Buffer.from([0x66, 0xff])]), "");
      assert.deepEqual(lines(run(invalidNames(optimization), cwd)), ["invalid encoding"]);
    }
  }

  // 9. Arguments, environment, and the working directory.
  const environment = program("environment", `
def main :: unit -> i32 = \\() ->
    let! args = Env.args ()
    do! say (names_text args)
    let! set = Env.var "TZ_E08"
    do! say (option_text set)
    let! unset = Env.var "TZ_E08_UNSET"
    do! say (option_text unset)
    let! equals = Env.var "A=B"
    do! say (option_text equals)
    let! empty = Env.var ""
    do! say (option_text empty)
    let! directory = Env.cwd ()
    do! say (text_text directory)
    0
`);
  for (const optimization of optimizations) {
    const cwd = scratch("environment", optimization);
    const result = run(environment(optimization), cwd, { args: ["\u03b1", "", "b c"], env: { TZ_E08: "v\u00e4rde" } });
    assert.deepEqual(lines(result), ["ok:3:\u03b1||b c", "some:v\u00e4rde", "none", "invalid input", "invalid input", `ok:${realpathSync(cwd)}`]);
    assert.deepEqual(lines(run(environment(optimization), cwd, { env: { TZ_E08: "" } })).slice(0, 2), ["ok:0:", "some:"]);
  }

  // 10-11. Clocks and operating-system randomness.
  const timing = program("timing", `
def clocks_text :: own Result<i64, Os.Error> -> own Result<i64, Os.Error> -> string
fn clocks_text before after =
    match (before, after) with
    | (Result.Ok first, Result.Ok second) -> "elapsed:" + str (second - first)
    | _ -> "failed"

def unix_text :: own Result<i64, Os.Error> -> string
fn unix_text result =
    match result with
    | Result.Ok value -> "unix:" + str value
    | Result.Error error -> Os.message (ref error)

def main :: unit -> i32 = \\() ->
    let! before = Time.mono ()
    let! slept = Time.msleep 50
    let! after = Time.mono ()
    let! unix = Time.unix ()
    let! negative = Time.msleep (-1)
    let! zero = Time.msleep 0
    do! say (clocks_text before after)
    do! say (unit_text slept)
    do! say (unix_text unix)
    do! say (unit_text negative)
    do! say (unit_text zero)
    0
`);
  const random = program("random", `
def pair_text :: own Result<[ubyte], Os.Error> -> own Result<[ubyte], Os.Error> -> string
fn pair_text first second =
    match (first, second) with
    | (Result.Ok left, Result.Ok right) ->
        "lengths:" + str left.length + "," + str right.length + " same:" + str (digits (ref left) == digits (ref right))
    | _ -> "failed"

def word_text :: own Result<i64u, Os.Error> -> string
fn word_text result =
    match result with
    | Result.Ok _ -> "word"
    | Result.Error error -> Os.message (ref error)

def main :: unit -> i32 = \\() ->
    let! none = Random.bytes 0
    do! say (bytes_text none)
    let! first = Random.bytes 1000
    let! second = Random.bytes 1000
    do! say (pair_text first second)
    let! negative = Random.bytes (-1)
    do! say (bytes_text negative)
    let! huge = Random.bytes 1073741825
    do! say (bytes_text huge)
    let! word = Random.next_u64 ()
    do! say (word_text word)
    let! large = Random.bytes 1048576
    do! say (length_text large)
    0
`);
  // C09: maps and sets keyed by a seed from the operating system behave like any other, and a flood of
  // keys that collide under the fixed mixing does not pile up in one cluster.
  const randomMaps = program("randommaps", `
def fill :: own HashMap<i64, i64> -> i64 -> HashMap<i64, i64>
fn fill start count =
    let mut map = start
    let mut index = 0
    while index < count do
        map = HashMap.insert (index * 7919 - 5000) index map
        index = index + 1
    map

def found :: ref HashMap<i64, i64> -> i64 -> i64
fn found map count =
    let mut total = 0
    let mut index = 0
    while index < count do
        let key = index * 7919 - 5000
        if HashMap.has key (ref map) && deref (HashMap.at key (ref map)) == index then total = total + 1
        index = index + 1
    total

def map_text :: own HashMap<i64, i64> -> string
fn map_text start =
    let map = fill start 2000
    let sum = HashMap.fold (\\total _key value -> total + deref value) 0 (ref map)
    $"len:{HashMap.len (ref map)} found:{found (ref map) 2000} sum:{sum}"

def tried_text :: own Result<HashMap<i64, i64>, Os.Error> -> string
fn tried_text made =
    match made with
    | Result.Ok map -> map_text map
    | Result.Error error -> Os.message (ref error)

def set_text :: own HashSet<string> -> string
fn set_text start =
    let mut set = start
    let mut index = 0
    while index < 500 do
        set = HashSet.insert (str index) set
        index = index + 1
    let mut present = 0
    index = 0
    while index < 1000 do
        let key = str index
        if HashSet.contains_ref (ref key) (ref set) then present = present + 1
        index = index + 1
    $"len:{HashSet.len (ref set)} present:{present}"

def flood_mix :: i64u -> i64
fn flood_mix hash =
    let first = (hash ^ (hash >>> 33)) * 0xff51afd7ed558ccd
    let second = (first ^ (first >>> 33)) * 0xc4ceb9fe1a85ec53
    (second ^ (second >>> 33)) as i64

def colliding_keys :: i64 -> Vec<i64>
fn colliding_keys count =
    let mut keys = Vec.with_cap count
    let mut candidate = 0
    while Vec.len (ref keys) < count do
        if ((flood_mix (Hash.hash (ref candidate))) & 2047) == 0 then keys = Vec.push_owned candidate keys
        candidate = candidate + 1
    keys

def flood_text :: own HashMap<i64, i64> -> string
fn flood_text start =
    let keys = colliding_keys 600
    let mut map = start
    let mut index = 0
    while index < Vec.len (ref keys) do
        map = HashMap.insert keys[index] index map
        index = index + 1
    if HashMap.len (ref map) == 600 && HashMap.longest_probe (ref map) <= 64 then "flood ok" else "flood bad"

def main :: unit -> i32 = \\() ->
    let! made = HashMap.randomized ()
    do! say (map_text made)
    let! tried = HashMap.try_randomized ()
    do! say (tried_text tried)
    let! set = HashSet.randomized ()
    do! say (set_text set)
    let! flooded = HashMap.randomized ()
    do! say (flood_text flooded)
    0
`);
  const randomMapLines = ["len:2000 found:2000 sum:1999000", "len:2000 found:2000 sum:1999000", "len:500 present:500", "flood ok"];
  // The Array functions whose generator is seeded by the operating system (random_shuffle, random_shuffle_in_place,
  // random_choice, random_choices, random_sample). The output is random, so the program prints properties: the
  // length, that the result is a permutation or only holds elements of the source, and that a sample has no repeats.
  const randomArrays = program("randomarrays", `
def same_elements :: ref [i64] -> ref [i64] -> bool
fn same_elements left right =
    let ordered_left = Array.sort left
    let ordered_right = Array.sort right
    Array.equal (ref ordered_left) (ref ordered_right)

def members :: ref [i64] -> ref [i64] -> bool
fn members picked source = Array.forall (\\item -> Array.contains item source) picked

def shuffle_text :: own Result<[i64], Os.Error> -> ref [i64] -> string
fn shuffle_text result source =
    match result with
    | Result.Ok shuffled -> "length:" + str shuffled.length + " permutation:" + str (same_elements (ref shuffled) source)
    | Result.Error error -> Os.message (ref error)

def choice_text :: own Result<i64, Os.Error> -> ref [i64] -> string
fn choice_text result source =
    match result with
    | Result.Ok value -> "member:" + str (Array.contains value source)
    | Result.Error error -> Os.message (ref error)

def picked_text :: own Result<[i64], Os.Error> -> ref [i64] -> string
fn picked_text result source =
    match result with
    | Result.Ok picked -> "length:" + str picked.length + " members:" + str (members (ref picked) source)
    | Result.Error error -> Os.message (ref error)

def sample_text :: own Result<[i64], Os.Error> -> ref [i64] -> string
fn sample_text result source =
    match result with
    | Result.Ok picked ->
        let kept = Array.distinct picked
        "length:" + str picked.length + " members:" + str (members (ref picked) source) + " distinct:" + str (kept.length == picked.length)
    | Result.Error error -> Os.message (ref error)

def words_text :: own Result<[string], Os.Error> -> string
fn words_text result =
    match result with
    | Result.Ok words ->
        let letters = Array.foldr (\\total word -> total + word.length) 0 words
        "length:" + str words.length + " letters:" + str letters
    | Result.Error error -> Os.message (ref error)

def main :: unit -> i32 = \\() ->
    let source = new [i64](200, \\i -> i * 3)
    let! shuffled = Array.random_shuffle source
    do! say (shuffle_text shuffled (ref source))
    let! moved = Array.random_shuffle_mut source
    do! say (shuffle_text moved (ref source))
    let! choice = Array.random_choice source
    do! say (choice_text choice (ref source))
    let! choices = Array.random_choices 50 source
    do! say (picked_text choices (ref source))
    let! sample = Array.random_sample 20 source
    do! say (sample_text sample (ref source))
    let! none = Array.random_choices 0 source
    do! say (picked_text none (ref source))
    let words = ["a", "bb", "ccc", "dddd"]
    let! mixed = Array.random_shuffle_mut words
    do! say (words_text mixed)
    0
`);
  const randomArrayLines = [
    "length:200 permutation:true", "length:200 permutation:true", "member:true", "length:50 members:true",
    "length:20 members:true distinct:true", "length:0 members:true", "length:4 letters:10",
  ];
  // The same for the List functions that seed their generator from the operating system (random_shuffle,
  // random_choice, random_choices, random_sample).
  const randomLists = program("randomlists", `
def same_elements :: ref [|i64|] -> ref [|i64|] -> bool
fn same_elements left right =
    let ordered_left = List.sort left
    let ordered_right = List.sort right
    ordered_left == ordered_right

def members :: ref [|i64|] -> ref [|i64|] -> bool
fn members picked source = List.forall (\\item -> List.contains item source) picked

def shuffle_text :: own Result<[|i64|], Os.Error> -> ref [|i64|] -> string
fn shuffle_text result source =
    match result with
    | Result.Ok shuffled -> "length:" + str shuffled.length + " permutation:" + str (same_elements (ref shuffled) source)
    | Result.Error error -> Os.message (ref error)

def choice_text :: own Result<i64, Os.Error> -> ref [|i64|] -> string
fn choice_text result source =
    match result with
    | Result.Ok value -> "member:" + str (List.contains value source)
    | Result.Error error -> Os.message (ref error)

def picked_text :: own Result<[|i64|], Os.Error> -> ref [|i64|] -> string
fn picked_text result source =
    match result with
    | Result.Ok picked -> "length:" + str picked.length + " members:" + str (members (ref picked) source)
    | Result.Error error -> Os.message (ref error)

def sample_text :: own Result<[|i64|], Os.Error> -> ref [|i64|] -> string
fn sample_text result source =
    match result with
    | Result.Ok picked ->
        let kept = List.distinct picked
        "length:" + str picked.length + " members:" + str (members (ref picked) source) + " distinct:" + str (kept.length == picked.length)
    | Result.Error error -> Os.message (ref error)

def main :: unit -> i32 = \\() ->
    let source = new [|i64|](200, \\i -> i * 3)
    let! shuffled = List.random_shuffle source
    do! say (shuffle_text shuffled (ref source))
    let! choice = List.random_choice source
    do! say (choice_text choice (ref source))
    let! choices = List.random_choices 50 source
    do! say (picked_text choices (ref source))
    let! sample = List.random_sample 20 source
    do! say (sample_text sample (ref source))
    let! none = List.random_choices 0 source
    do! say (picked_text none (ref source))
    0
`);
  const randomListLines = [
    "length:200 permutation:true", "member:true", "length:50 members:true",
    "length:20 members:true distinct:true", "length:0 members:true",
  ];
  for (const optimization of optimizations) {
    const cwd = scratch("timing", optimization);
    const output = lines(run(timing(optimization), cwd));
    assert.ok(BigInt(output[0].slice("elapsed:".length)) >= 50_000_000n, output[0]);
    assert.equal(output[1], "ok");
    const difference = BigInt(output[2].slice("unix:".length)) - BigInt(Date.now()) * 1_000_000n;
    assert.ok(difference < 60_000_000_000n && difference > -60_000_000_000n, output[2]);
    assert.deepEqual(output.slice(3), ["invalid input", "ok"]);
    assert.deepEqual(lines(run(random(optimization), cwd)), [
      "ok:", "lengths:1000,1000 same:false", "invalid input", "invalid input", "word", "length:1048576",
    ]);
    assert.deepEqual(lines(run(randomMaps(optimization), cwd)), randomMapLines);
    assert.deepEqual(lines(run(randomArrays(optimization), cwd)), randomArrayLines);
    assert.deepEqual(lines(run(randomLists(optimization), cwd)), randomListLines);
  }

  // 12. PCG-XSH-RR 64/32 against the published pcg-c-basic demonstration output and a BigInt reference.
  const mask = (1n << 64n) - 1n;
  const pcg = (seed, sequence) => {
    const increment = ((sequence << 1n) | 1n) & mask;
    const step = state => (state * 6364136223846793005n + increment) & mask;
    let state = step(0n);
    state = step((state + seed) & mask);
    return () => {
      const old = state;
      state = step(old);
      const shifted = Number((((old >> 18n) ^ old) >> 27n) & 0xffffffffn);
      const rotation = Number(old >> 59n);
      return ((shifted >>> rotation) | (shifted << ((-rotation) & 31))) >>> 0;
    };
  };
  const published = [0xa15c02b7, 0x7b47f409, 0xba1d3330, 0x83d2f293, 0xbfa4784b, 0xcbed606e];
  const reference = pcg(42n, 54n);
  assert.deepEqual(published.map(() => reference()), published, "the reference matches pcg-c-basic");
  const generator = program("pcg", `
def words :: unit -> string
fn words _unit =
    let mut state = Random.pcg 42i64u 54i64u
    let mut out = ""
    let mut index = 0
    while index < 6 do
        match Random.pcg_next_u32 state with
        | (value, next) ->
            out = out + str value + " "
            state = next
        index = index + 1
    out

def longs :: unit -> string
fn longs _unit =
    let mut state = Random.pcg 42i64u 54i64u
    let mut out = ""
    let mut index = 0
    while index < 3 do
        match Random.pcg_next_u64 state with
        | (value, next) ->
            out = out + str value + " "
            state = next
        index = index + 1
    out

def zero :: unit -> string
fn zero _unit =
    match Random.pcg_next_u32 (Random.pcg 0i64u 0i64u) with
    | (value, _) -> str value

def main :: unit -> i32 = \\() ->
    do! say (words ())
    do! say (longs ())
    do! say (zero ())
    0
`);
  for (const optimization of optimizations) {
    const output = lines(run(generator(optimization), scratch("pcg", optimization)));
    const again = pcg(42n, 54n);
    const wide = [0, 1, 2].map(() => (BigInt(again()) << 32n) | BigInt(again()));
    assert.equal(output[0], `${published.join(" ")} `);
    assert.equal(output[1], `${wide.join(" ")} `);
    assert.equal(output[2], String(pcg(0n, 0n)()));
  }

  // 14. `main`'s value is the exit code.
  for (const [value, status] of [["3i32", 3], ["0i32", 0], ["256i32", 0]]) {
    const name = `exit-${value}`;
    const code = program(name, `def main :: unit -> i32 = \\() ->\n    do! say "done"\n    ${value}\n`);
    for (const optimization of optimizations) {
      assert.equal(run(code(optimization), scratch(name, optimization), { status }).stdout, "done\n");
    }
  }
  // A `main` without effects uses no IO runtime and still sets the exit code.
  const pure = program("exit-pure", "def main :: unit -> i32 = \\() -> 5\n");
  for (const optimization of optimizations) {
    assert.equal(run(pure(optimization), scratch("exit-pure", optimization), { status: 5 }).stdout, "");
  }
  {
    const directory = join(root, "project-exit-3i32");
    const failed = execute(compiler, ["run", directory], {}, false);
    assert.equal(failed.status, 1);
    assert.match(failed.stderr, /E2005.*program exited with code 3/s);
    const json = execute(compiler, ["run", directory, "--json"], {}, false);
    const diagnostic = JSON.parse(json.stderr.trim());
    assert.equal(diagnostic.code, "E2005");
    assert.match(diagnostic.message, /program exited with code 3/);
    assert.equal(execute(compiler, ["run", join(root, "project-exit-0i32")]).stdout, "done\n");
  }

  // 14b. `def main :: Array<string> -> i32` receives the arguments after the program name, decoded from UTF-8;
  // an invalid sequence becomes U+FFFD. `Env.args` still reports invalid UTF-8 as InvalidEncoding.
  const argumentsProgram = program("arguments", `def main :: Array<string> -> i32 = \\args ->
    let separator = "]["
    do! say ("[" + String.join (ref separator) (ref args) + "]")
    let! all = Env.args ()
    do! say (names_text all)
    args.length as i32
`);
  for (const optimization of optimizations) {
    const cwd = scratch("arguments", optimization);
    const plain = run(argumentsProgram(optimization), cwd, { args: ["\u03b1", "", "b c"], status: 3 });
    assert.deepEqual(lines(plain), ["[\u03b1][][b c]", "ok:3:\u03b1||b c"]);
    assert.deepEqual(lines(run(argumentsProgram(optimization), cwd)), ["[]", "ok:0:"]);
    // A shell passes the bytes as they are, where Node would encode a string as UTF-8.
    const raw = execute("/bin/sh", ["-c", `"$0" "$(printf 'a\\377\\340\\200b')"`, argumentsProgram(optimization)], { cwd }, false);
    assert.equal(raw.status, 1, raw.stderr);
    assert.deepEqual(lines(raw), ["[a\ufffd\ufffd\ufffdb]", "invalid encoding"]);
  }

  // 15. The default wasm targets reject the operating-system APIs and write no output.
  for (const emit of ["wasm", "llvm", "object"]) {
    for (const optimization of optimizations) {
      const output = join(root, `rejected-${emit}${optimization}`);
      const result = execute(compiler, ["build", join(root, "project-files"), "--target", "wasm32", "--emit", emit, optimization, "-o", output], {}, false);
      assert.equal(result.status, 1, result.stderr);
      assert.match(result.stderr, /E2000.*wasm output cannot use the File, Dir, Env, Time, Random, or Process operating-system APIs/s);
      assert.ok(!existsSync(output));
    }
  }
  // A map keyed by an operating-system seed is one of those APIs; a map keyed by a given seed is not.
  for (const optimization of optimizations) {
    const output = join(root, `rejected-randommaps${optimization}`);
    const result = execute(compiler, ["build", join(root, "project-randommaps"), "--target", "wasm32", optimization, "-o", output], {}, false);
    assert.equal(result.status, 1, result.stderr);
    assert.match(result.stderr, /E2000.*Random/s);
    assert.ok(!existsSync(output));
  }
  // So are the Array functions that seed their generator from the operating system; the `_by` and `_with` forms are not.
  // The List functions that do the same are rejected in the same way.
  for (const name of ["randomarrays", "randomlists"]) {
    for (const optimization of optimizations) {
      const output = join(root, `rejected-${name}${optimization}`);
      const result = execute(compiler, ["build", join(root, `project-${name}`), "--target", "wasm32", optimization, "-o", output], {}, false);
      assert.equal(result.status, 1, result.stderr);
      assert.match(result.stderr, /E2000.*Random/s);
      assert.ok(!existsSync(output));
    }
  }

  // 13. Path and Os are pure: they build for wasm32 without imports and agree with native.
  const pathText = `
def show :: own Maybe<string> -> string
fn show value =
    match value with
    | Maybe.Some text -> "Some " + text
    | Maybe.None -> "None"

def copy :: ref string -> string
fn copy text = Maybe.get (String.slice 0 text.length text)

def joined :: own string -> own string -> string
fn joined left right = Path.join (ref left) (ref right)

def report :: unit -> string
fn report _unit =
    let mut out = ""
    out = out + joined "a" "b" + "\\n" + joined "a/" "b" + "\\n" + joined "" "b" + "\\n" + joined "a" "/etc" + "\\n"
    for path in ["a/b/c", "/a", "a", "/", "", "a/b/"] do
        out = out + "parent " + copy path + " -> " + show (Path.up path) + "\\n"
    for path in ["a/b.txt", "a/..", ".", "/", "", "a/b/"] do
        out = out + "name " + copy path + " -> " + show (Path.base path) + "\\n"
    for path in ["a.tar.gz", ".bashrc", "a.", "a/b.d/c"] do
        out = out + "ext " + copy path + " -> " + show (Path.ext path) + "\\n"
    let permission = Os.error_of_status ((2i64 <<< 32) | 13i64)
    out = out + Os.message (ref permission) + "\\n"
    let plain = Os.error_of_status (7i64 <<< 32)
    out + Os.message (ref plain) + "\\n"

def digest :: own string -> i64
fn digest text =
    let mut hash = 0
    let mut index = 0
    while index < text.length do
        hash = (hash * 131 + (text[index] as i64)) % 1000000007
        index = index + 1
    hash
`;
  const expectedPaths = [
    "a/b", "a/b", "b", "a//etc",
    "parent a/b/c -> Some a/b", "parent /a -> Some /", "parent a -> None", "parent / -> None", "parent  -> None", "parent a/b/ -> Some a",
    "name a/b.txt -> Some b.txt", "name a/.. -> None", "name . -> None", "name / -> None", "name  -> None", "name a/b/ -> Some b",
    "ext a.tar.gz -> Some gz", "ext .bashrc -> None", "ext a. -> Some ", "ext a/b.d/c -> None",
    "permission denied (os error 13)", "other",
  ].join("\n") + "\n";
  const paths = program("paths", `${pathText}\ndef main :: unit -> i32 = \\() ->\n    do! IO.print (report ())\n    0\n`);
  const exported = join(root, "project-paths-wasm");
  mkdirSync(exported, { recursive: true });
  writeFileSync(join(exported, "Main.tz"), `${pathText}\nexport def path_digest :: i64 -> i64\nfn path_digest n = digest (report ()) + n\n`);
  let expectedDigest = 0n;
  for (let index = 0; index < expectedPaths.length; index++) expectedDigest = (expectedDigest * 131n + BigInt(expectedPaths.charCodeAt(index))) % 1000000007n;
  for (const optimization of optimizations) {
    assert.equal(run(paths(optimization), scratch("paths", optimization)).stdout, expectedPaths);
    const wasm = join(root, `paths${optimization}.wasm`);
    execute(compiler, ["build", exported, "--target", "wasm32", optimization, "-o", wasm]);
    const module = new WebAssembly.Module(readFileSync(wasm));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    assert.equal(new WebAssembly.Instance(module).exports.tz_path_digest(0n), expectedDigest);
  }

  // 17. File.Handle: streaming reads and writes, misuse errors, stale handles, and no leaked descriptors.
  const handles = program("handles", `
def opened_text :: own Result<File.Handle, Os.Error> -> string
fn opened_text result =
    match result with
    | Result.Ok _ -> "opened"
    | Result.Error error -> Os.message (ref error)

def with_handle :: own Result<File.Handle, Os.Error> -> own (File.Handle -> IO<string>) -> IO<string>
fn with_handle opened next =
    match opened with
    | Result.Ok handle -> next handle
    | Result.Error error -> IO.pure (Os.message (ref error))

def writer :: own File.Handle -> IO<string>
fn writer handle = IO {
    let! first = File.write handle [104ubyte, 195ubyte]
    let! second = File.write handle [169ubyte, 108ubyte, 108ubyte, 111ubyte]
    let! flushed = File.flush handle
    let! closed = File.close handle
    let! stale = File.write handle [1ubyte]
    let! again = File.close handle
    return unit_text first + "," + unit_text second + "," + unit_text flushed + "," + unit_text closed + "," + unit_text stale + "," + unit_text again
}

def appender :: own File.Handle -> IO<string>
fn appender handle = IO {
    let! added = File.write handle [33ubyte]
    let! closed = File.close handle
    return unit_text added + "," + unit_text closed
}

def rec drain :: own File.Handle -> i64 -> IO<string>
fn rec drain handle total = IO {
    let! chunk = File.read handle 4
    return! match chunk with
        | Result.Ok bytes -> if bytes.length == 0 then IO.pure ("total:" + str total) else drain handle (total + bytes.length)
        | Result.Error error -> IO.pure (Os.message (ref error))
}

def drain_all :: own File.Handle -> IO<string>
fn drain_all handle = IO.bind (\\text -> IO.map (\\closed -> text + "," + unit_text closed) (File.close handle)) (drain handle 0)

def read_checks :: own File.Handle -> IO<string>
fn read_checks handle = IO {
    let! negative = File.read handle (-1)
    let! huge = File.read handle 1073741825
    let! zero = File.read handle 0
    let! wrong = File.write handle [1ubyte]
    let! part = File.read handle 2
    let! closed = File.close handle
    return bytes_text negative + "," + bytes_text huge + "," + bytes_text zero + "," + unit_text wrong + "," + bytes_text part + "," + unit_text closed
}

def write_checks :: own File.Handle -> IO<string>
fn write_checks handle = IO {
    let! wrong = File.read handle 1
    let! closed = File.close handle
    return bytes_text wrong + "," + unit_text closed
}

def reread :: own File.Handle -> IO<string>
fn reread handle = IO.bind (\\bytes -> IO.map (\\closed -> bytes_text bytes + "," + unit_text closed) (File.close handle)) (File.read handle 2)

def after_close :: own File.Handle -> IO<string>
fn after_close first = IO {
    let! closed = File.close first
    let! second = File.open "data.txt" File.Read
    let! stale = File.read first 4
    let! live = with_handle second reread
    return unit_text closed + "," + bytes_text stale + "," + live
}

def main :: unit -> i32 = \\() ->
    let! created = File.open "stream.txt" File.Write
    let! a = with_handle created writer
    do! say a
    let! appending = File.open "stream.txt" File.Append
    let! b = with_handle appending appender
    do! say b
    let! reading = File.open "stream.txt" File.Read
    let! c = with_handle reading drain_all
    do! say c
    let! existing = File.open "stream.txt" File.CreateNew
    do! say (opened_text existing)
    let! fresh = File.open "fresh.txt" File.CreateNew
    let! d = with_handle fresh (\\handle -> IO.map unit_text (File.close handle))
    do! say d
    let! missing = File.open "missing.txt" File.Read
    do! say (opened_text missing)
    let! folder = File.open "folder" File.Read
    do! say (opened_text folder)
    let! locked = File.open "folder/x/y" File.Write
    do! say (opened_text locked)
    let! data = File.open "data.txt" File.Read
    let! e = with_handle data read_checks
    do! say e
    let! output = File.open "output.txt" File.Write
    let! f = with_handle output write_checks
    do! say f
    let! earlier = File.open "data.txt" File.Read
    let! g = with_handle earlier after_close
    do! say g
    0
`);
  for (const optimization of optimizations) {
    const cwd = scratch("handles", optimization);
    mkdirSync(join(cwd, "folder"));
    writeFileSync(join(cwd, "data.txt"), "abcdef");
    const output = lines(run(handles(optimization), cwd));
    assert.deepEqual(output, [
      `ok,ok,ok,ok,${message("invalid input", errno.EBADF)},${message("invalid input", errno.EBADF)}`,
      "ok,ok",
      "total:7,ok",
      message("already exists", errno.EEXIST),
      "ok",
      message("not found", errno.ENOENT),
      message("invalid input", errno.EISDIR),
      message("not found", errno.ENOENT),
      `invalid input,invalid input,ok:,${message("invalid input", errno.EBADF)},ok:97,98,ok`,
      `${message("invalid input", errno.EBADF)},ok`,
      `ok,${message("invalid input", errno.EBADF)},ok:97,98,ok`,
    ]);
    assert.equal(readFileSync(join(cwd, "stream.txt"), "utf8"), "h\u00e9llo!");
    assert.equal(readFileSync(join(cwd, "fresh.txt")).length, 0);
  }

  const descriptors = program("descriptors", `
def count :: unit -> IO<i64>
fn count _unit = IO {
    let! where = Env.var "TZ_FD_DIR"
    return! match where with
        | Result.Ok (Maybe.Some path) -> IO.map length_of (Dir.ls path)
        | _ -> IO.pure (-1)
}

def length_of :: own Result<[string], Os.Error> -> i64
fn length_of result =
    match result with
    | Result.Ok names -> names.length
    | Result.Error _ -> -1

def failed :: own Result<unit, Os.Error> -> i64
fn failed result =
    match result with
    | Result.Ok _ -> 0
    | Result.Error _ -> 1

def rec churn :: i64 -> i64 -> IO<i64>
fn rec churn remaining failures =
    if remaining <= 0 then IO.pure failures
    else IO.bind (\\opened ->
        match opened with
        | Result.Ok handle -> IO.bind (\\closed -> churn (remaining - 1) (failures + failed closed)) (File.close handle)
        | Result.Error _ -> churn (remaining - 1) (failures + 1)) (File.open "data.txt" File.Read)

def both :: own File.Handle -> own File.Handle -> own File.Handle -> IO<i64>
fn both a b c = IO {
    let! during = count ()
    let! x = File.close a
    let! y = File.close b
    let! z = File.close c
    return during + failed x + failed y + failed z
}

def hold :: own Result<File.Handle, Os.Error> -> own Result<File.Handle, Os.Error> -> own Result<File.Handle, Os.Error> -> IO<i64>
fn hold a b c =
    match (a, b, c) with
    | (Result.Ok x, Result.Ok y, Result.Ok z) -> both x y z
    | _ -> IO.pure (-1)

def scoped_text :: own Result<Result<unit, Os.Error>, Os.Error> -> string
fn scoped_text result =
    match result with
    | Result.Ok (Result.Ok _) -> "ok"
    | Result.Ok (Result.Error error) -> "inner:" + Os.message (ref error)
    | Result.Error error -> "outer:" + Os.message (ref error)

def scoped_bytes :: own Result<Result<[ubyte], Os.Error>, Os.Error> -> string
fn scoped_bytes result =
    match result with
    | Result.Ok (Result.Ok bytes) -> "bytes:" + str bytes.length
    | Result.Ok (Result.Error error) -> "inner:" + Os.message (ref error)
    | Result.Error error -> "outer:" + Os.message (ref error)

def main :: unit -> i32 = \\() ->
    let! before = count ()
    let! failures = churn 1500 0
    let! after = count ()
    do! say ("churn:" + str failures + " same:" + str (before == after))
    let! a = File.open "data.txt" File.Read
    let! b = File.open "data.txt" File.Read
    let! c = File.open "data.txt" File.Read
    let! during = hold a b c
    let! settled = count ()
    do! say ("hold:" + str (during - before) + " same:" + str (before == settled))
    let! scoped = File.with_open "scoped.txt" File.Write (\\handle -> File.write handle [97ubyte])
    do! say (scoped_text scoped)
    let! inner = File.with_open "scoped.txt" File.Write (\\handle -> File.read handle 1)
    do! say (scoped_bytes inner)
    let! outer = File.with_open "nope.txt" File.Read (\\handle -> File.read handle 1)
    do! say (scoped_bytes outer)
    let! reread = File.with_open "scoped.txt" File.Read (\\handle -> File.read handle 8)
    do! say (scoped_bytes reread)
    let! last = count ()
    do! say ("scoped same:" + str (before == last))
    0
`);
  const fdDirectory = process.platform === "linux" ? "/proc/self/fd" : "/dev/fd";
  for (const optimization of optimizations) {
    const cwd = scratch("descriptors", optimization);
    writeFileSync(join(cwd, "data.txt"), "abcdef");
    const output = lines(run(descriptors(optimization), cwd, { env: { TZ_FD_DIR: fdDirectory } }));
    assert.deepEqual(output, [
      "churn:0 same:true", "hold:3 same:true", "ok", `inner:${message("invalid input", errno.EBADF)}`,
      `outer:${message("not found", errno.ENOENT)}`, "bytes:0",
      "scoped same:true",
    ]);
    // The write through with_open reached the file; the later truncating open emptied it.
    assert.equal(readFileSync(join(cwd, "scoped.txt")).length, 0);
  }

  // 19. File.stat and File.lstat against Node's stat, including clamped kinds and failures.
  const metadataProgram = program("metadata", `
def kind_text :: File.EntryKind -> string
fn kind_text kind =
    match kind with
    | File.Regular -> "file"
    | File.Directory -> "dir"
    | File.Symlink -> "link"
    | File.Other -> "other"

def meta_text :: own Result<File.Metadata, Os.Error> -> string
fn meta_text result =
    match result with
    | Result.Ok meta -> kind_text meta.kind + " " + str meta.size + " " + str meta.modified_ns
    | Result.Error error -> Os.message (ref error)

def main :: unit -> i32 = \\() ->
    let! file = File.stat "data.txt"
    do! say (meta_text file)
    let! folder = File.stat "folder"
    do! say (meta_text folder)
    let! link = File.stat "link"
    do! say (meta_text link)
    let! raw = File.lstat "link"
    do! say (meta_text raw)
    let! broken = File.stat "broken"
    do! say (meta_text broken)
    let! raw_broken = File.lstat "broken"
    do! say (meta_text raw_broken)
    let! missing = File.stat "missing"
    do! say (meta_text missing)
    let! nul = File.stat "a\\0b"
    do! say (meta_text nul)
    let! surrogate = File.stat "\\uD800"
    do! say (meta_text surrogate)
    let! pipe = File.stat "pipe"
    do! say (meta_text pipe)
    let! stamped = File.stat "stamped.txt"
    do! say (meta_text stamped)
    0
`);
  const prepareMetadata = cwd => {
    writeFileSync(join(cwd, "data.txt"), "hello");
    mkdirSync(join(cwd, "folder"));
    symlinkSync("data.txt", join(cwd, "link"));
    symlinkSync("gone.txt", join(cwd, "broken"));
    execute("mkfifo", [join(cwd, "pipe")]);
    writeFileSync(join(cwd, "stamped.txt"), "abc");
    utimesSync(join(cwd, "stamped.txt"), 1700000000, 1700000000.25);
  };
  const statLine = (path, kind, follow = true) => {
    const stat = (follow ? statSync : lstatSync)(path, { bigint: true });
    return `${kind} ${stat.size} ${stat.mtimeNs}`;
  };
  for (const optimization of optimizations) {
    const cwd = scratch("metadata", optimization);
    prepareMetadata(cwd);
    const output = lines(run(metadataProgram(optimization), cwd));
    assert.deepEqual(output, [
      statLine(join(cwd, "data.txt"), "file"), statLine(join(cwd, "folder"), "dir"), statLine(join(cwd, "link"), "file"),
      statLine(join(cwd, "link"), "link", false), message("not found", errno.ENOENT), statLine(join(cwd, "broken"), "link", false),
      message("not found", errno.ENOENT), "invalid input", "invalid encoding", statLine(join(cwd, "pipe"), "other"),
      "file 3 1700000000250000000",
    ]);
  }

  // 20. Dir.walk against a reference walk: pre-order, UTF-8 byte order, symbolic links listed but never followed.
  const walks = program("walks", `
def main :: unit -> i32 = \\() ->
    let! everything = Dir.walk "root"
    do! say (names_text everything)
    let! empty = Dir.walk "root/empty"
    do! say (names_text empty)
    let! missing = Dir.walk "absent"
    do! say (names_text missing)
    let! file = Dir.walk "root/a.txt"
    do! say (names_text file)
    let! locked = Dir.walk "locked"
    do! say (names_text locked)
    let! partial = Dir.walk "partial"
    do! say (names_text partial)
    0
`);
  const prepareWalk = cwd => {
    const root = join(cwd, "root");
    mkdirSync(join(root, "b", "y"), { recursive: true });
    mkdirSync(join(root, "empty"));
    mkdirSync(join(root, "\u00e9"));
    for (const path of ["a.txt", "b/x", "b/y/z.txt", "\u00e9/inner", "\uff61", "\u{1f600}", "c"]) writeFileSync(join(root, path), "");
    symlinkSync("..", join(root, "loop"));
    symlinkSync("b", join(root, "dirlink"));
    mkdirSync(join(cwd, "locked"));
    chmodSync(join(cwd, "locked"), 0o000);
    mkdirSync(join(cwd, "partial", "ok"), { recursive: true });
    writeFileSync(join(cwd, "partial", "ok", "file"), "");
    mkdirSync(join(cwd, "partial", "zdeny"));
    chmodSync(join(cwd, "partial", "zdeny"), 0o000);
  };
  const walkReference = (directory, prefix = "") => readdirSync(directory)
    .sort((left, right) => Buffer.compare(Buffer.from(left), Buffer.from(right)))
    .flatMap(name => {
      const relative = `${prefix}${name}`, stat = lstatSync(join(directory, name));
      return [relative, ...(stat.isDirectory() ? walkReference(join(directory, name), `${relative}/`) : [])];
    });
  const restoreWalk = cwd => {
    chmodSync(join(cwd, "locked"), 0o700);
    chmodSync(join(cwd, "partial", "zdeny"), 0o700);
  };
  for (const optimization of optimizations) {
    const cwd = scratch("walks", optimization);
    prepareWalk(cwd);
    const expected = walkReference(join(cwd, "root"));
    assert.ok(expected.includes("loop") && !expected.some(name => name.startsWith("loop/")), "links are not followed");
    assert.ok(expected.indexOf("\uff61") < expected.indexOf("\u{1f600}"), "byte order, not UTF-16 order");
    const output = lines(run(walks(optimization), cwd));
    assert.equal(output[0], `ok:${expected.length}:${expected.join("|")}`);
    assert.equal(output[1], "ok:0:");
    assert.equal(output[2], message("not found", errno.ENOENT));
    assert.equal(output[3], message("not found", errno.ENOTDIR));
    if (rootUser) console.log("OS: skipping the unreadable directory cases because the tests run as root");
    else {
      assert.equal(output[4], message("permission denied", errno.EACCES));
      assert.equal(output[5], message("permission denied", errno.EACCES));
    }
    restoreWalk(cwd);
  }

  // 21. Process.run: no shell, exact arguments and streams, exit codes and signals, and no hanging on large data.
  const processes = program("processes", `
def text_of :: ref [ubyte] -> string
fn text_of bytes =
    match Os.decode (Array.sub 0 bytes.length bytes) with
    | Result.Ok text -> text
    | Result.Error _ -> "<binary>"

def output_text :: own Result<Process.Output, Os.Error> -> string
fn output_text result =
    match result with
    | Result.Ok output -> "code=" + str output.code + " signal=" + str output.signal + " out=[" + text_of (ref output.stdout) + "] err=[" + text_of (ref output.stderr) + "]"
    | Result.Error error -> Os.message (ref error)

def sizes_text :: own Result<Process.Output, Os.Error> -> string
fn sizes_text result =
    match result with
    | Result.Ok output -> "code=" + str output.code + " out=" + str output.stdout.length + " err=" + str output.stderr.length
    | Result.Error error -> Os.message (ref error)

def same_text :: own Result<Process.Output, Os.Error> -> own [ubyte] -> string
fn same_text result input =
    match result with
    | Result.Ok output -> "code=" + str output.code + " same=" + str (Array.equal (ref input) (ref output.stdout)) + " length=" + str output.stdout.length
    | Result.Error error -> Os.message (ref error)

def big_input :: unit -> [ubyte]
fn big_input _unit = new [ubyte](1048576, \\index -> ((index * 7 + index / 256) % 256) as ubyte)

def run_say :: own string -> own [string] -> own [ubyte] -> IO<unit>
fn run_say program args input = IO.bind (\\result -> say (output_text result)) (Process.run program args input)

def count :: unit -> IO<i64>
fn count _unit = IO {
    let! where = Env.var "TZ_FD_DIR"
    return! match where with
        | Result.Ok (Maybe.Some path) -> IO.map length_of (Dir.ls path)
        | _ -> IO.pure (-1)
}

def length_of :: own Result<[string], Os.Error> -> i64
fn length_of result =
    match result with
    | Result.Ok names -> names.length
    | Result.Error _ -> -1

def rec spawn_many :: i64 -> i64 -> IO<i64>
fn rec spawn_many remaining failures =
    if remaining <= 0 then IO.pure failures
    else IO.bind (\\result ->
        match result with
        | Result.Ok _ -> spawn_many (remaining - 1) failures
        | Result.Error _ -> spawn_many (remaining - 1) (failures + 1)) (Process.run "true" [] [])

def main :: unit -> i32 = \\() ->
    let nothing: [ubyte] = []
    do! run_say "/bin/sh" ["-c", "for a; do printf '[%s]' \\"$a\\"; done", "sh", "a b", "; touch pwned", "", "$HOME", "\\u00e9"] nothing
    do! run_say "cat" [] [104ubyte, 105ubyte]
    do! run_say "/bin/sh" ["-c", "printf out; printf err >&2"] nothing
    do! run_say "/bin/sh" ["-c", "exit 7"] nothing
    do! run_say "/bin/sh" ["-c", "kill -9 $$"] nothing
    do! run_say "/bin/sh" ["-c", "kill -15 $$"] nothing
    do! run_say "definitely-not-a-program" [] nothing
    do! run_say "./plain.txt" [] nothing
    do! run_say "a\\0b" [] nothing
    do! run_say "/bin/sh" ["x\\0y"] nothing
    do! run_say "/bin/sh" ["\\uD800"] nothing
    do! run_say "" [] nothing
    do! run_say "/bin/sh" ["-c", "printf %s \\"$TZ_E08\\""] nothing
    do! run_say "/bin/sh" ["-c", "printf %s \\"$(pwd -P)\\""] nothing
    let! echoed = Process.run "cat" [] (big_input ())
    do! say (same_text echoed (big_input ()))
    let! ignored = Process.run "/bin/sh" ["-c", "exit 0"] (big_input ())
    do! say (sizes_text ignored)
    let! large = Process.run "/bin/sh" ["-c", "head -c 5000000 /dev/zero"] nothing
    do! say (sizes_text large)
    let! both = Process.run "/bin/sh" ["-c", "head -c 300000 /dev/zero; head -c 300000 /dev/zero >&2"] nothing
    do! say (sizes_text both)
    do! run_say "/bin/sh" ["-c", "head -c 1073741825 /dev/zero"] nothing
    do! run_say "/bin/sh" ["-c", "yes"] nothing
    let! before = count ()
    let! failures = spawn_many 300 0
    let! after = count ()
    do! say ("spawned failures:" + str failures + " same:" + str (before == after))
    0
`);
  for (const optimization of optimizations) {
    const cwd = scratch("processes", optimization);
    writeFileSync(join(cwd, "plain.txt"), "not a program");
    chmodSync(join(cwd, "plain.txt"), 0o644);
    const output = lines(run(processes(optimization), cwd, { env: { TZ_E08: "v\u00e4rde", TZ_FD_DIR: process.platform === "linux" ? "/proc/self/fd" : "/dev/fd" } }));
    assert.deepEqual(output, [
      "code=0 signal=0 out=[[a b][; touch pwned][][$HOME][\u00e9]] err=[]",
      "code=0 signal=0 out=[hi] err=[]",
      "code=0 signal=0 out=[out] err=[err]",
      "code=7 signal=0 out=[] err=[]",
      "code=-1 signal=9 out=[] err=[]",
      "code=-1 signal=15 out=[] err=[]",
      message("not found", errno.ENOENT),
      message("permission denied", errno.EACCES),
      "invalid input", "invalid input", "invalid encoding", "invalid input",
      "code=0 signal=0 out=[v\u00e4rde] err=[]",
      `code=0 signal=0 out=[${realpathSync(cwd)}] err=[]`,
      "code=0 same=true length=1048576",
      "code=0 out=0 err=0",
      "code=0 out=5000000 err=0",
      "code=0 out=300000 err=300000",
      // The output of both streams together stops at 2^30 bytes: the child is killed and the call fails, even for a child that never stops writing.
      message("other", errno.EFBIG),
      message("other", errno.EFBIG),
      "spawned failures:0 same:true",
    ]);
    assert.ok(!existsSync(join(cwd, "pwned")), "an argument is never run as shell code");
  }

  // GC98: overlapping Process.run calls must neither kill the process with SIGPIPE nor leak SIG_IGN to children.
  const processOverlap = program("process_overlap", `
def run_script :: own string -> i64 -> i32 = \\script size ->
    let! ran = Process.run "sh" ["-c", script] (Array.create size 10uy)
    match ran with
    | Result.Ok output -> output.code
    | Result.Error _ -> -1

def main :: unit -> i32 = \\() ->
    let first = Job.spawn (Owned.function (\\() -> run_script "sleep 0.2" 0))
    let! _ = Time.msleep 100
    let second = run_script "sleep 0.4; exec 0<&-; sleep 0.2" 300000
    do! IO.puts $"first {Job.wait first}, second {second}"
    0
`);
  const processSigpipeInherit = program("process_sigpipe_inherit", `
def probe :: unit -> string = \\() ->
    let! ran = Process.run "bash" ["-c", "yes | head -n 1 >/dev/null; printf %s \${PIPESTATUS[0]}"] []
    Result.get (Os.decode (Result.get ran).stdout)

def sleep_for :: own string -> bool = \\seconds ->
    let! ran = Process.run "sleep" [seconds] []
    Result.is_ok ran

def main :: unit -> i32 = \\() ->
    do! IO.puts $"alone: {probe ()}"
    let first = Job.spawn (Owned.function (\\() -> sleep_for "0.4"))
    let! _ = Time.msleep 100
    do! IO.puts $"during another call: {probe ()}"
    let second = Job.spawn (Owned.function (\\() -> sleep_for "0.6"))
    let _ = Job.wait first
    let _ = Job.wait second
    do! IO.puts $"after both calls: {probe ()}"
    0
`);
  for (const optimization of optimizations) {
    assert.deepEqual(lines(run(processOverlap(optimization), scratch("process_overlap", optimization))), [
      "first 0, second 0",
    ]);
    assert.deepEqual(lines(run(processSigpipeInherit(optimization), scratch("process_sigpipe_inherit", optimization))), [
      "alone: 141",
      "during another call: 141",
      "after both calls: 141",
    ]);
  }

  // 18. The same programs on the WASI host (--wasm-host wasi), run by Node's WASI with the case directory preopened as /work.
  // Native and WASI runs of one program must agree on every result except the system's own error codes.
  const wasiHost = resolve("tests/os-wasi-host.mjs");
  const wasiModules = new Map();
  const wasiBuild = (name, optimization) => {
    const key = `${name}${optimization}`;
    if (!wasiModules.has(key)) {
      const output = join(root, `wasi-${name}${optimization}.wasm`);
      execute(compiler, ["build", join(root, `project-${name}`), "--target", "wasm32", "--wasm-host", "wasi", optimization, "-o", output]);
      wasiModules.set(key, output);
    }
    return wasiModules.get(key);
  };
  const runWasi = (name, optimization, cwd, { args = [], env = {}, input, status = 0 } = {}) => {
    const result = execute(process.execPath, ["--no-warnings", wasiHost, wasiBuild(name, optimization), "/work", cwd, ...args], {
      env: { ...process.env, TZ_WASI_ENV: JSON.stringify(env) }, input,
    }, false);
    assert.equal(result.status, status, `${name}${optimization}\n${result.stdout}\n${result.stderr}`);
    return result;
  };
  const withoutCodes = list => list.map(line => line.replace(/ \(os error \d+\)/g, ""));
  const wasiCode = { ENOENT: 44, EEXIST: 20, EISDIR: 31, ENOTDIR: 54, ENOTEMPTY: 55, EBADF: 8 };
  /** Names, types, link targets, and contents under a directory, for comparing two runs. */
  const tree = (directory, prefix = "") => readdirSync(directory).sort().flatMap(name => {
    const path = join(directory, name), label = `${prefix}${name}`, stat = lstatSync(path);
    if (stat.isSymbolicLink()) return [`${label} -> ${readlinkSync(path)}`];
    if (stat.isDirectory()) {
      try { return [`${label}/`, ...tree(path, `${label}/`)]; } catch { return [`${label}/ unreadable`]; }
    }
    // A named pipe would block a read, so only regular files are read.
    if (!stat.isFile()) return [`${label}:special`];
    try { return [`${label}:${readFileSync(path).toString("hex")}`]; } catch { return [`${label}:unreadable`]; }
  });
  const fixtures = {
    files: () => {},
    failures: cwd => {
      writeFileSync(join(cwd, "locked.txt"), "secret");
      chmodSync(join(cwd, "locked.txt"), 0o000);
      writeFileSync(join(cwd, "binary.bin"), Buffer.from([0xff, 0xfe, 0x41]));
      mkdirSync(join(cwd, "folder"));
    },
    directories: cwd => {
      mkdirSync(join(cwd, "listing"));
      for (const name of ["b", "a", "A", "ab", "\u00e9", "\uff61", "\u{1f600}", "z.txt"]) writeFileSync(join(cwd, "listing", name), "");
      mkdirSync(join(cwd, "target"));
      writeFileSync(join(cwd, "target", "a.txt"), "payload");
      symlinkSync("a.txt", join(cwd, "target", "link"));
      mkdirSync(join(cwd, "realdir"));
      symlinkSync("realdir", join(cwd, "dirlink"));
    },
    handles: cwd => {
      mkdirSync(join(cwd, "folder"));
      writeFileSync(join(cwd, "data.txt"), "abcdef");
    },
    metadata: prepareMetadata,
    walks: prepareWalk,
  };
  const programs = { files, failures, directories, handles, metadata: metadataProgram, walks };
  // Modification times differ between two fresh directories, so only the stamped file keeps its.
  const withoutTimes = list => list.map(line => line.replace(/^(file|dir|link|other) (\d+) \d+$/, "$1 $2"));
  for (const [name, prepare] of Object.entries(fixtures)) {
    for (const optimization of optimizations) {
      const nativeDirectory = scratch(`native-${name}`, optimization), wasiDirectory = scratch(`wasi-${name}`, optimization);
      prepare(nativeDirectory);
      prepare(wasiDirectory);
      const native = lines(run(programs[name](optimization), nativeDirectory));
      const wasi = lines(runWasi(name, optimization, wasiDirectory));
      assert.deepEqual(withoutTimes(withoutCodes(wasi)), withoutTimes(withoutCodes(native)), `${name}${optimization}`);
      assert.deepEqual(tree(wasiDirectory), tree(nativeDirectory), `${name}${optimization} leaves the same files`);
      if (name === "files") {
        assert.equal(wasi[8], message("not found", wasiCode.ENOENT));
        assert.equal(wasi[11], "ok:");
      }
      if (name === "directories") {
        assert.equal(wasi[1], message("already exists", wasiCode.EEXIST));
        assert.equal(wasi[6], message("not found", wasiCode.ENOTDIR));
        assert.equal(wasi[7], message("other", wasiCode.ENOTEMPTY));
      }
      if (name === "handles") assert.equal(wasi[0], `ok,ok,ok,ok,${message("invalid input", wasiCode.EBADF)},${message("invalid input", wasiCode.EBADF)}`);
      if (name === "failures") chmodSync(join(wasiDirectory, "locked.txt"), 0o600);
      if (name === "failures") chmodSync(join(nativeDirectory, "locked.txt"), 0o600);
      if (name === "metadata") {
        assert.equal(wasi[0], statLine(join(wasiDirectory, "data.txt"), "file"), "WASI reports the modification time");
        assert.equal(wasi[10], "file 3 1700000000250000000");
      }
      if (name === "walks") {
        restoreWalk(wasiDirectory);
        restoreWalk(nativeDirectory);
      }
    }
  }
  // GA11: exercise WASI poll_oneoff millisecond rounding repeatedly so early wakeups are retried.
  program("timing-short-wasi", `
def clocks_text :: own Result<i64, Os.Error> -> own Result<i64, Os.Error> -> string = \\before after ->
    match (before, after) with
    | (Result.Ok first, Result.Ok second) -> "elapsed:" + str (second - first)
    | _ -> "failed"

def main :: unit -> i32 = \\() ->
    let mut step = 0
    while step < 20 do
        let! before = Time.mono ()
        let! slept = Time.msleep 5
        let! after = Time.mono ()
        do! say (unit_text slept + ":" + clocks_text before after)
        step = step + 1
    0
`);
  for (const optimization of optimizations) {
    const cwd = scratch("wasi-environment", optimization);
    const result = runWasi("environment", optimization, cwd, { args: ["\u03b1", "", "b c"], env: { TZ_E08: "v\u00e4rde" } });
    assert.deepEqual(lines(result), ["ok:3:\u03b1||b c", "some:v\u00e4rde", "none", "invalid input", "invalid input", "ok:/work"]);
    const timed = lines(runWasi("timing", optimization, cwd));
    assert.ok(BigInt(timed[0].slice("elapsed:".length)) >= 50_000_000n, timed[0]);
    assert.equal(timed[1], "ok");
    const difference = BigInt(timed[2].slice("unix:".length)) - BigInt(Date.now()) * 1_000_000n;
    assert.ok(difference < 60_000_000_000n && difference > -60_000_000_000n, timed[2]);
    assert.deepEqual(timed.slice(3), ["invalid input", "ok"]);
    const shortSleeps = lines(runWasi("timing-short-wasi", optimization, cwd));
    assert.equal(shortSleeps.length, 20);
    for (const entry of shortSleeps) {
      assert.ok(entry.startsWith("ok:elapsed:"), entry);
      assert.ok(BigInt(entry.slice("ok:elapsed:".length)) >= 5_000_000n, entry);
    }
    const earlyWakeupCheck = execute(process.execPath, [
      "--no-warnings",
      "--input-type=module",
      "-e",
      `import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const [wasmPath, dir] = process.argv.slice(1);
const wasi = new WASI({ version: "preview1", args: [wasmPath], preopens: { "/work": dir } });
const imports = wasi.getImportObject();
const base = imports.wasi_snapshot_preview1;
let mono = 1_000_000_000n;
const timeouts = [];
let memory;
imports.wasi_snapshot_preview1 = {
  ...base,
  clock_time_get(id, precision, outPtr) {
    if (id !== 1) return base.clock_time_get(id, precision, outPtr);
    new DataView(memory.buffer).setBigUint64(outPtr, mono, true);
    return 0;
  },
  poll_oneoff(inPtr, outPtr, nsubscriptions, neventsPtr) {
    const dv = new DataView(memory.buffer);
    const timeout = dv.getBigUint64(inPtr + 24, true);
    timeouts.push(timeout.toString());
    if (timeouts.length === 1) {
      mono += 15_000_000n;
      return 27;
    }
    mono += timeouts.length === 2 ? 34_500_000n : timeout;
    for (let i = 0; i < 32; i++) dv.setUint8(outPtr + i, 0);
    dv.setUint32(neventsPtr, 1, true);
    return 0;
  },
};
const instance = await WebAssembly.instantiate(await WebAssembly.compile(readFileSync(wasmPath)), imports);
memory = instance.exports.memory;
wasi.start(instance);
console.log("timeouts:" + timeouts.join(","));`,
      wasiBuild("timing", optimization),
      cwd,
    ]);
    const earlyLines = lines(earlyWakeupCheck);
    assert.equal(earlyLines[0], "elapsed:50000000");
    assert.equal(earlyLines[1], "ok");
    assert.deepEqual(earlyLines.slice(3), ["invalid input", "ok", "timeouts:50000000,35000000,500000"]);
    assert.deepEqual(lines(runWasi("random", optimization, cwd)), [
      "ok:", "lengths:1000,1000 same:false", "invalid input", "invalid input", "word", "length:1048576",
    ]);
    assert.deepEqual(lines(runWasi("randommaps", optimization, cwd)), randomMapLines);
    assert.deepEqual(lines(runWasi("randomarrays", optimization, cwd)), randomArrayLines);
    assert.deepEqual(lines(runWasi("randomlists", optimization, cwd)), randomListLines);
    const published = lines(runWasi("pcg", optimization, cwd));
    assert.equal(published[0], "2707161783 2068313097 3122475824 2211639955 3215226955 3421331566 ");
    assert.equal(runWasi("paths", optimization, cwd).stdout, expectedPaths);
  }

  // A process cannot be started from WASI.
  program("spawn-wasi", `
def main :: unit -> i32 = \\() ->
    let! result = Process.run "true" [] []
    do! say (match result with
        | Result.Ok _ -> "started"
        | Result.Error error -> Os.message (ref error))
    0
`);
  for (const optimization of optimizations) {
    assert.equal(runWasi("spawn-wasi", optimization, scratch("wasi-spawn", optimization)).stdout, "other (os error 52)\n");
  }

  // M17: Env.os returns sw_vers / uname -r natively and ENOSYS (52) on WASI.
  const osVersionProg = program("os-version", `
def main :: unit -> i32 = \\() ->
    let! v = Env.os ()
    do! say (text_text v)
    0
`);
  const expectedNativeOsVer = process.platform === "darwin"
    ? spawnSync("sw_vers", ["-productVersion"], { encoding: "utf8" }).stdout.trim()
    : spawnSync("uname", ["-r"], { encoding: "utf8" }).stdout.trim();
  for (const optimization of optimizations) {
    const cwd = scratch("os-version", optimization);
    assert.equal(run(osVersionProg(optimization), cwd).stdout, `ok:${expectedNativeOsVer}\n`);
    assert.equal(runWasi("os-version", optimization, cwd).stdout, "other (os error 52)\n");
  }

  // 22. E27: File.read_into / File.write_slice (zero heap allocation, sub-slice, error cases) and
  // File.stdin / stdout / stderr (raw binary round-trip via Process.run & WASI, close protection).
  const bufIoDir = join(root, "project-bufio");
  mkdirSync(bufIoDir, { recursive: true });
  writeFileSync(join(bufIoDir, "Main.tz"), `
def main :: unit -> i32 = \\() ->
    let mut wbuf = new [ubyte](4096, \\i -> ((i * 31 + 7) % 256) as ubyte)
    let! wh = File.open "chunks.bin" File.Write
    let w_handle = Result.get wh
    let w_start = Alloc.snapshot ()
    let mut w_ok = true
    let mut chunk = 0
    while chunk < 100 do
        match File.write_slice w_handle (ref wbuf) with
        | Result.Ok _ -> ()
        | Result.Error _ -> w_ok = false
        chunk = chunk + 1
    let w_used = Alloc.since w_start
    let w_empty = unit_text (File.write_slice w_handle (ref wbuf[0 ..< 0]))
    let w_bad_read = match File.read_into w_handle (ref mut wbuf) with
        | Result.Ok _ -> "unexpected"
        | Result.Error e -> Os.message (ref e)
    let! _wc = File.close w_handle
    let mut rbuf = Array.create 4096 0ubyte
    let! rh = File.open "chunks.bin" File.Read
    let r_handle = Result.get rh
    let r_start = Alloc.snapshot ()
    let mut total = 0
    let mut r_ok = true
    let mut done = false
    while !done do
        match File.read_into r_handle (ref mut rbuf) with
        | Result.Ok 0 -> done = true
        | Result.Ok n ->
            let mut idx = 0
            while idx < n do
                if rbuf[idx] != (((total + idx) % 4096 * 31 + 7) % 256) as ubyte then r_ok = false
                idx = idx + 1
            total = total + n
        | Result.Error _ ->
            r_ok = false
            done = true
    let r_used = Alloc.since r_start
    let r_zero_buf = match File.read_into r_handle (ref mut rbuf[0 ..< 0]) with
        | Result.Ok _ -> "unexpected"
        | Result.Error e -> Os.message (ref e)
    let r_bad_write = unit_text (File.write_slice r_handle (ref rbuf))
    let! _rc = File.close r_handle
    let r_closed = match File.read_into r_handle (ref mut rbuf) with
        | Result.Ok _ -> "unexpected"
        | Result.Error e -> Os.message (ref e)
    let w_closed = unit_text (File.write_slice r_handle (ref rbuf))
    // Sub-slice read_into must only overwrite [2 ..< 6] and leave surrounding guard bytes untouched.
    let! sub_w = File.open "sub.bin" File.Write
    let sh_w = Result.get sub_w
    let sub_src = [10ubyte, 20ubyte, 30ubyte, 40ubyte, 50ubyte, 60ubyte]
    let _sw = File.write_slice sh_w (ref sub_src)
    let! _scw = File.close sh_w
    let! sub_r = File.open "sub.bin" File.Read
    let sh_r = Result.get sub_r
    let mut guard = [99ubyte, 99ubyte, 0ubyte, 0ubyte, 0ubyte, 0ubyte, 88ubyte, 88ubyte]
    let sub_n = Result.get (File.read_into sh_r (ref mut guard[2 ..< 6]))
    let! _scr = File.close sh_r
    do! say ("w:" + str w_ok + ":" + str w_used.allocs + ":" + str w_used.bytes)
    do! say ("r:" + str r_ok + ":" + str total + ":" + str r_used.allocs + ":" + str r_used.bytes)
    do! say (w_empty + "|" + w_bad_read + "|" + r_zero_buf + "|" + r_bad_write + "|" + r_closed + "|" + w_closed)
    do! say ("sub:" + str sub_n + ":" + digits (ref guard))
    0
` + prelude);
  const bufIoProg = optimization => {
    const key = `bufio${optimization}`;
    if (!builds.has(key)) {
      const executable = join(bufIoDir, `program${optimization}`);
      execute(compiler, ["build", bufIoDir, "--allocator", "counting", optimization, "-o", executable]);
      builds.set(key, executable);
    }
    return builds.get(key);
  };
  const bufIoWasiBuild = optimization => {
    const key = `wasi-bufio${optimization}`;
    if (!wasiModules.has(key)) {
      const output = join(root, `wasi-bufio${optimization}.wasm`);
      execute(compiler, ["build", bufIoDir, "--target", "wasm32", "--wasm-host", "wasi", "--allocator", "counting", optimization, "-o", output]);
      wasiModules.set(key, output);
    }
    return wasiModules.get(key);
  };

  const stdEcho = program("stdecho", `
def main :: unit -> i32 = \\() ->
    let input = File.stdin ()
    let output = File.stdout ()
    let err = File.stderr ()
    let mut buf = Array.create 17 0ubyte
    let mut done = false
    let mut failed = false
    while !done do
        match File.read_into input (ref mut buf) with
        | Result.Ok 0 -> done = true
        | Result.Ok n ->
            match File.write_slice output (ref buf[0 ..< n]) with
            | Result.Ok _ -> ()
            | Result.Error _ ->
                failed = true
                done = true
        | Result.Error _ ->
            failed = true
            done = true
    let marker = [0ubyte, 26ubyte, 13ubyte, 10ubyte, 255ubyte]
    match File.write_slice err (ref marker) with
    | Result.Ok _ -> ()
    | Result.Error _ -> failed = true
    if failed then 1i32 else 0i32
`);
  const stdParent = program("stdparent", `
def main :: Array<string> -> i32 = \\args ->
    let child = Maybe.get (String.slice 0 args[0].length (ref args[0]))
    let payload = [0ubyte, 26ubyte, 13ubyte, 10ubyte, 10ubyte, 13ubyte, 128ubyte, 254ubyte, 255ubyte, 65ubyte, 0ubyte, 26ubyte]
    let! res = Process.run child [] payload
    match res with
    | Result.Ok out ->
        do! say ("code:" + str out.code + ":" + digits (ref out.stdout) + "|" + digits (ref out.stderr))
        0
    | Result.Error e ->
        do! say ("err:" + Os.message (ref e))
        1
`);
  const stdCloseGuard = program("stdclose", `
def main :: unit -> i32 = \\() ->
    let! c0 = File.close (File.stdin ())
    let! c1 = File.close (File.stdout ())
    let! c2 = File.close (File.stderr ())
    let mut buf = [0ubyte, 0ubyte, 0ubyte, 0ubyte]
    let bad_w = unit_text (File.write_slice (File.stdin ()) (ref [1ubyte]))
    let bad_r1 = match File.read_into (File.stdout ()) (ref mut buf) with | Result.Ok _ -> "ok" | Result.Error e -> Os.message (ref e)
    let bad_r2 = match File.read_into (File.stderr ()) (ref mut buf) with | Result.Ok _ -> "ok" | Result.Error e -> Os.message (ref e)
    let after_r = match File.read_into (File.stdin ()) (ref mut buf) with | Result.Ok n -> "read:" + str n + ":" + digits (ref buf[0 ..< n]) | Result.Error e -> Os.message (ref e)
    let after_w = unit_text (File.write_slice (File.stdout ()) (ref [65ubyte, 66ubyte, 10ubyte]))
    let after_e = unit_text (File.write_slice (File.stderr ()) (ref [69ubyte, 10ubyte]))
    do! say (unit_text c0 + "|" + unit_text c1 + "|" + unit_text c2)
    do! say (bad_w + "|" + bad_r1 + "|" + bad_r2 + "|" + after_r + "|" + after_w + "|" + after_e)
    0
`);

  const binaryPayload = Buffer.from([
    0x00, 0x1a, 0x0d, 0x0a, 0x0a, 0x0d, 0x80, 0xfe, 0xff,
    ...Array.from({ length: 256 }, (_, i) => i),
    0x1a, 0x00, 0x0d, 0x0a, 0x41,
  ]);
  const stderrMarker = Buffer.from([0x00, 0x1a, 0x0d, 0x0a, 0xff]);
  for (const optimization of optimizations) {
    const nativeDir = scratch("bufio-native", optimization);
    const nativeBufOut = lines(run(bufIoProg(optimization), nativeDir));
    const ebadf = message("invalid input", errno.EBADF);
    assert.deepEqual(nativeBufOut, [
      "w:true:0:0",
      "r:true:409600:0:0",
      `ok|${ebadf}|invalid input|${ebadf}|${ebadf}|${ebadf}`,
      "sub:4:99,99,10,20,30,40,88,88",
    ]);

    const wasiDir = scratch("bufio-wasi", optimization);
    const wasiBufRun = execute(process.execPath, ["--no-warnings", wasiHost, bufIoWasiBuild(optimization), "/work", wasiDir], {
      env: { ...process.env, TZ_WASI_ENV: "{}" },
    });
    const wasiEbadf = message("invalid input", wasiCode.EBADF);
    assert.deepEqual(lines(wasiBufRun), [
      "w:true:0:0",
      "r:true:409600:0:0",
      `ok|${wasiEbadf}|invalid input|${wasiEbadf}|${wasiEbadf}|${wasiEbadf}`,
      "sub:4:99,99,10,20,30,40,88,88",
    ]);

    // Native binary stdin/stdout/stderr round-trip (direct and through Process.run).
    const echoBin = stdEcho(optimization);
    const nativeEcho = spawnSync(echoBin, [], { cwd: nativeDir, input: binaryPayload, timeout: 180_000 });
    assert.ifError(nativeEcho.error);
    assert.equal(nativeEcho.status, 0);
    assert.deepEqual(nativeEcho.stdout, binaryPayload);
    assert.deepEqual(nativeEcho.stderr, stderrMarker);

    const parentOut = lines(run(stdParent(optimization), nativeDir, { args: [echoBin] }));
    assert.deepEqual(parentOut, ["code:0:0,26,13,10,10,13,128,254,255,65,0,26|0,26,13,10,255"]);

    // WASI binary stdin/stdout/stderr round-trip.
    const wasiEcho = spawnSync(process.execPath, ["--no-warnings", wasiHost, wasiBuild("stdecho", optimization), "/work", wasiDir], {
      env: { ...process.env, TZ_WASI_ENV: "{}" }, input: binaryPayload, timeout: 180_000,
    });
    assert.ifError(wasiEcho.error);
    assert.equal(wasiEcho.status, 0);
    assert.deepEqual(wasiEcho.stdout, binaryPayload);
    assert.deepEqual(wasiEcho.stderr, stderrMarker);

    // Close protection on File.stdin / stdout / stderr (native and WASI).
    const nativeGuard = spawnSync(stdCloseGuard(optimization), [], { cwd: nativeDir, input: Buffer.from([120, 121]), encoding: "utf8", timeout: 180_000 });
    assert.ifError(nativeGuard.error);
    assert.equal(nativeGuard.status, 0);
    assert.deepEqual(lines(nativeGuard), [
      "AB",
      "invalid input|invalid input|invalid input",
      `${ebadf}|${ebadf}|${ebadf}|read:2:120,121|ok|ok`,
    ]);
    assert.equal(nativeGuard.stderr, "E\n");

    // E24: BufIo.BufReader / BufIo.BufWriter over File.Handle (native + WASI, zero steady-state allocations).
    const e24FileDir = join(root, `project-e24-bufio${optimization}`);
    mkdirSync(e24FileDir, { recursive: true });
    writeFileSync(join(e24FileDir, "Main.tz"), `
def main :: unit -> i32 = \\() ->
    let! opened_w = File.open "e24.bin" File.Write
    let mut bw = BufIo.writer_cap 64 (Result.get opened_w)
    let hdr = Utf8String.to_bytes u8"alpha\\r\\nbeta\\n\\r\\n"
    let trailer = [13ubyte, 10ubyte, 90ubyte, 88ubyte]
    let w_snap = Alloc.snapshot ()
    let _ = BufIo.write_bytes (ref hdr) (ref mut bw)
    for i in 0 ..< 200 do
        let _ = BufIo.write_byte ((65 + (i % 26)) as ubyte) (ref mut bw)
    let _ = BufIo.write_bytes (ref trailer) (ref mut bw)
    let w_delta = Alloc.since w_snap
    let wh = Result.get (BufIo.into_winner bw)
    let! _ = File.close wh

    let! opened_r = File.open "e24.bin" File.Read
    let mut br = BufIo.reader_cap 32 (Result.get opened_r)
    let mut line: Vec<ubyte> = Vec.with_cap 256
    let r_snap = Alloc.snapshot ()
    let ok1 = Result.get (BufIo.read_line 64 (ref mut line) (ref mut br))
    let l1 = Vec.len (ref line)
    Vec.clear_mut (ref mut line)
    let ok2 = Result.get (BufIo.read_line 64 (ref mut line) (ref mut br))
    let l2 = Vec.len (ref line)
    Vec.clear_mut (ref mut line)
    let ok3 = Result.get (BufIo.read_line 64 (ref mut line) (ref mut br))
    let l3 = Vec.len (ref line)
    Vec.clear_mut (ref mut line)
    let ok4 = Result.get (BufIo.read_line 256 (ref mut line) (ref mut br))
    let l4 = Vec.len (ref line)
    let mut tail = [0ubyte, 0ubyte]
    let ex_res = BufIo.read_exact (ref mut tail[0 ..< 2]) (ref mut br)
    let ex_ok = Result.is_ok (ref ex_res)
    let eof_ok = !(Result.get (BufIo.read_line 64 (ref mut line) (ref mut br)))
    let r_delta = Alloc.since r_snap
    let rh = BufIo.into_rinner br
    let! _ = File.close rh
    do! IO.puts $"e24:{ok1 && ok2 && ok3 && ok4 && ex_ok && eof_ok}:{l1},{l2},{l3},{l4}:{tail[0]},{tail[1]}:{w_delta.allocs}:{r_delta.allocs}"
    0
`);
    const e24NativeExe = join(e24FileDir, `e24-native${optimization}`);
    execute(compiler, ["build", e24FileDir, "--allocator", "counting", optimization, "-o", e24NativeExe]);
    assert.deepEqual(lines(run(e24NativeExe, nativeDir)), ["e24:true:5,4,0,200:90,88:0:0"]);

    const e24WasiWasm = join(e24FileDir, `e24-wasi${optimization}.wasm`);
    execute(compiler, ["build", e24FileDir, "--target", "wasm32", "--wasm-host", "wasi", "--allocator", "counting", optimization, "-o", e24WasiWasm]);
    const e24WasiRun = execute(process.execPath, ["--no-warnings", wasiHost, e24WasiWasm, "/work", wasiDir], {
      env: { ...process.env, TZ_WASI_ENV: "{}" },
    });
    assert.deepEqual(lines(e24WasiRun), ["e24:true:5,4,0,200:90,88:0:0"]);

    // E27 review regression: writing to a stdout pipe whose reader has exited must return
    // Result.Error (EPIPE) instead of terminating the process with SIGPIPE.
    if (process.platform !== "win32") {
      const brokenPipeProg = program("broken-stdout-pipe", `
def main :: unit -> i32 = \\() ->
    let payload = new [ubyte](4096, \\_ -> 65ubyte)
    let mut result = "ok"
    for _ in 0 ..< 512 do
        match File.write_slice (File.stdout ()) (ref payload) with
        | Result.Ok () -> ()
        | Result.Error e ->
            result = Os.message (ref e)
            break
    let msg = Utf8String.of_str (result + "\\n")
    let _ = File.write_slice (File.stderr ()) (Utf8String.as_bytes (ref msg))
    0
`);
      const bin = brokenPipeProg(optimization);
      const epipeResult = await new Promise((resolvePromise, rejectPromise) => {
        const child = spawn(bin, [], { cwd: nativeDir, stdio: ["ignore", "pipe", "pipe"] });
        let stderrText = "";
        child.stderr.on("data", chunk => { stderrText += chunk.toString("utf8"); });
        child.stdout.destroy();
        child.on("error", rejectPromise);
        child.on("close", (code, signal) => resolvePromise({ code, signal, stderrText }));
      });
      assert.equal(epipeResult.signal, null, `must not be killed by SIGPIPE: ${JSON.stringify(epipeResult)}`);
      assert.equal(epipeResult.code, 0, epipeResult.stderrText);
      assert.match(epipeResult.stderrText, /^other \(os error \d+\)\n$/);

      // GC99: multi-threaded broken pipe/socket writes via File.write_slice, File.write_all/writes/append on FIFO,
      // IO.puts still terminating with SIGPIPE afterwards, and restoring stdout F_SETNOSIGPIPE.
      const brokenPipeMtProg = program("broken-stdout-pipe-mt", `
def main :: unit -> i32 = \\() ->
    tzroutine {
        let! _ = Time.msleep 1000
        ()
    }
    let data = Array.create 1000000 10ubyte
    match File.write_slice (File.stdout ()) (ref data) with
    | Result.Ok _ -> do! IO.eputs "written"
    | Result.Error error -> do! IO.eputs (Os.message (ref error))
    let! _ = Time.msleep 100
    do! IO.eputs "the program goes on"
    0
`);
      const brokenPipeMtBin = brokenPipeMtProg(optimization);
      const expectedEpipeLines = [`other (os error ${errno.EPIPE})`, "the program goes on"];

      // Socket stdout (Node stdio: "pipe"), closed before start and after first byte, with and without tzroutine.
      for (const [label, targetBin] of [["single-socket", bin], ["mt-socket", brokenPipeMtBin]]) {
        const sockClosedBefore = await new Promise((resolvePromise, rejectPromise) => {
          const child = spawn(targetBin, [], { cwd: nativeDir, stdio: ["ignore", "pipe", "pipe"] });
          let stderrText = "";
          child.stderr.on("data", chunk => { stderrText += chunk.toString("utf8"); });
          child.stdout.destroy();
          child.on("error", rejectPromise);
          child.on("close", (code, signal) => resolvePromise({ code, signal, stderrText }));
        });
        assert.equal(sockClosedBefore.signal, null, `${label} closed-before: ${JSON.stringify(sockClosedBefore)}`);
        assert.equal(sockClosedBefore.code, 0, `${label} closed-before: ${sockClosedBefore.stderrText}`);
        assert.deepEqual(
          sockClosedBefore.stderrText.trimEnd().split("\n"),
          label === "mt-socket" ? expectedEpipeLines : [`other (os error ${errno.EPIPE})`],
        );
      }
      const emptyWriteMtBin = program("broken-stdout-empty-write-mt", `
def main :: unit -> i32 = \\() ->
    tzroutine {
        let! _ = Time.msleep 1000
        ()
    }
    let empty: [ubyte] = []
    let! wrote = File.write (File.stdout ()) empty
    match wrote with
    | Result.Ok _ -> do! IO.eputs "empty ok"
    | Result.Error error -> do! IO.eputs (Os.message (ref error))
    0
`)(optimization);
      const emptySockClosed = await new Promise((resolvePromise, rejectPromise) => {
        const child = spawn(emptyWriteMtBin, [], { cwd: nativeDir, stdio: ["ignore", "pipe", "pipe"] });
        let stderrText = "";
        child.stderr.on("data", chunk => { stderrText += chunk.toString("utf8"); });
        child.stdout.destroy();
        child.on("error", rejectPromise);
        child.on("close", (code, signal) => resolvePromise({ code, signal, stderrText }));
      });
      assert.equal(emptySockClosed.signal, null, `empty-mt-socket: ${JSON.stringify(emptySockClosed)}`);
      assert.equal(emptySockClosed.code, 0, emptySockClosed.stderrText);
      assert.equal(emptySockClosed.stderrText, "empty ok\n");
      const sockClosedAfter = await new Promise((resolvePromise, rejectPromise) => {
        const child = spawn(brokenPipeMtBin, [], { cwd: nativeDir, stdio: ["ignore", "pipe", "pipe"] });
        let stderrText = "";
        let destroyed = false;
        child.stderr.on("data", chunk => { stderrText += chunk.toString("utf8"); });
        child.stdout.on("data", () => {
          if (!destroyed) {
            destroyed = true;
            child.stdout.destroy();
          }
        });
        child.on("error", rejectPromise);
        child.on("close", (code, signal) => resolvePromise({ code, signal, stderrText }));
      });
      assert.equal(sockClosedAfter.signal, null, `mt-socket closed-after: ${JSON.stringify(sockClosedAfter)}`);
      assert.equal(sockClosedAfter.code, 0, sockClosedAfter.stderrText);
      assert.deepEqual(sockClosedAfter.stderrText.trimEnd().split("\n"), expectedEpipeLines);

      // Real pipe via sh (| head -n 1), plus Parallel.sum before File.write_slice.
      const mtPipeRes = execute("bash", ["-c", `"$1" 2>"$2" | head -n 1 >/dev/null; printf %s "\${PIPESTATUS[0]}"`, "_", brokenPipeMtBin, join(nativeDir, "gc99-mt.err")]);
      assert.equal(mtPipeRes.stdout, "0");
      assert.deepEqual(readFileSync(join(nativeDir, "gc99-mt.err"), "utf8").trimEnd().split("\n"), expectedEpipeLines);

      const brokenPipeParBin = program("broken-stdout-pipe-par", `
def main :: unit -> i32 = \\() ->
    let _ = Parallel.sum (Array.init 1000000 (\\i -> i % 7))
    let data = Array.create 1000000 10ubyte
    match File.write_slice (File.stdout ()) (ref data) with
    | Result.Ok _ -> do! IO.eputs "written"
    | Result.Error error -> do! IO.eputs (Os.message (ref error))
    let! _ = Time.msleep 100
    do! IO.eputs "the program goes on"
    0
`)(optimization);
      const parPipeRes = execute("bash", ["-c", `"$1" 2>"$2" | head -n 1 >/dev/null; printf %s "\${PIPESTATUS[0]}"`, "_", brokenPipeParBin, join(nativeDir, "gc99-par.err")]);
      assert.equal(parPipeRes.stdout, "0");
      assert.deepEqual(readFileSync(join(nativeDir, "gc99-par.err"), "utf8").trimEnd().split("\n"), expectedEpipeLines);

      // Restore check: after brokenPipeMtBin exits, `yes` in the same pipeline must still die with SIGPIPE (141).
      const restoreRes = execute("bash", ["-c", `( "$1" 2>/dev/null; yes; echo "yes $?" >&2 ) 2>"$2" | head -n 1 >/dev/null`, "_", brokenPipeMtBin, join(nativeDir, "gc99-restore.err")]);
      assert.equal(restoreRes.status, 0);
      assert.match(readFileSync(join(nativeDir, "gc99-restore.err"), "utf8"), /yes 141\n$/);

      // IO.puts after File.write_slice failure on a broken pipe still dies with SIGPIPE (141).
      const ioAfterBin = program("broken-stdout-io-after", `
def main :: unit -> i32 = \\() ->
    tzroutine {
        let! _ = Time.msleep 1000
        ()
    }
    let data = Array.create 1000000 10ubyte
    match File.write_slice (File.stdout ()) (ref data) with
    | Result.Ok _ -> do! IO.eputs "written"
    | Result.Error error -> do! IO.eputs (Os.message (ref error))
    let! _ = Time.msleep 100
    do! IO.eputs "the program goes on"
    do! IO.puts "x"
    0
`)(optimization);
      const ioAfterRes = execute("bash", ["-c", `"$1" 2>"$2" | head -n 1 >/dev/null; printf %s "\${PIPESTATUS[0]}"`, "_", ioAfterBin, join(nativeDir, "gc99-ioafter.err")]);
      assert.equal(ioAfterRes.stdout, "141");
      assert.deepEqual(readFileSync(join(nativeDir, "gc99-ioafter.err"), "utf8").trimEnd().split("\n"), expectedEpipeLines);

      // File.write_all, File.writes, and File.append on a FIFO whose reader stops after 1 byte.
      const fifoPath = join(nativeDir, `gc99-${optimization}.fifo`);
      const fifoWriteAllBin = program("broken-fifo-write-all", `
def main :: Array<string> -> i32 = \\args ->
    let! wrote = File.write_all (strdup args[0]) (Array.create 1000000 10ubyte)
    match wrote with
    | Result.Ok _ -> do! IO.puts "written"
    | Result.Error error -> do! IO.puts (Os.message (ref error))
    0
`)(optimization);
      const fifoWritesBin = program("broken-fifo-writes", `
def main :: Array<string> -> i32 = \\args ->
    let! wrote = File.writes (strdup args[0]) (String.repeat 1000000 (ref "a"))
    match wrote with
    | Result.Ok _ -> do! IO.puts "written"
    | Result.Error error -> do! IO.puts (Os.message (ref error))
    0
`)(optimization);
      const fifoAppendBin = program("broken-fifo-append", `
def main :: Array<string> -> i32 = \\args ->
    let! wrote = File.append (strdup args[0]) (String.repeat 1000000 (ref "a"))
    match wrote with
    | Result.Ok _ -> do! IO.puts "written"
    | Result.Error error -> do! IO.puts (Os.message (ref error))
    0
`)(optimization);
      for (const [label, targetBin] of [["write_all", fifoWriteAllBin], ["writes", fifoWritesBin], ["append", fifoAppendBin]]) {
        const fifoRes = execute("bash", ["-c", `rm -f "$1" && mkfifo "$1" && { head -c 1 "$1" >/dev/null & pid=$!; "$2" "$1"; s=$?; wait "$pid" 2>/dev/null || true; rm -f "$1"; exit $s; }`, "_", fifoPath, targetBin]);
        assert.deepEqual(lines(fifoRes), [`other (os error ${errno.EPIPE})`], `fifo ${label}`);
      }
    }

    const wasiGuard = spawnSync(process.execPath, ["--no-warnings", wasiHost, wasiBuild("stdclose", optimization), "/work", wasiDir], {
      env: { ...process.env, TZ_WASI_ENV: "{}" }, input: Buffer.from([120, 121]), encoding: "utf8", timeout: 180_000,
    });
    assert.ifError(wasiGuard.error);
    assert.equal(wasiGuard.status, 0);
    assert.deepEqual(lines(wasiGuard), [
      "AB",
      "invalid input|invalid input|invalid input",
      `${wasiEbadf}|${wasiEbadf}|${wasiEbadf}|read:2:120,121|ok|ok`,
    ]);
    assert.equal(wasiGuard.stderr, "E\n");
  }

  // E27 review regression: closed stdout descriptor on WASI must fail empty write_slice, empty write, and flush.
  program("wasi-closed-stdout", `
def main :: unit -> i32 = \\() ->
    let empty: [ubyte] = []
    let r_slice = unit_text (File.write_slice (File.stdout ()) (ref empty))
    let! r_write = File.write (File.stdout ()) []
    let! r_flush = File.flush (File.stdout ())
    let msg = Utf8String.of_str (r_slice + "|" + unit_text r_write + "|" + unit_text r_flush + "\\n")
    let _ = File.write_slice (File.stderr ()) (Utf8String.as_bytes (ref msg))
    0
`);
  for (const optimization of optimizations) {
    const wasiDir = scratch("wasi-closed-stdout", optimization);
    const closedOut = spawnSync(process.execPath, ["--no-warnings", wasiHost, wasiBuild("wasi-closed-stdout", optimization), "/work", wasiDir], {
      env: { ...process.env, TZ_WASI_ENV: "{}", TZ_WASI_CLOSE_STDOUT: "1" }, encoding: "utf8", timeout: 180_000,
    });
    assert.ifError(closedOut.error);
    assert.equal(closedOut.status, 0, closedOut.stderr);
    const wasiClosed = message("other", wasiCode.EBADF);
    assert.equal(closedOut.stderr, `${wasiClosed}|${wasiClosed}|${wasiClosed}\n`);
  }

  // M15: Env.exe is the canonical path of the executable, also when the process was started
  // through a symbolic link or with a relative path, and ENOSYS (52) on WASI.
  const executablePathProg = program("executable-path", `
def main :: unit -> i32 = \\() ->
    let! path = Env.exe ()
    do! say (text_text path)
    0
`);
  for (const optimization of optimizations) {
    const cwd = scratch("executable-path", optimization);
    const executable = executablePathProg(optimization);
    const canonical = `ok:${realpathSync(executable)}\n`;
    assert.equal(run(executable, cwd).stdout, canonical);
    const link = join(cwd, "linked-program");
    symlinkSync(executable, link);
    assert.equal(run(link, cwd).stdout, canonical);
    assert.equal(execute("./linked-program", [], { cwd }).stdout, canonical);
    assert.equal(runWasi("executable-path", optimization, cwd).stdout, "other (os error 52)\n");
  }
  {
    // `tsuzuri run` and `tsuzuri test` start a temporary executable that the compiler built: the path is
    // absolute, and it is not asserted further. The test runner compiles the runtime on its own path.
    const directory = join(root, "project-executable-path");
    const ran = execute(compiler, ["run", directory]).stdout;
    assert.match(ran, /^ok:\/.+\n$/);
    const tested = join(root, "project-executable-path-test");
    mkdirSync(tested, { recursive: true });
    writeFileSync(join(tested, "Main.tz"), `
// An action runs in the entry point or in a tzroutine, so the test asks from a tzroutine.
def absolute :: unit -> bool = \\() ->
    let results: Channel<bool> = Channel.make 1
    let out = Channel.share results
    tzroutine {
        let! path = Env.exe ()
        Channel.send out (match path with
            | Result.Ok text -> String.has_pfx "/" (ref text)
            | Result.Error _ -> false)
    }
    match Channel.recv results with
        | Maybe.Some value -> value
        | Maybe.None -> false

test "the test runner knows its executable" = assert (absolute ())
`);
    execute(compiler, ["test", tested]);
    // The default wasm32 target has no host to ask.
    const refused = execute(compiler, ["build", directory, "--target", "wasm32", "-o", join(root, "executable-path.wasm")], {}, false);
    assert.equal(refused.status, 1);
    assert.match(refused.stderr, /error\[E2000\]: wasm output cannot use the File, Dir, Env/);
  }
  {
    // D13: the runtime behind Env.exe is compiled only into a program that reaches it. The wrapper
    // records the arguments of every Clang run; only the runs of the program that calls it carry the macro.
    const calls = join(root, "clang-calls.log");
    const wrapper = join(root, "clang-wrapper.mjs");
    writeFileSync(wrapper, `#!${process.execPath}
import { appendFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
const args = process.argv.slice(2);
appendFileSync(${JSON.stringify(calls)}, JSON.stringify(args) + "\\n");
const result = spawnSync(${JSON.stringify(clang)}, args, { stdio: "inherit" });
process.exitCode = result.status ?? 1;
`);
    chmodSync(wrapper, 0o755);
    const env = { ...process.env, TSUZURI_CLANG: wrapper };
    const defined = (project, extra) => {
      writeFileSync(calls, "");
      execute(compiler, ["build", join(root, project), "-O0", "--no-cache", ...extra, "-o", join(root, "gate-output")], { env });
      const runs = readFileSync(calls, "utf8").split("\n").filter(Boolean).map(line => JSON.parse(line));
      assert.ok(runs.length > 0);
      return runs.filter(args => args.includes("-DTZ_OS_EXECUTABLE_PATH")).length;
    };
    for (const extra of [[], ["--target", "wasm32", "--wasm-host", "wasi"]]) {
      assert.equal(defined("project-executable-path", extra), 1, "the run that compiles the operating-system runtime");
      // Env.os reaches the operating-system runtime without it.
      assert.equal(defined("project-os-version", extra), 0);
    }
  }

  // The exit code of `main` reaches the WASI host through proc_exit, and the host's arguments reach `main`.
  const wasiImports = (name, optimization) => WebAssembly.Module.imports(new WebAssembly.Module(readFileSync(wasiBuild(name, optimization)))).map(({ module, name: field }) => `${module}.${field}`).sort();
  const wasiExports = (name, optimization) => WebAssembly.Module.exports(new WebAssembly.Module(readFileSync(wasiBuild(name, optimization)))).map(({ name: field }) => field).sort();
  for (const optimization of optimizations) {
    const three = runWasi("exit-3i32", optimization, scratch("wasi-exit", optimization), { status: 3 });
    assert.equal(three.stdout, "done\n");
    for (const name of ["exit-0i32", "exit-256i32"]) {
      assert.equal(runWasi(name, optimization, scratch("wasi-exit", optimization)).stdout, "done\n");
    }
    assert.deepEqual(wasiImports("exit-3i32", optimization), ["wasi_snapshot_preview1.fd_write", "wasi_snapshot_preview1.proc_exit"]);
    // PM26 D4: `--wasm-host wasi` keeps `tsuzuri_alloc`/`tsuzuri_free` exports even on write-only modules.
    assert.deepEqual(wasiExports("exit-3i32", optimization), ["_start", "memory", "tsuzuri_alloc", "tsuzuri_free", "tsuzuri_main"]);
    // A WASI command without IO still gets `_start`, which reports the exit code.
    assert.equal(runWasi("exit-pure", optimization, scratch("wasi-exit", optimization), { status: 5 }).stdout, "");
    assert.deepEqual(wasiImports("exit-pure", optimization), ["wasi_snapshot_preview1.proc_exit"]);
    const passed = runWasi("arguments", optimization, scratch("wasi-arguments", optimization), { args: ["\u03b1", "", "b c"], status: 3 });
    assert.deepEqual(lines(passed), ["[\u03b1][][b c]", "ok:3:\u03b1||b c"]);
    assert.deepEqual(lines(runWasi("arguments", optimization, scratch("wasi-arguments", optimization))), ["[]", "ok:0:"]);
  }

  // Standard input and output use the same host, with the contract of the native runtime.
  const wasiIo = program("wasi-io", `
def main :: unit -> i32 = \\() ->
    let! _prompt = IO.print "Name: "
    let! line = IO.gets ()
    do! IO.puts (Maybe.or "<eof>" line)
    do! IO.eputs "note"
    0
`);
  for (const optimization of optimizations) {
    for (const [input, line] of [
      ["hello\r\n", "hello"], ["", "<eof>"], ["\n", ""], ["\r\n", ""], ["tail", "tail"], ["tail\r", "tail\r"],
      ["x".repeat(131_072) + "\u65e5\ud83d\ude00\n", "x".repeat(131_072) + "\u65e5\ud83d\ude00"],
      ["h\u00e9llo\0\u65e5\u672c\ud83d\ude00\r\n", "h\u00e9llo\0\u65e5\u672c\ud83d\ude00"],
    ]) {
      const result = runWasi("wasi-io", optimization, scratch("wasi-io", optimization), { input });
      assert.equal(result.stdout, `Name: ${line}\n`);
      assert.equal(result.stderr, "note\n");
    }
    for (const bytes of [Buffer.from([0x80, 10]), Buffer.from([0xed, 0xa0, 0x80, 10])]) {
      const result = execute(process.execPath, ["--no-warnings", wasiHost, wasiBuild("wasi-io", optimization), "/work", scratch("wasi-io", optimization)], { input: bytes }, false);
      assert.notEqual(result.status, 0, "invalid UTF-8 input traps like the native runtime");
    }
    // Only the reached operations are imported, and `main` returns its exit code through proc_exit.
    assert.deepEqual(wasiImports("wasi-io", optimization), ["wasi_snapshot_preview1.fd_read", "wasi_snapshot_preview1.fd_write", "wasi_snapshot_preview1.proc_exit"]);
  }

  // The option and its errors; without a host the default output keeps its tsuzuri_io imports.
  const wasiProject = join(root, "project-wasi-io");
  const build = (...extra) => execute(compiler, ["build", wasiProject, ...extra, "-o", join(root, "wasi-cli-output")], {}, false);
  for (const [extra, expected] of [
    [["--target", "wasm32", "--wasm-host", "nope"], "unknown wasm host 'nope'; the supported host is wasi"],
    [["--target", "wasm32", "--wasm-host", "wasi", "--wasm-host", "wasi"], "--wasm-host specified more than once"],
    [["--wasm-host", "wasi"], "--wasm-host wasi requires wasm32 object or WASM output"],
    [["--target", "wasm64", "--wasm-host", "wasi"], "--wasm-host wasi requires wasm32 object or WASM output"],
    [["--target", "wasm32", "--emit", "llvm", "--wasm-host", "wasi"], "--wasm-host wasi requires wasm32 object or WASM output"],
    [["--target", "wasm32", "--emit", "header", "--wasm-host", "wasi"], "--wasm-host wasi requires wasm32 object or WASM output"],
    [["--target", "wasm32", "--wasm-feature", "threads", "--emit", "object", "--wasm-host", "wasi"], "--wasm-host wasi cannot be combined with --wasm-feature threads"],
  ]) {
    const result = build(...extra);
    assert.equal(result.status, 2, `${extra}\n${result.stderr}`);
    assert.ok(result.stderr.includes(expected), `${extra}\n${result.stderr}`);
  }
  assert.ok(!existsSync(join(root, "wasi-cli-output")), "a rejected option writes nothing");
  assert.ok(execute(compiler, ["run", wasiProject, "--wasm-host", "wasi"], {}, false).stderr.includes("--wasm-host is only valid with build"));
  // LLVM IR keeps the tsuzuri_io imports of the default output: the WASI runtime is compiled in only for objects and WASM.
  const imports = ir => ir.split("\n").filter(line => line.startsWith("declare") && line.includes("@tsuzuri_io_"));
  const plain = join(root, "wasi-plain.ll");
  execute(compiler, ["build", wasiProject, "--target", "wasm32", "--emit", "llvm", "-o", plain]);
  assert.equal(imports(readFileSync(plain, "utf8")).length, 2);
  assert.ok(imports(readFileSync(plain, "utf8")).every(line => line.includes('"wasm-import-module"="tsuzuri_io"')));
  const hostedObject = join(root, "wasi-hosted.o");
  execute(compiler, ["build", join(root, "project-files"), "--target", "wasm32", "--emit", "object", "--wasm-host", "wasi", "-o", hostedObject]);
  assert.deepEqual([...readFileSync(hostedObject).subarray(0, 4)], [0, 0x61, 0x73, 0x6d]);
  for (const optimization of optimizations) {
    const plainModule = join(root, `wasi-default${optimization}.wasm`);
    execute(compiler, ["build", wasiProject, "--target", "wasm32", optimization, "-o", plainModule]);
    assert.deepEqual(WebAssembly.Module.imports(new WebAssembly.Module(readFileSync(plainModule))).map(({ module, name: field }) => `${module}.${field}`).sort(), ["tsuzuri_io.read_line", "tsuzuri_io.write"]);
  }

  // A file of unknown size (a FIFO) exercises the growing read loop.
  const fifoReader = program("fifo", `
def sum_text :: own Result<[ubyte], Os.Error> -> string
fn sum_text result =
    match result with
    | Result.Ok data ->
        let mut sum = 0
        let mut index = 0
        while index < data.length do
            sum = (sum * 31 + (data[index] as i64)) % 1000000007
            index = index + 1
        "ok:" + str data.length + ":" + str sum
    | Result.Error error -> Os.message (ref error)

def main :: unit -> i32 = \\() ->
    let! bytes = File.read_all "pipe"
    do! say (sum_text bytes)
    0
`);
  for (const optimization of optimizations) {
    const cwd = scratch("fifo", optimization);
    execute("mkfifo", [join(cwd, "pipe")]);
    const payload = Buffer.alloc(300_000);
    for (let index = 0; index < payload.length; index++) payload[index] = (index * 7 + (index >> 8)) & 255;
    let sum = 0n;
    for (const byte of payload) sum = (sum * 31n + BigInt(byte)) % 1000000007n;
    const child = spawn(fifoReader(optimization), [], { cwd, stdio: ["ignore", "pipe", "inherit"] });
    let stdout = "";
    child.stdout.on("data", chunk => { stdout += chunk; });
    const finished = new Promise(resolveChild => child.once("close", resolveChild));
    const writer = createWriteStream(join(cwd, "pipe"));
    await new Promise((resolveWrite, rejectWrite) => { writer.once("error", rejectWrite); writer.end(payload, resolveWrite); });
    assert.equal(await finished, 0);
    assert.equal(stdout, `ok:${payload.length}:${sum}\n`);
  }

  // PM23: single-buffer whole-file read allocates exact file size once under --allocator counting.
  {
    const wholeDir = join(root, "project-pm23-whole");
    mkdirSync(wholeDir, { recursive: true });
    writeFileSync(join(wholeDir, "Main.tz"), wholeReadCountingSource);
    for (const optimization of optimizations) {
      const exe = join(wholeDir, `whole${optimization}`);
      execute(compiler, ["build", wholeDir, "--allocator", "counting", optimization, "-o", exe]);
      const cwd = scratch("pm23-whole", optimization);
      writeFileSync(join(cwd, "full.bin"), Buffer.alloc(100_000, 0x5a));
      writeFileSync(join(cwd, "none.bin"), Buffer.alloc(0));
      checkWholeReadCounting(lines(run(exe, cwd)));
    }
  }

  // PM27: File.reads adopts heap-sized all-ASCII buffers without copying while preserving exact
  // results, canonical SSO, Os.decode copy semantics (D6), WASI counting, and latin1_fits limits.
  {
    const pm27BoundaryDir = join(root, "project-pm27-boundary");
    mkdirSync(pm27BoundaryDir, { recursive: true });
    writeFileSync(join(pm27BoundaryDir, "Main.tz"), pm27BoundarySource);
    for (const [label, extra] of [["o0-default", ["-O0"]], ["o0-llvm", ["-O0", "--backend", "llvm"]], ["o3", ["-O3"]]]) {
      const exe = join(pm27BoundaryDir, `pm27-${label}`);
      execute(compiler, ["build", pm27BoundaryDir, ...extra, "-o", exe]);
      const cwd = scratch("pm27-bound", label);
      writePm27BoundaryFixtures(cwd);
      assert.deepEqual(lines(run(exe, cwd)), ["abcdefghijklmnop"]);
    }
    for (const optimization of optimizations) {
      const wasmPath = join(pm27BoundaryDir, `pm27-wasi${optimization}.wasm`);
      execute(compiler, ["build", pm27BoundaryDir, "--target", "wasm32", "--wasm-host", "wasi", optimization, "-o", wasmPath]);
      const cwd = scratch("pm27-wasi-bound", optimization);
      writePm27BoundaryFixtures(cwd);
      const wasiRun = execute(process.execPath, ["--no-warnings", wasiHost, wasmPath, "/work", cwd], {
        env: { ...process.env, TZ_WASI_ENV: "{}" },
      });
      assert.deepEqual(lines(wasiRun), ["abcdefghijklmnop"]);
    }

    // Counting allocations on native (-O0/-O3) and WASI wasm32 (-O3) (including Os.decode D6 check).
    const pm27CountDir = join(root, "project-pm27-count");
    mkdirSync(pm27CountDir, { recursive: true });
    writeFileSync(join(pm27CountDir, "Main.tz"), pm27CountingSource);
    for (const optimization of optimizations) {
      const nativeCountExe = join(pm27CountDir, `pm27-count-native${optimization}`);
      execute(compiler, ["build", pm27CountDir, "--allocator", "counting", optimization, "-o", nativeCountExe]);
      const natCountDir = scratch("pm27-count-native", optimization);
      writePm27CountingFixtures(natCountDir);
      assert.deepEqual(lines(run(nativeCountExe, natCountDir)), pm27NativeCountingExpected);
    }

    const wasiCountWasm = join(pm27CountDir, "pm27-count-wasi.wasm");
    execute(compiler, ["build", pm27CountDir, "--target", "wasm32", "--wasm-host", "wasi", "--allocator", "counting", "-O3", "-o", wasiCountWasm]);
    const wasiCountDir = scratch("pm27-count-wasi", "O3");
    writePm27CountingFixtures(wasiCountDir);
    const wasiCountRun = execute(process.execPath, ["--no-warnings", wasiHost, wasiCountWasm, "/work", wasiCountDir], {
      env: { ...process.env, TZ_WASI_ENV: "{}" },
    });
    assert.deepEqual(lines(wasiCountRun), [
      "a1:true:1:1:1:true",
      "a15:true:1:1:15:true",
      "a16:true:1:1:16:true",
      "cafe:true:0:0:0:true",
      "bad:true:0:0:0:true",
      "d6:100:1:1:100",
    ]);

    // WASI --wasm-max-memory 4MiB: latin1_fits traps at 1,700,000 B ASCII and succeeds at 1,500,000 B.
    const pm27LimitDir = join(root, "project-pm27-limit");
    mkdirSync(pm27LimitDir, { recursive: true });
    writeFileSync(join(pm27LimitDir, "Main.tz"), `
def main :: unit -> i32 = \\() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 3i32
    | Result.Ok args ->
        let! res = File.reads (strdup (ref args[0]))
        match res with
        | Result.Ok t ->
            do! IO.puts (str t.length)
            0i32
        | Result.Error _ -> 2i32
`);
    for (const optimization of optimizations) {
      const limitWasm = join(pm27LimitDir, `pm27-limit${optimization}.wasm`);
      execute(compiler, ["build", pm27LimitDir, "--target", "wasm32", "--wasm-host", "wasi", "--wasm-max-memory", "4MiB", optimization, "-o", limitWasm]);
      const cwd = scratch("pm27-limit", optimization);
      // 4 MiB = 4,194,304 B -> latin1_fits limit is (4,194,304 - 32) / 2 = 2,097,136 units.
      // 2,000,000 B fits both the single read buffer and latin1_fits; 2,100,000 B fits the read
      // buffer (~2.0 MiB) but exceeds latin1_fits (4,200,000 > 4,194,272) and must trap.
      writeFileSync(join(cwd, "ok.txt"), Buffer.alloc(1_500_000, 0x61));
      writeFileSync(join(cwd, "ok2m.txt"), Buffer.alloc(2_000_000, 0x61));
      writeFileSync(join(cwd, "too_big.txt"), Buffer.alloc(2_100_000, 0x61));
      const okRun = execute(process.execPath, ["--no-warnings", wasiHost, limitWasm, "/work", cwd, "ok.txt"], {
        env: { ...process.env, TZ_WASI_ENV: "{}" },
      });
      assert.deepEqual(lines(okRun), ["1500000"]);
      const ok2mRun = execute(process.execPath, ["--no-warnings", wasiHost, limitWasm, "/work", cwd, "ok2m.txt"], {
        env: { ...process.env, TZ_WASI_ENV: "{}" },
      });
      assert.deepEqual(lines(ok2mRun), ["2000000"]);
      const trapRun = spawnSync(process.execPath, ["--no-warnings", wasiHost, limitWasm, "/work", cwd, "too_big.txt"], {
        encoding: "utf8",
        timeout: 60_000,
        env: { ...process.env, TZ_WASI_ENV: "{}" },
      });
      assert.notEqual(trapRun.status, 0, `WASI 4MiB latin1_fits must trap on 2,100,000 B ASCII (${optimization})`);
    }
  }

  // PM23 (D4): whole-file read of a regular file whose size cannot be allocated traps (exits by signal without printing a Result).
  if (process.platform === "darwin" || process.platform === "linux") {
    const oomSize = process.platform === "darwin" ? 2 ** 46 : 2 * 2 ** 30;
    const oomProbeC = join(root, "oom-probe.c");
    const oomProbeBin = join(root, "oom-probe");
    writeFileSync(oomProbeC, `#include <stdint.h>
#include <stdlib.h>
int main(int argc, char **argv) {
    if (argc != 2) return 2;
    size_t n = (size_t)strtoull(argv[1], NULL, 10);
    void *volatile p = malloc(n);
    if (p != NULL) { free(p); return 1; }
    return 0;
}
`);
    execute(clang, ["-O0", oomProbeC, "-o", oomProbeBin]);
    const runMaybeLimited = (exe, args, cwd) => {
      if (process.platform === "linux") {
        return spawnSync("/bin/sh", ["-c", 'ulimit -v 1048576 && exec "$@"', "_", exe, ...args], {
          cwd, encoding: "utf8", timeout: 60_000,
        });
      }
      return spawnSync(exe, args, { cwd, encoding: "utf8", timeout: 60_000 });
    };
    const probeResult = runMaybeLimited(oomProbeBin, [String(oomSize)], root);
    if (probeResult.error || probeResult.status !== 0) {
      console.log(`OS: skip: allocation-failure trap (malloc(${oomSize}) did not fail in probe: status=${probeResult.status} signal=${probeResult.signal})`);
    } else {
      const oomReader = program("oom-read", `
def main :: unit -> i32 = \\() ->
    let! loaded = File.read_all "huge.bin"
    do! say (length_text loaded)
    0
`);
      for (const optimization of optimizations) {
        const cwd = scratch("oom-read", optimization);
        const huge = join(cwd, "huge.bin");
        let created = false;
        try {
          writeFileSync(huge, "");
          truncateSync(huge, oomSize);
          created = statSync(huge).size === oomSize;
        } catch (error) {
          console.log(`OS: skip: allocation-failure trap (cannot create ${oomSize}-byte sparse file: ${error.code ?? error.message})`);
        }
        if (!created) {
          rmSync(huge, { force: true });
          break;
        }
        try {
          const res = runMaybeLimited(oomReader(optimization), [], cwd);
          assert.ifError(res.error);
          assert.equal(res.stdout, "", `expected trap without File.read_all result:\n${res.stdout}\n${res.stderr}`);
          assert.ok(res.signal !== null, `expected termination by signal, got status=${res.status}\n${res.stderr}`);
        } finally {
          rmSync(huge, { force: true });
        }
      }
    }
  }

  // GA23: opt-in large-file read/write above INT_MAX (2 GiB - 1 B) and 2^31 B.
  if (process.env.TSUZURI_OS_LARGE_FILE === "1" && os.totalmem() >= 8 * 2 ** 30) {
    const largeFiles = program("large-files", `
def probe_read :: own Result<[ubyte], Os.Error> -> string
fn probe_read result =
    match result with
    | Result.Ok data ->
        let n = data.length
        let b0 = data[0] as i64
        let b1 = data[1073741823] as i64
        let b2 = data[1073741824] as i64
        let b3 = data[n - 1] as i64
        "ok:" + str n + ":" + str b0 + "," + str b1 + "," + str b2 + "," + str b3
    | Result.Error error -> Os.message (ref error)

def main :: unit -> i32 = \\() ->
    let! r1 = File.read_all "intmax.bin"
    do! say (probe_read r1)
    let! r2 = File.read_all "over.bin"
    do! say (probe_read r2)
    let mut big: [ubyte] = Array.zero_create 2147483649
    Array.write 0 7uy (ref mut big)
    Array.write 2147483648 9uy (ref mut big)
    let! opened = File.open "/dev/null" File.Write
    let handle = Result.get opened
    let s1 = File.write_slice handle (ref big)
    do! say (unit_text s1)
    let! s2 = File.write_all "out.bin" big
    do! say (unit_text s2)
    let big2: [ubyte] = Array.zero_create 2147483648
    let! s3 = File.write handle big2
    do! say (unit_text s3)
    let! _ = File.close handle
    0
`);
    const cwd = scratch("large-files", "-O3");
    const makeSparse = (name, size, markers) => {
      const file = join(cwd, name);
      writeFileSync(file, "");
      truncateSync(file, size);
      const fd = openSync(file, "r+");
      try {
        for (const [offset, byte] of markers) {
          writeSync(fd, Buffer.from([byte]), 0, 1, offset);
        }
      } finally {
        closeSync(fd);
      }
      return file;
    };
    const intmaxPath = makeSparse("intmax.bin", 2_147_483_647, [
      [0, 1],
      [2 ** 30 - 1, 2],
      [2 ** 30, 3],
      [2_147_483_646, 4],
    ]);
    const overPath = makeSparse("over.bin", 2_147_483_649, [
      [0, 1],
      [2 ** 30 - 1, 2],
      [2 ** 30, 3],
      [2_147_483_648, 5],
    ]);
    const outPath = join(cwd, "out.bin");
    try {
      const executable = largeFiles("-O3");
      const result = execute(executable, [], { cwd, timeout: 600_000 });
      assert.deepEqual(lines(result), [
        "ok:2147483647:1,2,3,4",
        "ok:2147483649:1,2,3,5",
        "ok",
        "ok",
        "ok",
      ]);
      assert.equal(statSync(outPath).size, 2_147_483_649);
      const outFd = openSync(outPath, "r");
      try {
        const first = Buffer.alloc(1);
        const last = Buffer.alloc(1);
        assert.equal(readSync(outFd, first, 0, 1, 0), 1);
        assert.equal(readSync(outFd, last, 0, 1, 2_147_483_648), 1);
        assert.equal(first[0], 7);
        assert.equal(last[0], 9);
      } finally {
        closeSync(outFd);
      }
      console.log("OS: large files (>2 GiB read/write) passed");
    } finally {
      rmSync(intmaxPath, { force: true });
      rmSync(overPath, { force: true });
      rmSync(outPath, { force: true });
    }
  } else {
    console.log("OS: skip: large files (set TSUZURI_OS_LARGE_FILE=1; needs 8 GiB of memory)");
  }

  // 16. Allocation tracking plus ASan and UBSan: the runtime's own temporaries and every owned result are freed.
  const tracked = program("tracked", `
def size_text :: own Result<File.Metadata, Os.Error> -> string
fn size_text result =
    match result with
    | Result.Ok meta -> "size:" + str meta.size
    | Result.Error error -> Os.message (ref error)

def count_text :: own Result<[string], Os.Error> -> string
fn count_text result =
    match result with
    | Result.Ok names -> "walked:" + str names.length
    | Result.Error error -> Os.message (ref error)

def output_length_text :: own Result<Process.Output, Os.Error> -> string
fn output_length_text result =
    match result with
    | Result.Ok output -> "ran:" + str output.stdout.length
    | Result.Error error -> Os.message (ref error)

def handle_text :: own Result<File.Handle, Os.Error> -> IO<string>
fn handle_text opened =
    match opened with
    | Result.Error error -> IO.pure (Os.message (ref error))
    | Result.Ok handle -> IO {
        let! wrote = File.write handle [1ubyte, 2ubyte, 3ubyte]
        let extra = [4ubyte, 5ubyte]
        let _wrote_slice = File.write_slice handle (ref extra)
        let! closed = File.close handle
        let! again = File.open "s.bin" File.Read
        return! match again with
            | Result.Error error -> IO.pure (Os.message (ref error))
            | Result.Ok reader -> IO {
                let mut scratch_buf = [0ubyte, 0ubyte]
                let _direct = File.read_into reader (ref mut scratch_buf)
                let! bytes = File.read reader 100
                let! finished = File.close reader
                return unit_text wrote + "," + unit_text closed + "," + length_text bytes + "," + unit_text finished
            }
    }

def first_part :: unit -> IO<unit>
fn first_part _unit = IO {
    let! written = File.writes "t.txt" "tracked \\u65e5\\u672c"
    let! read = File.reads "t.txt"
    let! bytes = File.read_all "t.txt"
    // PM27 ASan/UBSan + leak check on adopted ASCII (16B, 4KiB), SSO ASCII (<=15B), empty, and invalid UTF-8.
    let! _w0 = File.writes "pm27_empty.txt" ""
    let! _w15 = File.writes "pm27_15.txt" "abcdefghijklmno"
    let! _w16 = File.writes "pm27_16.txt" "abcdefghijklmnop"
    let! _w4k = File.writes "pm27_4k.txt" (String.repeat 256 (ref "0123456789abcdef"))
    let! _wb = File.write_all "pm27_bad.bin" [0x61ubyte, 0x62ubyte, 0x80ubyte]
    let! r0 = File.reads "pm27_empty.txt"
    let! r15 = File.reads "pm27_15.txt"
    let! r16 = File.reads "pm27_16.txt"
    let! r4k = File.reads "pm27_4k.txt"
    let! rb = File.reads "pm27_bad.bin"
    assert (match r0 with | Result.Ok s -> s == "" | _ -> false)
    assert (match r15 with | Result.Ok s -> s == "abcdefghijklmno" | _ -> false)
    assert (match r16 with | Result.Ok s -> s == "abcdefghijklmnop" | _ -> false)
    assert (match r4k with | Result.Ok s -> s.length == 4096 | _ -> false)
    assert (match rb with | Result.Error e -> e.code == 0i32 | _ -> false)
    let! _rm0 = File.rm "pm27_empty.txt"
    let! _rm15 = File.rm "pm27_15.txt"
    let! _rm16 = File.rm "pm27_16.txt"
    let! _rm4k = File.rm "pm27_4k.txt"
    let! _rmb = File.rm "pm27_bad.bin"
    let! created = Dir.make "tracked-dir"
    let! listed = Dir.ls "."
    let! args = Env.args ()
    do! say (unit_text written)
    do! say (text_text read)
    do! say (bytes_text bytes)
    do! say (unit_text created)
    do! say (names_text listed)
    do! say (names_text args)
}

def second_part :: unit -> IO<unit>
fn second_part _unit = IO {
    let! home = Env.var "TZ_E08"
    let! cwd = Env.cwd ()
    let! random = Random.bytes 300
    let! missing = File.reads "nope"
    let! removed = File.rm "t.txt"
    let! dir_removed = Dir.rm "tracked-dir"
    do! say (option_text home)
    do! say (text_text cwd)
    do! say (length_text random)
    do! say (text_text missing)
    do! say (unit_text removed)
    do! say (unit_text dir_removed)
}

def third_part :: unit -> IO<unit>
fn third_part _unit = IO {
    let! streamed = File.open "s.bin" File.Write
    let! streams = handle_text streamed
    let! described = File.stat "."
    let! walked = Dir.walk "."
    let! ran = Process.run "cat" ["-"] [104ubyte, 105ubyte]
    do! say streams
    do! say (size_text described)
    do! say (count_text walked)
    do! say (output_length_text ran)
}

def main :: unit -> i32 = \\() ->
    do! first_part ()
    do! second_part ()
    do! third_part ()
    0
`);
  tracked(optimizations[0]);
  const irPath = join(root, "tracked.ll");
  execute(compiler, ["build", join(root, "project-tracked"), "--emit", "llvm", "-o", irPath]);
  writeFileSync(irPath, readFileSync(irPath, "utf8").replaceAll("@malloc", "@tracked_alloc").replaceAll("@calloc", "@tracked_calloc").replaceAll("@free", "@tracked_free").replaceAll("@realloc", "@tracked_realloc"));
  const harness = join(root, "tracked-host.c");
  writeFileSync(harness, `#include <assert.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
extern int32_t tsuzuri_main(void);
extern void tsuzuri_os_set_args(int32_t, char **);
static uint64_t live;
void *tracked_alloc(uint64_t size) {
    uint64_t *value = malloc((size_t)size + 16);
    assert(value);
    value[0] = size;
    value[1] = UINT64_C(0x51a110ca7e);
    live += size;
    return value + 2;
}
void *tracked_calloc(uint64_t count, uint64_t size) { uint64_t total = count * size; void *p = tracked_alloc(total); if (p) memset(p, 0, (size_t)total); return p; }
void tracked_free(void *pointer) {
    if (!pointer) return;
    uint64_t *value = (uint64_t *)pointer - 2;
    assert(value[1] == UINT64_C(0x51a110ca7e) && live >= value[0]);
    live -= value[0];
    value[1] = 0;
    free(value);
}
void *tracked_realloc(void *pointer, uint64_t size) {
    if (!pointer) return tracked_alloc(size);
    uint64_t previous = ((uint64_t *)pointer)[-2];
    void *next = tracked_alloc(size);
    memcpy(next, pointer, (size_t)(previous < size ? previous : size));
    tracked_free(pointer);
    return next;
}
// The runtime's own temporaries are counted as well: os.c is compiled with these in place of the C library's.
static int64_t temporaries;
void *tz_test_malloc(size_t size) { void *value = malloc(size); if (value) temporaries++; return value; }
void *tz_test_calloc(size_t count, size_t size) { void *value = calloc(count, size); if (value) temporaries++; return value; }
void *tz_test_realloc(void *pointer, size_t size) {
    void *value = realloc(pointer, size);
    if (value && !pointer) temporaries++;
    return value;
}
void tz_test_free(void *pointer) { if (pointer) temporaries--; free(pointer); }
char *tz_test_strdup(const char *text) { char *value = strdup(text); if (value) temporaries++; return value; }
int main(int argc, char **argv) {
    tsuzuri_os_set_args(argc, argv);
    for (int index = 0; index < 64; index++) {
        assert(tsuzuri_main() == 0);
        assert(live == 0);
        assert(temporaries == 0);
    }
    return 0;
}
`);
  const runtime = join(root, "os-tracked.c");
  const original = readFileSync("src/runtime/os.c", "utf8");
  assert.ok(original.includes("#include <dirent.h>"));
  writeFileSync(runtime, original.replace("#include <dirent.h>", `#include <stdlib.h>
#include <string.h>
#define malloc tz_test_malloc
#define calloc tz_test_calloc
#define realloc tz_test_realloc
#define free tz_test_free
#define strdup tz_test_strdup
void *tz_test_malloc(size_t);
void *tz_test_calloc(size_t, size_t);
void *tz_test_realloc(void *, size_t);
void tz_test_free(void *);
char *tz_test_strdup(const char *);
#include <dirent.h>`));
  for (const optimization of optimizations) {
    const executable = join(root, `tracked${optimization}`);
    execute(clang, [optimization, "-fsanitize=address,undefined", "-fno-omit-frame-pointer", "-Wno-override-module", irPath, runtime, "src/runtime/io.c", harness, "-lm", "-o", executable]);
    const result = run(executable, scratch("tracked", optimization), { args: ["one", "two"], env: { TZ_E08: "tracked-value" } });
    assert.equal(lines(result).length, 16 * 64);
  }
  console.log("OS: native and wasm32 File, Dir, Path, Env, Time, Random, exit codes, and allocation tracking at -O0 and -O3 passed");
  }
} finally {
  rmSync(root, { recursive: true, force: true });
}
