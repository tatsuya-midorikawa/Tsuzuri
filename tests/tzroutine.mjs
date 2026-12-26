// tzroutine { } end to end (TZ02): programs built and run by the compiler at -O0 and -O3 with 1 and 4
// Ps, the end-of-main wait, a trap inside a tzroutine, `tsuzuri test` and the rejected targets. The
// exports of tests/fixtures/tzroutine (with the allocation tracking) run in `features.mjs tzroutine`.
//
// usage: node tests/tzroutine.mjs [target/debug/tsuzuri]
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, "target/debug/tsuzuri"));
const temporary = mkdtempSync(join(tmpdir(), "tsuzuri-tzroutine-"));

function execute(program, args, success = true, environment = {}) {
  const result = spawnSync(program, args, {
    cwd: root, encoding: "utf8", timeout: 300_000, maxBuffer: 16 * 1024 * 1024,
    env: { ...process.env, ...environment },
  });
  if (result.error) throw result.error;
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
const cli = (args, success, environment) => execute(compiler, args, success, environment);
// Windows's console text mode writes CRLF.
const lines = (text) => text.replace(/\r\n/g, "\n");

// One project per directory: a project reads every source below its root.
let projects = 0;
function project(source) {
  const directory = join(temporary, `p${projects++}`);
  mkdirSync(directory);
  writeFileSync(join(directory, "Main.tz"), source);
  return directory;
}

const programs = [
  // The example of the ticket: the result is read after the children are counted.
  [`let total = Arc.new (Atomic.create 0i64)
let done = Arc.new (Atomic.create 0i64)
for i in 0 ..< 100 do
    let mine = Arc.share (ref total)
    let finished = Arc.share (ref done)
    tzroutine {
        let _sum = Atomic.fetch_add (Arc.get (ref mine)) (i as i64)
        let _count = Atomic.fetch_add (Arc.get (ref finished)) 1i64
    }
while Atomic.load (Arc.get (ref done)) < 100i64 do
    Routine.yield ()
$"sum={Atomic.load (Arc.get (ref total))}"
`, "sum=4950\n"],
  // main waits for its tzroutines before it prints the value of the last expression.
  [`tzroutine {
    do! IO.puts "child"
}
42
`, "child\n42\n"],
  // A grandchild is waited for too, and a def main waits before it returns.
  [`def main :: unit -> i32 = \\() ->
    tzroutine {
        tzroutine {
            do! IO.puts "grandchild"
        }
    }
    0
`, "grandchild\n"],
  // Routine.go runs its owned function once.
  [`Routine.go (Owned.function (\\() -> {
    do! IO.puts "go"
}))
7
`, "go\n7\n"],
  // A30: a function value that captures only owned values becomes an owned function, directly and
  // through a pipeline. The string is the function's own, so the tzroutine reads it after
  // \`spawn\` returned (a function value that borrowed it is E1013).
  [`def spawn :: i64 -> unit
fn spawn count =
    let text = String.repeat count (ref "abcdefgh")
    let g: unit -> unit = \\() -> {
        Time.sleep 20000000;
        do! IO.puts $"{String.len (ref text)} {text}"
    }
    Routine.go (Owned.function g)

def main :: unit -> i32 = \\() ->
    spawn 4
    0
`, "32 abcdefghabcdefghabcdefghabcdefgh\n"],
  [`def later :: own Owned.Function<unit, unit> -> unit = \\work -> Routine.go work

def main :: unit -> i32 = \\() ->
    let label = "piped"
    let h: unit -> unit = \\() -> {
        Time.sleep 20000000;
        do! IO.puts label
    }
    later (h |> Owned.function)
    0
`, "piped\n"],
  // The result of \`Owned.call\` does not borrow the owned function (A30): \`f\` becomes an owned
  // function of its own, here and through a pipeline.
  [`def make :: own Owned.Function<unit, unit -> unit> -> unit
fn make factory =
    let f = Owned.call (ref factory) ()
    Routine.go (Owned.function f)

def remake :: own Owned.Function<unit, unit -> unit> -> unit
fn remake factory =
    let f = () |> Owned.call (ref factory)
    Routine.go (Owned.function f)

def hello :: unit -> unit = \\() -> {
    do! IO.puts "hello"
}

def main :: unit -> i32 = \\() ->
    make (Owned.function (\\() -> hello))
    Time.sleep 50000000
    remake (Owned.function (\\() -> hello))
    Time.sleep 50000000
    0
`, "hello\nhello\n"],
  // A tzroutine spawned by a child of Routine.scope is waited for by the scope, so Routine.scope
  // returns after it.
  [`let counter = Arc.new (Atomic.create 0i64)
let _seen = Routine.scope (ref counter) 4 (\\shared index -> {
    let mine = Arc.share shared;
    tzroutine {
        for _i in 0 ..< 2000 do
            Routine.yield ()
        let _n = Atomic.fetch_add (Arc.get (ref mine)) 1i64
    };
    index
})
Atomic.load (Arc.get (ref counter))
`, "4\n"],
  // The IO entry waits in tsuzuri_main.
  [`do! IO.puts "first"
tzroutine {
    do! IO.puts "second"
}
`, "first\nsecond\n"],
  // A tzroutine that waits for a Routine.scope gives its P away: with one P, the children of the
  // scope and the tzroutines that they spawn still run.
  [`let done = Arc.new (Atomic.create 0i64)
let outer = Arc.share (ref done)
tzroutine {
    let shared = Arc.share (ref outer)
    let _results = Routine.scope (ref shared) 2 (\\arc index -> {
        let mine = Arc.share arc;
        tzroutine {
            let _added = Atomic.fetch_add (Arc.get (ref mine)) 1i64
        };
        index
    })
    let _last = Atomic.fetch_add (Arc.get (ref outer)) 10i64
}
while Atomic.load (Arc.get (ref done)) < 12i64 do
    Routine.yield ()
$"done={Atomic.load (Arc.get (ref done))}"
`, "done=12\n"],
  // A trap in a chunk of Parallel inside a failure domain skips what the chunk would have left; the
  // domain restores the spawn scope, so main still waits for the tzroutine spawned after it.
  [`def explode :: i64 -> i64
fn explode n =
    let results = Parallel.init 1 (\\index -> {
        let zero = n - n;
        index / zero
    })
    results[0]

let failed = match Domain.run (\\() -> explode 3) with
    | Result.Ok _ -> 0
    | Result.Error _ -> 1
tzroutine {
    let mut spin = 0i64
    while spin < 200000i64 do
        spin = spin + 1
    do! IO.puts "child"
}
$"failed={failed}"
`, "child\nfailed=1\n"],
  // A tzroutine back from parallel work (three chunks on the scheduler) gets a P even when the only
  // one keeps running a tzroutine that yields until the returning one sets a flag: the sum.
  [`let flag = Arc.new (Atomic.create 0i64)
let done = Arc.new (Atomic.create 0i64)
let setter = Arc.share (ref flag)
let first = Arc.share (ref done)
tzroutine {
    let values = Parallel.init 10000 (\\index -> index)
    Atomic.store (Arc.get (ref setter)) (Parallel.sum (ref values))
    let _n = Atomic.fetch_add (Arc.get (ref first)) 1i64
}
let watcher = Arc.share (ref flag)
let second = Arc.share (ref done)
tzroutine {
    while Atomic.load (Arc.get (ref watcher)) == 0i64 do
        Routine.yield ()
    let _n = Atomic.fetch_add (Arc.get (ref second)) 1i64
}
while Atomic.load (Arc.get (ref done)) < 2i64 do
    Routine.yield ()
$"done={Atomic.load (Arc.get (ref done))} sum={Atomic.load (Arc.get (ref flag))}"
`, "done=2 sum=49995000\n"],
  // A failure domain inside a tzroutine whose parallel work traps: nothing that the trap left keeps
  // the tzroutine from yielding and spawning again.
  [`def explode :: i64 -> i64
fn explode n =
    let results = Parallel.init 2 (\\index -> {
        let zero = n - n;
        index / zero
    })
    results[0]

let done = Arc.new (Atomic.create 0i64)
let outer = Arc.share (ref done)
tzroutine {
    let failed = match Domain.run (\\() -> explode 3) with
        | Result.Ok _ -> 0i64
        | Result.Error _ -> 1i64
    for _i in 0 ..< 10 do
        Routine.yield ()
    let mine = Arc.share (ref outer)
    tzroutine {
        let _n = Atomic.fetch_add (Arc.get (ref mine)) 10i64
    }
    let _n = Atomic.fetch_add (Arc.get (ref outer)) failed
}
while Atomic.load (Arc.get (ref done)) < 11i64 do
    Routine.yield ()
$"done={Atomic.load (Arc.get (ref done))}"
`, "done=11\n"],
  // The lock mark is per thread and a tzroutine moves between threads at its yields: optimized
  // code must not keep the mark's address across them (no false trap, every lock counted).
  [`def work :: ref Arc<Mutex<i64>> -> ref Arc<Atomic<i64>> -> unit
fn work lock done =
    for _round in 0 ..< 200 do
        Routine.yield ()
        let _value = Mutex.with_lock (Arc.get lock) (\\value -> { deref value = deref value + 1; deref value })
        Routine.yield ()
    let _finished = Atomic.fetch_add (Arc.get done) 1i64

let lock = Arc.new (Mutex.create 0i64)
let done = Arc.new (Atomic.create 0i64)
for _i in 0 ..< 16 do
    let mine = Arc.share (ref lock)
    let finished = Arc.share (ref done)
    tzroutine {
        work (ref mine) (ref finished)
    }
while Atomic.load (Arc.get (ref done)) < 16i64 do
    Routine.yield ()
let total = Mutex.with_lock (Arc.get (ref lock)) (\\value -> deref value)
$"total={total}"
`, "total=3200\n"],
  // The function values and captures of tests/tasks.mjs (TZ12 removed Task), with the same values.
  // A record of a function value that captured a string is captured, and called in the tzroutine.
  [`record Callback { call: i64 -> i64 }
let text = "hello"
let callback = Callback { call: \\n -> n + text.length }
let answers: Channel<i64> = Channel.make 1
let answer = Channel.share answers
tzroutine {
    Channel.send answer (callback.call 37)
}
match Channel.recv answers with
| Maybe.Some value -> value
| Maybe.None -> -1
`, "42\n"],
  // One owned function moves out of a record into the tzroutine; the other is dropped with the rest.
  [`record Pending { first: Owned.Function<unit, string>, second: Owned.Function<unit, string> }
let pending = Pending { first: Owned.function (\\() -> "first"), second: Owned.function (\\() -> "second") }
let first = pending.first
let answers: Channel<i64> = Channel.make 1
let answer = Channel.share answers
tzroutine {
    let text = Owned.call (ref first) ()
    Channel.send answer text.length
}
match Channel.recv answers with
| Maybe.Some value -> value
| Maybe.None -> -1
`, "5\n"],
  // The tzroutine copies the value at the spawn: the assignment after it is not seen.
  [`let mut value = 20
let answers: Channel<i64> = Channel.make 1
let answer = Channel.share answers
tzroutine {
    Channel.send answer value
}
value = 22
let seen = match Channel.recv answers with
    | Maybe.Some first -> first
    | Maybe.None -> -1
seen + value
`, "42\n"],
  // TZ05: the ticket's example of a timeout.
  [`let never: Channel<i64> = Channel.make 0
let deadline = Time.after (50 * Time.millisecond())
let result =
    select
    | recv _ from never -> "value"
    | recv _ from deadline -> "timeout"
do! IO.puts result
`, "timeout\n"],
  // TZ07: the ticket's example: a worker stops when its context is cancelled, and main does not wait
  // for ever at its end.
  [`let root = Context.background ()
let ctx = Context.with_cancel root
let ticks: Channel<i64> = Channel.make 0
let worker_ctx = Context.share ctx
let out = Channel.share ticks
tzroutine {
    let done = Context.done worker_ctx
    let mut n = 0i64
    let mut running = true
    while running do
        select
        | recv _ from done -> running = false
        | send n to out -> n = n + 1
}
let mut seen = 0i64
for _ in 1 ..= 3 do
    match Channel.recv ticks with
    | Maybe.Some _ -> seen = seen + 1
    | Maybe.None -> ()
Context.cancel ctx
$"stopped after {seen}"
`, "stopped after 3\n"],
  // An ErrGroup whose functions watch the group's context: the first error stops the others.
  [`let group: ErrGroup<string> = ErrGroup.create ()
for i in 1 ..= 8 do
    let ctx = ErrGroup.context group
    ErrGroup.go group (Owned.function (\\() ->
        if i == 5 then Result.Error "five failed"
        else {
            let done = Context.done ctx;
            let _closed = Channel.recv done;
            Result.Ok ()
        }))
match ErrGroup.wait group with
| Result.Ok _ -> "ok"
| Result.Error message -> message
`, "five failed\n"],
  // A context whose deadline is an hour away does not keep main waiting: the end of main stops it.
  [`let root = Context.background ()
let ctx = Context.with_timeout root Time.hour()
let _after = Context.after_func ctx (Owned.function (\\() -> ()))
Context.is_done ctx
`, "false\n"],
  // A ticker and a quit channel in one select loop; main waits for the worker's first tick and quits it.
  [`def worker :: ref Channel<unit> -> ref Channel<i64> -> ref Channel<unit> -> unit
fn worker quit report first =
    let ticker = Ticker.create (2 * Time.millisecond())
    let ticks = Ticker.channel ticker
    let mut count = 0i64
    let mut running = true
    while running do
        select
        | recv _ from ticks -> {
            count = count + 1;
            if count == 1 then Channel.send first ()
        }
        | recv _ from quit -> running = false
    Channel.send report count

def run :: unit -> string
fn run _ =
    let quit: Channel<unit> = Channel.make 0
    let reports: Channel<i64> = Channel.make 1
    let firsts: Channel<unit> = Channel.make 1
    let worker_quit = Channel.share quit
    let worker_report = Channel.share reports
    let worker_first = Channel.share firsts
    tzroutine {
        worker (ref worker_quit) (ref worker_report) (ref worker_first)
    }
    let _ticked = Channel.recv firsts
    Channel.send quit ()
    match Channel.recv reports with
    | Maybe.Some count -> if count >= 1 then "stopped after ticks" else "no tick"
    | Maybe.None -> "closed"

run ()
`, "stopped after ticks\n"],
  // W23: an Anchor token sent over a Channel to a tzroutine on another OS thread returns WrongThread,
  // while an Anchor created inside a tzroutine pins its G to its M across 1,000 yields.
  [`let main_anchor = Anchor.create 99i64
let main_tok = Anchor.token (ref main_anchor)
let out: Channel<i64> = Channel.make 2
let out_other = Channel.share out
let out_pinned = Channel.share out
tzroutine {
    let other_code = match Anchor.read (\\(n: ref i64) -> deref n) main_tok with
        | Result.Error Anchor.WrongThread -> 1
        | _ -> 0
    Channel.send out_other other_code
}
tzroutine {
    let local_anchor = Anchor.create 7i64
    let local_tok = Anchor.token (ref local_anchor)
    let mut ok = 0i64
    for _ in 1 ..= 1000 do
        Routine.yield ()
        match Anchor.read (\\(n: ref i64) -> deref n) local_tok with
        | Result.Ok 7 -> ok = ok + 1
        | _ -> ()
    Channel.send out_pinned ok
}
let r1 = match Channel.recv out with
    | Maybe.Some v -> v
    | Maybe.None -> -1
let r2 = match Channel.recv out with
    | Maybe.Some v -> v
    | Maybe.None -> -1
r1 + r2
`, "1001\n"],
  // The end of main stops the timers an hour away without waiting for them.
  [`def leave :: unit -> i64
fn leave _ =
    let _after = Time.after Time.hour()
    let _ticks = Time.tick Time.hour()
    let _timer = Timer.create Time.hour()
    let _func = Time.after_func Time.hour() (Owned.function (\\() -> ()))
    tzroutine {
        let _inner = Time.after Time.hour()
    }
    7

leave ()
`, "7\n"],
  // TZ17: heterogeneous concurrent jobs waited once, and an unawaited job dropped without blocking.
  [`let name_job = Job.spawn (Owned.function (\\() -> "alice"))
let count_job = Job.spawn (Owned.function (\\() -> 1 + 2))
let _dropped = Job.spawn (Owned.function (\\() -> "unused"))
$"{Job.wait name_job}:{Job.wait count_job}"
`, "alice:3\n"],
];

let runs = 0;
try {
  for (const [source, expected] of programs) {
    const directory = project(source);
    for (const optimization of ["-O0", "-O3"]) {
      for (const procs of ["1", "4"]) {
        const run = cli(["run", directory, optimization], true, { TSUZURI_MAXPROCS: procs });
        assert.equal(lines(run.stdout), expected, `${source}\n${optimization} P${procs}`);
        runs++;
      }
    }
  }

  // With trap information, the start functions of tzroutine { } and Routine.go keep the ABI that
  // the runtime calls them with.
  const informed = project(`let counter = Arc.new (Atomic.create 0i64)
let mine = Arc.share (ref counter)
tzroutine {
    let _n = Atomic.fetch_add (Arc.get (ref mine)) 1i64
}
let other = Arc.share (ref counter)
Routine.go (Owned.function (\\() -> {
    let _n = Atomic.fetch_add (Arc.get (ref other)) 1i64;
    ()
}))
while Atomic.load (Arc.get (ref counter)) < 2i64 do
    Routine.yield ()
Atomic.load (Arc.get (ref counter))
`);
  for (const optimization of ["-O0", "-O3"]) {
    const run = cli(["run", informed, "--trap-info", optimization]);
    assert.equal(lines(run.stdout), "2\n", `--trap-info ${optimization}`);
    runs++;
  }
  // TZ05: the runtime calls an after_func's function, or drops it, as `void (*)(void *)` too.
  const delayed = project(`let done: Channel<i64> = Channel.make 1
let signal = Channel.share done
let _fired = Time.after_func Time.millisecond() (Owned.function (\\() -> Channel.send signal 1))
let _dropped = Time.after_func Time.hour() (Owned.function (\\() -> ()))
match Channel.recv done with
| Maybe.Some value -> value
| Maybe.None -> 0
`);
  for (const optimization of ["-O0", "-O3"]) {
    const run = cli(["run", delayed, "--trap-info", optimization]);
    assert.equal(lines(run.stdout), "1\n", `after_func --trap-info ${optimization}`);
    runs++;
  }

  // A trap in a tzroutine ends the process with the trap's report.
  const trapping = project("tzroutine {\n    assert (1 == 2)\n}\n42\n");
  for (const optimization of ["-O0", "-O3"]) {
    const run = cli(["run", trapping, optimization], false);
    assert.notEqual(run.status, 0);
    assert.match(run.stderr, /trap: assertion failed/);
    assert.doesNotMatch(run.stdout, /42/);
    runs++;
  }

  // A frame larger than the 128 KiB guard is probed, so the overflow is reported (POSIX). Twenty
  // arrays of 8 KiB make a frame of about 330 KiB at -O3 too; three of 64 KiB took AArch64's
  // instruction selection over a minute at -O3 (DAG combining of the aggregate stores), more than
  // a CI runner gives a command.
  if (process.platform !== "win32") {
    const arrays = Array.from({ length: 20 }, (_, j) => j);
    const frames = project(`def rec deep :: i64 -> i64
fn rec deep n =
${arrays.map((j) => `    let a${j}: [i64; 1024] = FixedArray.init (\\k -> k * ${j + 1} + n)\n`).join("")}\
    if n == 0 then ${arrays.map((j) => `a${j}[${j}]`).join(" + ")} else deep (n - 1) + ${arrays.map((j) => `a${j}[(n + ${j}) % 1024]`).join(" + ")}

let done = Arc.new (Atomic.create 0i64)
let mine = Arc.share (ref done)
tzroutine {
    let _r = Atomic.fetch_add (Arc.get (ref mine)) (deep 100)
}
0
`);
    for (const optimization of ["-O0", "-O3"]) {
      const run = cli(["run", frames, optimization], false);
      assert.notEqual(run.status, 0);
      assert.match(run.stderr, /^trap: stack overflow$/m, `${optimization}\n${run.stderr}`);
      runs++;
    }

    // GB04 (C): a deep frame reachable only through Seq.map inside a tzroutine keeps its stack probe.
    const seqFrames = project(`def rec deep :: i64 -> i64 -> i64 = \\depth seed ->
    if depth > 0 then 1 - deep (depth - 1) (seed + 1)
    else
        let a: [i64; 8000] = FixedArray.init (\\i -> i * seed)
        let b: [i64; 8000] = FixedArray.init (\\i -> a[7999 - i] + seed)
        let c: [i64; 8000] = FixedArray.init (\\i -> b[7999 - i] + seed)
        let d: [i64; 8000] = FixedArray.init (\\i -> c[7999 - i] + seed)
        let mut sum = 0
        for i in 0 ..< 8000 do sum = sum + (a[i] ^^^ d[7999 - i]) + (b[i] ^^^ c[7999 - i])
        sum

def main :: unit -> i32 = \\() ->
    tzroutine {
        let depths = [5i64]
        let ys = Array.to_seq (ref depths) |> Seq.map (\\n -> deep n 7) |> Seq.to_array
        do! IO.puts $"deep {ys.length}"
    }
    0
`);
    for (const optimization of ["-O0", "-O3"]) {
      const exe = join(temporary, `gb04-seq-frames${optimization}`);
      cli(["build", seqFrames, optimization, "-o", exe]);
      const run = execute(exe, [], false);
      assert.notEqual(run.status, 0);
      assert.match(run.stderr, /^trap: stack overflow$/m, `GB04 C ${optimization}\n${run.stderr}`);
      runs++;
    }
  }

  // GB04: Seq.map callbacks wait at main, fail tests when a spawned assert fails, and keep
  // preemption checks on --backend fast and in tsuzuri test.
  const gb04Main = project(`def start :: i64 -> i64 = \\n ->
    tzroutine {
        Time.sleep (20 * Time.millisecond())
        do! IO.puts $"job {n} done"
    }
    n

def main :: unit -> i32 = \\() ->
    let xs = [1i64, 2, 3]
    let ys = Array.to_seq (ref xs) |> Seq.map start |> Seq.to_array
    do! IO.puts $"started {ys.length}"
    0
`);
  for (const flags of [[], ["-O0"], ["-O3"], ["-O0", "--backend", "fast"]]) {
    const run = cli(["run", gb04Main, ...flags]);
    const out = lines(run.stdout).trimEnd().split("\n");
    assert.deepEqual(out.sort(), ["job 1 done", "job 2 done", "job 3 done", "started 3"], `GB04 main ${flags.join(" ")}\n${run.stdout}`);
    runs++;
  }
  const gb04Test = project(`def check :: i64 -> i64 = \\n ->
    tzroutine { assert (n != 2) }
    n

test "every item passes" =
    let xs = [1i64, 2, 3]
    let ys = Array.to_seq (ref xs) |> Seq.map check |> Seq.to_array
    assert (ys.length == 3)
`);
  const gb04TestRun = cli(["test", gb04Test], false);
  assert.notEqual(gb04TestRun.status, 0, gb04TestRun.stdout);
  assert.match(gb04TestRun.stdout, /^not ok 1/m, gb04TestRun.stdout);
  runs++;

  const gb04PreemptBody = `let state = Arc.new (Atomic.create 0i64)
    let mine = Arc.share (ref state)
    tzroutine {
        let xs = [1i64]
        let ys = Array.to_seq (ref xs) |> Seq.map (\\_ -> spin (Arc.get (ref mine))) |> Seq.to_array
        do! IO.puts $"ended {ys.length}"
    }
    tzroutine {
        while Atomic.load (Arc.get (ref state)) != 1 do Routine.yield ()
        Atomic.store (Arc.get (ref state)) 2
    }`;
  const gb04PreemptHeader = `def rec fib :: i64 -> i64 = \\n -> if n < 2 then n else (fib (n - 1) + fib (n - 2)) % 1000

def spin :: ref Atomic<i64> -> i64 = \\state ->
    Atomic.store state 1
    let mut turns = 0i64
    while Atomic.load state != 2 do turns = (turns + fib 12) % 1000
    turns
`;
  const gb04PreemptExe = join(temporary, `gb04-preempt-fast${process.platform === "win32" ? ".exe" : ""}`);
  cli(["build", project(`${gb04PreemptHeader}\ndef main :: unit -> i32 = \\() ->\n    ${gb04PreemptBody}\n    0\n`), "-O0", "--backend", "fast", "-o", gb04PreemptExe]);
  const gb04PreemptRun = execute(gb04PreemptExe, [], true, { TSUZURI_MAXPROCS: "1" });
  assert.equal(lines(gb04PreemptRun.stdout), "ended 1\n");
  runs++;
  const gb04PreemptTest = project(`${gb04PreemptHeader}\ntest "seq preempts" =\n    ${gb04PreemptBody}\n    ()\n`);
  for (const optimization of ["-O0", "-O3"]) {
    const run = cli(["test", gb04PreemptTest, optimization], true, { TSUZURI_MAXPROCS: "1" });
    assert.match(run.stdout, /^ok 1/m, `GB04 preempt test ${optimization}\n${run.stdout}`);
    runs++;
  }

  // GB07: small-element aggregate values (bool/ubyte/i16/i64 arrays) keep conservative leaf-slot
  // stack bounds across -O0, -O3, --backend fast, tsuzuri test, and Clang -fstack-usage.
  const gb07Last = (elemTy, len, exprs, fallback) => `def last :: i64 -> ${elemTy} = \\kind ->
    let page: [${elemTy}; ${len}] =
        match kind with
${exprs.map((e, i) => `        | ${i} -> FixedArray.init (\\_ -> ${e})`).join("\n")}
        | _ -> FixedArray.init (\\_ -> ${fallback})
    page[${len - 1}]

def main :: unit -> i32 = \\() ->
    let done: Channel<${elemTy}> = Channel.make 1
    let out = Channel.share (ref done)
    tzroutine { Channel.send (ref out) (last 2) }
    do! IO.puts (Maybe.or ${fallback} (Channel.recv (ref done)))
    0
`;
  const gb07Main = project(gb07Last("ubyte", 640, ["10uy", "11uy", "12uy", "13uy", "14uy", "15uy", "16uy"], "17uy"));
  for (const flags of [["-O0"], ["-O3"], ["-O0", "--backend", "fast"]]) {
    const run = cli(["run", gb07Main, ...flags]);
    assert.equal(lines(run.stdout), "12\n", `GB07 main ${flags.join(" ")}`);
    runs++;
  }
  const gb07Channel = project(`def main :: unit -> i32 = \\() ->
    let blocks: Channel<[ubyte; 8192]> = Channel.make 1
    let done: Channel<ubyte> = Channel.make 1
    let input = Channel.share (ref blocks)
    let out = Channel.share (ref done)
    tzroutine {
        match Channel.recv (ref input) with
        | Some block -> Channel.send (ref out) block[8191]
        | None -> ()
    }
    Channel.send (ref blocks) (FixedArray.init (\\i -> (i % 256) as ubyte))
    do! IO.puts (Maybe.or 0uy (Channel.recv (ref done)))
    0
`);
  assert.equal(lines(cli(["run", gb07Channel, "-O0"]).stdout), "255\n");
  runs++;
  const gb07Phases = project(`def blank :: unit -> [[bool; 48]; 48] = \\() -> FixedArray.init (\\_ -> FixedArray.init (\\_ -> false))

def step :: ref [[bool; 48]; 48] -> ref mut [[bool; 48]; 48] -> unit = \\source target ->
    for y in 0 ..< 48 do
        for x in 0 ..< 48 do
            target[y][x] = !source[y][x]

def alive :: ref [[bool; 48]; 48] -> i64 = \\board ->
    let mut count = 0
    for y in 0 ..< 48 do
        for x in 0 ..< 48 do
            if board[y][x] then count = count + 1
    count

def phase6 :: i64 -> i64 = \\rounds ->
    let mut now = blank ()
    let mut next = blank ()
    for _ in 0 ..< rounds do
        step (ref now) (ref mut next)
        let old = now
        now = next
        next = old
    alive (ref now)

${[5, 4, 3, 2, 1].map((n) => `def phase${n} :: i64 -> i64 = \\rounds ->
    let mut now = blank ()
    let mut next = blank ()
    for _ in 0 ..< rounds do
        step (ref now) (ref mut next)
        let old = now
        now = next
        next = old
    let below = phase${n + 1} rounds
    alive (ref now) + below`).join("\n\n")}

def main :: unit -> i32 = \\() ->
    let done: Channel<i64> = Channel.make 1
    let out = Channel.share (ref done)
    tzroutine { Channel.send (ref out) (phase1 3) }
    do! IO.puts (Maybe.or 0i64 (Channel.recv (ref done)))
    0
`);
  assert.equal(lines(cli(["run", gb07Phases, "-O3"]).stdout), "13824\n");
  runs++;
  const gb07Test = project(`def last :: i64 -> ubyte = \\kind ->
    let page: [ubyte; 640] =
        match kind with
        | 0 -> FixedArray.init (\\_ -> 10uy)
        | 1 -> FixedArray.init (\\_ -> 11uy)
        | 2 -> FixedArray.init (\\_ -> 12uy)
        | 3 -> FixedArray.init (\\_ -> 13uy)
        | 4 -> FixedArray.init (\\_ -> 14uy)
        | 5 -> FixedArray.init (\\_ -> 15uy)
        | 6 -> FixedArray.init (\\_ -> 16uy)
        | _ -> FixedArray.init (\\_ -> 17uy)
    page[639]

test "last byte" =
    let done: Channel<ubyte> = Channel.make 1
    let out = Channel.share (ref done)
    tzroutine { Channel.send (ref out) (last 2) }
    assert (Maybe.or 0uy (Channel.recv (ref done)) == 12uy)
`);
  assert.match(cli(["test", gb07Test]).stdout, /^ok 1/m);
  runs++;
  if (process.platform !== "win32") {
    const clang = process.env.TSUZURI_CLANG ?? "clang";
    for (const [label, source] of [
      ["bool", gb07Last("bool", 640, ["false", "true", "true", "false", "true", "false", "true"], "false")],
      ["ubyte", gb07Last("ubyte", 640, ["10uy", "11uy", "12uy", "13uy", "14uy", "15uy", "16uy"], "17uy")],
      ["i16", gb07Last("i16", 640, ["10i16", "11i16", "12i16", "13i16", "14i16", "15i16", "16i16"], "17i16")],
      ["i64", gb07Last("i64", 384, ["10i64", "11i64", "12i64", "13i64", "14i64", "15i64", "16i64"], "17i64")],
    ]) {
      const dir = project(source);
      const ll = join(temporary, `gb07-su-${label}.ll`);
      const obj = join(temporary, `gb07-su-${label}.o`);
      const su = join(temporary, `gb07-su-${label}.su`);
      cli(["build", dir, "-O0", "--emit", "llvm", "-o", ll]);
      const ir = readFileSync(ll, "utf8");
      const sized = ir.match(/call void @tsuzuri_tz_spawn_sized\(ptr (@tz\.tzroutine\.start\.[^,]+), ptr [^,]+, i64 (\d+)\)/);
      if (sized) {
        const startName = sized[1].slice(1);
        const requested = Number(sized[2]);
        execute(clang, ["-c", "-O0", "-Wno-override-module", "-fstack-usage", ll, "-o", obj]);
        const frames = new Map();
        for (const line of readFileSync(su, "utf8").trim().split("\n")) {
          const cols = line.split("\t");
          if (cols.length >= 2) {
            const sym = cols[0].slice(cols[0].lastIndexOf(":") + 1);
            frames.set(sym, Number(cols[1]));
          }
        }
        const actual = (frames.get(startName) ?? 0) + (frames.get("tz.fn.Main.last") ?? 0);
        assert.ok(actual > 0 && frames.has("tz.fn.Main.last"), `GB07 -fstack-usage ${label}: missing frames`);
        assert.ok(actual <= requested - 32768, `GB07 -fstack-usage ${label}: actual ${actual} > bound ${requested - 32768}`);
      } else {
        assert.match(ir, /call void @tsuzuri_tz_go\(/, `GB07 -fstack-usage ${label}: expected spawn call`);
      }
      runs++;
    }
  }

  // GB09: stack bounds account for LLVM inlining of large-frame callees (direct, @inline(never)
  // intermediate callers, and IO.map closures) across -O0 and -O3 while keeping @inline(never)
  // leaves sized.
  const gb09Digest = `def digest :: i64 -> i64 = \\seed ->
    let mut table: [i64; 8192] = FixedArray.init (\\i -> i * seed % 1009)
    let mut at = seed % 8192
    for _ in 0 ..< 3000 do
        table[at] = table[at] + 1
        at = (at * 7 + table[at]) % 8192
    table[at]
`;
  const gb09Main = project(`${gb09Digest}
def third :: i64 -> i64 = \\seed ->
    let key = digest (seed + 3)
    if key % 2 == 0 then digest (key / 2 + 1) else key

def second :: i64 -> i64 = \\seed ->
    let key = digest (seed + 2)
    if key % 2 == 0 then third (key / 2) + 2 else third (3 * key + 1) + 1

def first :: i64 -> i64 = \\seed ->
    let key = digest (seed + 1)
    if key % 2 == 0 then second (key / 2) + 2 else second (3 * key + 1) + 1

def main :: unit -> i32 = \\() ->
    let done: Channel<i64> = Channel.make 1
    let out = Channel.share (ref done)
    tzroutine { Channel.send (ref out) (first 1 + first 2) }
    do! IO.puts (Maybe.or 0 (Channel.recv (ref done)))
    0
`);
  for (const flags of [["-O0"], ["-O1"], ["-O2"], ["-O3"], ["-O0", "--backend", "fast"]]) {
    assert.equal(lines(cli(["run", gb09Main, ...flags]).stdout), "758\n", `GB09 main ${flags.join(" ")}`);
    runs++;
  }
  const gb09OuterInner = project(`${gb09Digest}
@inline(never)
def inner :: i64 -> i64 = \\seed -> digest (seed + 2)

@inline(never)
def outer :: i64 -> i64 = \\seed -> inner (digest (seed + 1)) + 1

def main :: unit -> i32 = \\() ->
    let done: Channel<i64> = Channel.make 1
    let out = Channel.share (ref done)
    tzroutine { Channel.send (ref out) (outer 1) }
    do! IO.puts (Maybe.or 0 (Channel.recv (ref done)))
    0
`);
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(lines(cli(["run", gb09OuterInner, optimization]).stdout), "399\n", `GB09 outer/inner ${optimization}`);
    runs++;
  }
  const gb09IoMap = project(`${gb09Digest}
@inline(never)
def inner :: i64 -> i64 = \\seed ->
    let! key = IO.map (\\z -> digest (seed + z)) (IO.pure 2)
    key + 1

@inline(never)
def outer :: i64 -> i64 = \\seed ->
    let! key = IO.map (\\z -> digest (seed + z)) (IO.pure 1)
    inner key + 1

def main :: unit -> i32 = \\() ->
    let done: Channel<i64> = Channel.make 1
    let out = Channel.share (ref done)
    tzroutine { Channel.send (ref out) (outer 1) }
    do! IO.puts (Maybe.or 0 (Channel.recv (ref done)))
    0
`);
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(lines(cli(["run", gb09IoMap, optimization]).stdout), "400\n", `GB09 IO.map ${optimization}`);
    runs++;
  }
  const gb09NoInline = project(`@inline(never)\n${gb09Digest}
def third :: i64 -> i64 = \\seed ->
    let key = digest (seed + 3)
    if key % 2 == 0 then digest (key / 2 + 1) else key

def second :: i64 -> i64 = \\seed ->
    let key = digest (seed + 2)
    if key % 2 == 0 then third (key / 2) + 2 else third (3 * key + 1) + 1

def first :: i64 -> i64 = \\seed ->
    let key = digest (seed + 1)
    if key % 2 == 0 then second (key / 2) + 2 else second (3 * key + 1) + 1

def main :: unit -> i32 = \\() ->
    let done: Channel<i64> = Channel.make 1
    let out = Channel.share (ref done)
    tzroutine { Channel.send (ref out) (first 1 + first 2) }
    do! IO.puts (Maybe.or 0 (Channel.recv (ref done)))
    0
`);
  const gb09NoInlineLl = join(temporary, "gb09-noinline.ll");
  cli(["build", gb09NoInline, "-O0", "--emit", "llvm", "-o", gb09NoInlineLl]);
  assert.match(readFileSync(gb09NoInlineLl, "utf8"), /call void @tsuzuri_tz_spawn_sized\(/);
  runs++;

  // TZ06: a tzroutine may switch away inside Mutex.with_lock: the lock is the G's (TZ02 trapped).
  const locked = project(`let lock = Mutex.create 0i64
tzroutine { () }
Mutex.with_lock (ref lock) (\\value -> {
    Routine.yield ();
    deref value
})
`);
  for (const optimization of ["-O0", "-O3"]) {
    const run = cli(["run", locked, optimization]);
    assert.equal(lines(run.stdout), "0\n");
    runs++;
  }

  // TZ06: the messages of the sync types' traps, and the deadlock of two locks taken in opposite
  // orders (the detector names the waits).
  const failing = [
    [`let group = WaitGroup.create ()\nWaitGroup.done (ref group)\n0\n`, /negative WaitGroup counter/],
    [`let _once = Once.create ()\nlet lock = Mutex.create 1i64\nlet borrowed = ref lock\nMutex.with_lock borrowed (\\_outer -> Mutex.with_lock borrowed (\\inner -> deref inner))\n`,
      /Mutex.with_lock cannot be nested/],
    [`let lock = RwMutex.create 1i64\nlet borrowed = ref lock\nRwMutex.with_read borrowed (\\_outer -> RwMutex.with_write borrowed (\\inner -> deref inner))\n`,
      /RwMutex cannot be locked again by the tzroutine that holds it/],
    [`let slots = Semaphore.create 1\nSemaphore.release (ref slots) 1\n0\n`, /Semaphore released more than it acquired/],
    [`let slots = Semaphore.create 1\nSemaphore.acquire (ref slots) 2\n0\n`, /Semaphore weight is negative or larger than its capacity/],
    [`let first = Arc.new (Mutex.create 0i64)
let second = Arc.new (Mutex.create 0i64)
let ready: Channel<unit> = Channel.make 0
let a1 = Arc.share (ref first)
let b1 = Arc.share (ref second)
let signal = Channel.share ready
tzroutine {
    let told = ref signal
    let inner = Arc.get (ref b1)
    let _sum = Mutex.with_lock (Arc.get (ref a1)) (\\_x -> {
        Channel.send told ();
        Mutex.with_lock inner (\\y -> deref y)
    })
}
let waiting = ref ready
let inner = Arc.get (ref first)
Mutex.with_lock (Arc.get (ref second)) (\\_y -> {
    let _ready = Channel.recv waiting;
    Mutex.with_lock inner (\\x -> deref x)
})
`, /all tzroutines are asleep - deadlock! .*Mutex lock/],
    [`let never: Channel<i64> = Channel.make 0\nlet job = Job.spawn (Owned.function (\\() -> Maybe.or 0i64 (Channel.recv never)))\nJob.wait job\n`,
      /all tzroutines are asleep - deadlock!/],
  ];
  for (const [source, message] of failing) {
    const directory = project(source);
    const run = cli(["run", directory, "-O0"], false);
    assert.notEqual(run.status, 0, source);
    assert.match(run.stderr, message, `${source}\n${run.stderr}`);
    runs++;
  }

  // A test waits for the tzroutines it spawned.
  const tested = project(`def bump :: unit -> i64 = \\() ->
    let shared = Arc.new (Atomic.create 0i64)
    let mine = Arc.share (ref shared)
    tzroutine {
        let _old = Atomic.fetch_add (Arc.get (ref mine)) 1i64
    }
    while Atomic.load (Arc.get (ref shared)) < 1i64 do
        Routine.yield ()
    Atomic.load (Arc.get (ref shared))

test "a tzroutine counts" =
    assert (bump () == 1i64)

bump ()
`);
  for (const optimization of ["-O0", "-O3"]) {
    const test = cli(["test", tested, optimization]);
    assert.match(test.stdout, /1 passed; 0 failed/);
    runs++;
  }

  // TZ08: a tzroutine in a blocking call (an extern function, a file read) lets the others run, with
  // one P too, and a callback or an export that the host calls inside the call waits on its thread. The host and
  // File are POSIX here (os.c is POSIX only).
  if (process.platform !== "win32") {
    const blocking = join(temporary, "blocking");
    mkdirSync(blocking);
    writeFileSync(join(blocking, "Main.tz"), readFileSync(join(root, "tests/fixtures/blocking/Main.tz"), "utf8"));
    const host = join(temporary, "blocking-host.o");
    execute(process.env.TSUZURI_CLANG ?? "clang", ["-c", "-O2", join(root, "tests/fixtures/blocking/host.c"), "-o", host]);
    const files = join(temporary, "blocking-files");
    mkdirSync(files);
    let bytes = 0;
    for (let i = 0; i < 8; i++) {
      const text = "x".repeat(1000 * (i + 1) + i);
      bytes += text.length;
      writeFileSync(join(files, `file${i}.txt`), text);
    }
    // 2 * (1 + ... + 8) from the callbacks, and the same through the export
    const expected = `rounds=1000 slept\ncallbacks=72\nexports=72\nfiles=${bytes}\nring=ok\n`;
    for (const optimization of ["-O0", "-O3"]) {
      const executable = join(temporary, `blocking${optimization}`);
      cli(["build", blocking, optimization, "--link", host, "-o", executable]);
      for (const procs of ["1", "4"]) {
        const run = spawnSync(executable, [], { cwd: files, encoding: "utf8", timeout: 120_000, env: { ...process.env, TSUZURI_MAXPROCS: procs } });
        assert.equal(run.status, 0, `blocking ${optimization} P${procs}\n${run.stdout}\n${run.stderr}`);
        assert.equal(lines(run.stdout), expected, `blocking ${optimization} P${procs}`);
        runs++;
      }
    }

    // W12: static callbacks on native stay valid after the registering extern returns, become
    // boundaries on unattached host threads, do not block deadlock detection once outside, and trap
    // if invoked after `main` returns.
    const cbLife = join(temporary, "callback-lifetime");
    mkdirSync(cbLife);
    writeFileSync(join(cbLife, "Main.tz"), readFileSync(join(root, "tests/fixtures/callback_lifetime/Main.tz"), "utf8"));
    const cbHost = join(temporary, "callback-lifetime-host.o");
    execute(process.env.TSUZURI_CLANG ?? "clang", ["-c", "-O2", "-pthread", join(root, "tests/fixtures/callback_lifetime/host.c"), "-o", cbHost]);
    for (const optimization of ["-O0", "-O3"]) {
      const exe = join(temporary, `cb-life${optimization}`);
      cli(["build", cbLife, optimization, "--link", cbHost, "-l", "pthread", "-o", exe]);
      for (const procs of ["1", "4"]) {
        const normal = spawnSync(exe, ["normal"], { encoding: "utf8", timeout: 60_000, env: { ...process.env, TSUZURI_MAXPROCS: procs } });
        assert.equal(normal.status, 42, `callback_lifetime normal ${optimization} P${procs}\n${normal.stderr}`);
        runs++;
      }
      const dead = spawnSync(exe, ["deadlock"], { encoding: "utf8", timeout: 30_000 });
      assert.notEqual(dead.status, 0);
      assert.match(dead.stderr, /all tzroutines are asleep - deadlock!/);
      const after = spawnSync(exe, ["after_main"], { encoding: "utf8", timeout: 30_000 });
      assert.notEqual(after.status, 0);
      assert.match(after.stderr, /a callback was called after main returned/);
      runs += 2;
    }

    // GB37: a host thread that wakes a parked wait through a shared anchor (alive, or after
    // release when it extracted a wake-capable value) is not falsely reported as deadlocked, while
    // true deadlocks still trap.
    const hostWake = join(temporary, "host-wake");
    mkdirSync(hostWake);
    writeFileSync(join(hostWake, "Main.tz"), readFileSync(join(root, "tests/fixtures/host_wake/Main.tz"), "utf8"));
    const hwHost = join(temporary, "host-wake-host.o");
    execute(process.env.TSUZURI_CLANG ?? "clang", ["-c", "-O2", "-pthread", join(root, "tests/fixtures/host_wake/host.c"), "-o", hwHost]);
    for (const optimization of ["-O0", "-O3"]) {
      const exe = join(temporary, `host-wake${optimization}`);
      cli(["build", hostWake, optimization, "--link", hwHost, "-l", "pthread", "-o", exe]);
      for (const procs of ["1", "4"]) {
        for (const mode of ["fetch", "fetch_after_release", "waitgroup", "select", "datachannel", "semaphore", "cond", "tzroutine_recv"]) {
          const run = spawnSync(exe, [mode], { encoding: "utf8", timeout: 30_000, env: { ...process.env, TSUZURI_MAXPROCS: procs } });
          assert.equal(run.status, 42, `host_wake ${mode} ${optimization} P${procs}\n${run.stderr}`);
          assert.equal(run.stderr, "", `host_wake ${mode} ${optimization} P${procs}`);
          runs++;
        }
      }
      for (const mode of ["deadlock_plain", "deadlock_after_release"]) {
        const dead = spawnSync(exe, [mode], { encoding: "utf8", timeout: 30_000 });
        assert.notEqual(dead.status, 0, `host_wake ${mode} ${optimization}`);
        assert.match(dead.stderr, /all tzroutines are asleep - deadlock!/, `host_wake ${mode} ${optimization}`);
        runs++;
      }
    }
  }

  // TZ05 / W11: Time.msleep in a tzroutine waits without its thread (the hook of os.c): a watcher
  // sees the sleeper asleep, which needs the thread while it sleeps (with one P too). The sleeper
  // starts when the watcher runs, and the watcher yields until it has woken. Time.after's value is
  // on Time.mono's clock, and not early.
  {
    const sleeping = project(`def run :: unit -> string
fn run _ =
    let state = Arc.new (Atomic.create 0i64)
    let ready: Channel<unit> = Channel.make 0
    let reports: Channel<string> = Channel.make 1
    let sleeper_state = Arc.share (ref state)
    let start = Channel.share ready
    tzroutine {
        let _go = Channel.recv start
        Atomic.store (Arc.get (ref sleeper_state)) 1
        let! _slept = Time.msleep 100
        Atomic.store (Arc.get (ref sleeper_state)) 2
    }
    let watcher_state = Arc.share (ref state)
    let go = Channel.share ready
    let report = Channel.share reports
    tzroutine {
        Channel.send go ()
        let mut seen = false
        let mut current = Atomic.load (Arc.get (ref watcher_state))
        while current != 2 do
            if current == 1 then seen = true
            Routine.yield ()
            current = Atomic.load (Arc.get (ref watcher_state))
        Channel.send report (if seen then "worker ran" else "blocked")
    }
    match Channel.recv reports with
    | Maybe.Some who -> who
    | Maybe.None -> "none"

run ()
`);
    const valued = project(`def run :: unit -> string
fn run _ =
    let! before = Time.mono ()
    let deadline = Time.after (10 * Time.millisecond())
    let sent = match Channel.recv deadline with
        | Maybe.Some time -> time
        | Maybe.None -> 0
    let! after = Time.mono ()
    match (before, after) with
    | (Result.Ok first, Result.Ok last) -> if first + 10 * Time.millisecond() <= sent && sent <= last then "in order" else $"{first} {sent} {last}"
    | _ -> "no clock"

run ()
`);
    for (const optimization of ["-O0", "-O3"]) {
      for (const procs of ["1", "4"]) {
        const run = cli(["run", sleeping, optimization], true, { TSUZURI_MAXPROCS: procs });
        assert.equal(lines(run.stdout), "worker ran\n", `Time.msleep ${optimization} P${procs}`);
        runs++;
      }
      const run = cli(["run", valued, optimization]);
      assert.equal(lines(run.stdout), "in order\n", `Time.after's value ${optimization}`);
      runs++;
    }
  }

  // A timer is the scheduler's: WebAssembly waits for JSPI (TZ09), and --trap-mode return refuses it
  // as it refuses a tzroutine. Time.sleep alone is Time.msleep's wait there, an OS API.
  const timed = project("export def f :: i64 -> i64\nfn f n =\n    let _deadline = Time.after Time.second()\n    n\n");
  const timedWasm = cli(["build", timed, "--target", "wasm32", "-o", join(temporary, "timed.wasm"), "--json"], false);
  assert.match(timedWasm.stderr, /"code":"E2000"/);
  assert.match(timedWasm.stderr, /tzroutine on WebAssembly needs --wasm-feature jspi/);
  const timedReturn = cli(["build", timed, "--emit", "shared", "--trap-mode", "return", "-o", join(temporary, "timed.so"), "--json"], false);
  assert.match(timedReturn.stderr, /"code":"E2000"/);
  const slept = project("export def f :: i64 -> i64\nfn f n =\n    Time.sleep Time.millisecond()\n    n\n");
  const sleptWasm = cli(["build", slept, "--target", "wasm32", "-o", join(temporary, "slept.wasm"), "--json"], false);
  assert.match(sleptWasm.stderr, /operating-system APIs|--wasm-host/);
  runs += 3;

  // TZ07: a Context is the scheduler's too (its deadline is a timer).
  const contexted = project("export def f :: i64 -> i64\nfn f n =\n    let root = Context.background ()\n    if Context.is_done root then 0 else n\n");
  const contextWasm = cli(["build", contexted, "--target", "wasm32", "-o", join(temporary, "context.wasm"), "--json"], false);
  assert.match(contextWasm.stderr, /"code":"E2000"/);
  const contextReturn = cli(["build", contexted, "--emit", "shared", "--trap-mode", "return", "-o", join(temporary, "context.so"), "--json"], false);
  assert.match(contextReturn.stderr, /"code":"E2000"/);
  runs += 2;

  // TZ12: inside Domain.run, Parallel runs every chunk on the calling thread in index order: the sum
  // is the same, and a trap in a chunk is the domain's Result.Error.
  const domained = project(`tzroutine { () }
let sum = match Domain.run (\\() -> Parallel.sum (ref (Parallel.init 10000 (\\index -> index)))) with
    | Result.Ok total -> total
    | Result.Error _ -> -1
let trapped = match Domain.run (\\() -> (Parallel.init 8192 (\\index -> { assert (index != 4096); index })).length) with
    | Result.Ok _ -> "no trap"
    | Result.Error _ -> "trapped"
$"{sum} {trapped}"
`);
  for (const optimization of ["-O0", "-O3"]) {
    for (const procs of ["1", "4"]) {
      const run = cli(["run", domained, optimization], true, { TSUZURI_MAXPROCS: procs });
      assert.equal(lines(run.stdout), "49995000 trapped\n", `Parallel in Domain.run ${optimization} P${procs}`);
      runs++;
    }
  }

  // TZ10: preemption (tests/fixtures/preemption). With one P, a tzroutine that computes without
  // waiting yields when sysmon asks: `busy` calls fib in a loop (the checks of Phase 1) and `tight`
  // runs a loop without calls (the signal of Phase 2; `inlined` is a tzroutine whose whole body is
  // that loop, which -O3 inlines into the tzroutine's entry, `scope_spin` a Routine.scope child
  // that spins until its sibling sets a flag, inlined into the scope's chunk, and `dyn_spin`,
  // `drop_spin` and `closure_spin` the same spin in a `dyn` method, the `Drop.drop` of a `dyn` value
  // and that of a capture of an `Owned.Function`, which -O3 inlines into the `dyn` slot and the drops
  // of the `dyn` value and of the environment), while another tzroutine receives 50 ticks of a
  // 10 ms Ticker; neither could finish if the computing one kept the P. `values` runs fib, an array
  // sum and a chain of steps on three tzroutines that are preempted in turn, and prints the same
  // computations without tzroutines. Only the counts and the values are checked, never a time.
  {
    const fib = (n) => (n < 2 ? n : fib(n - 1) + fib(n - 2));
    const step = (x) => (x * 31 + 7) % 1000003;
    let fibs = 0, sums = 0n, chains = 0;
    for (let round = 1; round <= 3; round++) {
      fibs += fib(25 + round);
      let chunk = 0;
      for (let i = 0; i < 1000000 * round; i++) {
        chunk += step(i) * step(i);
        if (chunk > 2 ** 52) { sums += BigInt(chunk); chunk = 0; }
      }
      sums += BigInt(chunk);
      let x = 1;
      for (let i = 0; i < 3000000 * round; i++) x = step(x);
      chains += x;
    }
    const expected = {
      values: `values: ${fibs} ${sums} ${chains} plain: ${fibs} ${sums} ${chains}\n`,
      busy: "busy: ticks=50 calls>0\n",
      tight: "tight: ticks=50\n",
      inlined: "inlined: ticks=50\n",
      scope_spin: "scope_spin: 3\n",
      dyn_spin: "dyn_spin: 1\n",
      drop_spin: "drop_spin: 1\n",
      closure_spin: "closure_spin: 1\n",
      after_call: "after_call: ok\n",
      copying: "copying: ticks=50\n",
      filling: "filling: ticks=50\n",
      comparing: "comparing: ticks=50\n",
    };
    // Every signal frame of Linux aarch64 with SME has a ZA record, which the runtime does not save.
    let sme = false;
    if (process.platform === "linux" && process.arch === "arm64") {
      try {
        sme = /^Features\s*:.*\bsme\b/m.test(readFileSync("/proc/cpuinfo", "utf8"));
      } catch {
        // without /proc, as if it had none
      }
    }
    const phaseOneOnly = process.platform === "win32" || sme;
    const fixture = join(temporary, "preemption");
    mkdirSync(fixture);
    for (const file of ["Main.tz", "Spin.tt"])
      writeFileSync(join(fixture, file), readFileSync(join(root, "tests/fixtures/preemption", file), "utf8"));
    for (const optimization of ["-O0", "-O3"]) {
      const executable = join(temporary, `preemption${optimization}${process.platform === "win32" ? ".exe" : ""}`);
      cli(["build", fixture, optimization, "-o", executable]);
      for (const name of Object.keys(expected)) {
        // Windows and Linux aarch64 with SME have the checks of Phase 1 only: a loop without calls
        // keeps its P there.
        if (["tight", "inlined", "scope_spin", "dyn_spin", "drop_spin", "closure_spin", "after_call", "comparing"].includes(name) && phaseOneOnly) continue;
        for (const procs of ["1", "4"]) {
          const run = spawnSync(executable, [name], { cwd: fixture, encoding: "utf8", timeout: 120_000, env: { ...process.env, TSUZURI_MAXPROCS: procs } });
          assert.equal(run.status, 0, `preemption ${name} ${optimization} P${procs}: ${run.signal ?? ""}\n${run.stdout}\n${run.stderr}`);
          assert.equal(lines(run.stdout), expected[name], `preemption ${name} ${optimization} P${procs}`);
          runs++;
        }
      }
    }
  }

  // TZ11: Routine.scope spawns a tzroutine for each child: E2000 on WebAssembly too.
  const scoped = project("export def f :: i64 -> i64\nfn f n =\n    let values = [n, n]\n    let doubled = Routine.scope (ref values) 2 (\\shared index -> shared[index] * 2)\n    doubled[0]\n");
  const scopedWasm = cli(["build", scoped, "--target", "wasm32", "-o", join(temporary, "scoped.wasm"), "--json"], false);
  assert.match(scopedWasm.stderr, /"code":"E2000"/);
  runs++;

  // M08: on macOS, `main` runs on the process main thread (`pthread_main_np() == 1`), whereas
  // `Routine.with_locked_thread` inside a spawned tzroutine pins to a worker M (`pthread_main_np() == 0`).
  if (process.platform === "darwin") {
    const mainThread = project(`@trusted
extern "pthread_main_np" def pthread_main_np :: unit -> i32

def main :: unit -> i32 = \\() ->
    do! IO.puts $"main: pthread_main_np={pthread_main_np ()}"
    let in_main_locked = Routine.with_locked_thread (\\() -> pthread_main_np ())
    do! IO.puts $"main inside Routine.with_locked_thread: pthread_main_np={in_main_locked}"
    let done: Channel<i32> = Channel.make 1
    let out = Channel.share done
    tzroutine {
        let plain = pthread_main_np ()
        let locked = Routine.with_locked_thread (\\() -> pthread_main_np ())
        do! IO.puts $"tzroutine: pthread_main_np={plain} with_locked_thread={locked}"
        Channel.send out locked
    }
    match Channel.recv done with
    | Maybe.Some v -> v
    | Maybe.None -> 9i32
`);
    const expectedMainThread = [
      "main: pthread_main_np=1",
      "main inside Routine.with_locked_thread: pthread_main_np=1",
      "tzroutine: pthread_main_np=0 with_locked_thread=0",
      "",
    ].join("\n");
    for (const optimization of ["-O0", "-O3"]) {
      for (const procs of ["1", "4"]) {
        const res = cli(["run", mainThread, optimization], true, { TSUZURI_MAXPROCS: procs });
        assert.equal(lines(res.stdout), expectedMainThread, `main_thread ${optimization} P${procs}`);
        runs++;
      }
    }
  }

  // WebAssembly waits for JSPI (TZ09); the error is E2000 before any build.
  const exported = project("export def f :: i64 -> i64\nfn f n =\n    tzroutine { () }\n    n\n");
  const wasm = cli(["build", exported, "--target", "wasm32", "-o", join(temporary, "out.wasm"), "--json"], false);
  assert.match(wasm.stderr, /"code":"E2000"/);
  assert.match(wasm.stderr, /tzroutine on WebAssembly needs --wasm-feature jspi/);
  runs++;

  // PM13: 10,000 concurrent bounded tzroutines run on Class 0 small stacks, while recursive,
  // indirect-call, and 256 KiB-frame `extern "c"` tzroutines automatically fall back to 1 MiB.
  {
    const tenThousand = project(`let gate: Channel<unit> = Channel.make 0
let ready = Arc.new (Atomic.create 0i64)
let done = Arc.new (Atomic.create 0i64)
for _i in 0 ..< 10000 do
    let g = Channel.share gate
    let r = Arc.share (ref ready)
    let d = Arc.share (ref done)
    tzroutine {
        let _n = Atomic.fetch_add (Arc.get (ref r)) 1i64
        let _w = Channel.recv g
        let _m = Atomic.fetch_add (Arc.get (ref d)) 1i64
    }
while Atomic.load (Arc.get (ref ready)) < 10000i64 do
    Routine.yield ()
Channel.close gate
while Atomic.load (Arc.get (ref done)) < 10000i64 do
    Routine.yield ()
$"c10k={Atomic.load (Arc.get (ref done))}"
`);
    for (const optimization of ["-O0", "-O3"]) {
      const res = cli(["run", tenThousand, optimization], true, { TSUZURI_MAXPROCS: "4" });
      assert.equal(lines(res.stdout), "c10k=10000\n", `PM13 C10K ${optimization}`);
      runs++;
    }

    const fallbackDir = join(temporary, "pm13-fallback");
    mkdirSync(fallbackDir);
    const cSource = join(temporary, "pm13-extern.c");
    const cObj = join(temporary, process.platform === "win32" ? "pm13-extern.obj" : "pm13-extern.o");
    writeFileSync(cSource, `#include <stddef.h>
#include <stdint.h>
#if defined(__clang__)
__attribute__((optnone))
#endif
int64_t pm13_big_c_frame(int64_t seed) {
    volatile unsigned char buf[256 * 1024];
    size_t skew = (size_t)(seed & 63);
    for (size_t page = 0; page < sizeof buf; page += 4096) {
        buf[(page + skew) % sizeof buf] = (unsigned char)((page >> 12) + 1);
    }
    buf[0] = (unsigned char)(seed & 0xff);
    buf[sizeof buf / 2] = 29;
    buf[sizeof buf - 1] = 43;
    return (int64_t)buf[0] + (int64_t)buf[sizeof buf / 2] + (int64_t)buf[sizeof buf - 1];
}
`);
    const clangCmd = process.env.TSUZURI_CLANG ?? "clang";
    const cTarget = process.platform === "win32"
      ? [`--target=${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`]
      : ["-fPIC"];
    execute(clangCmd, ["-c", "-O0", ...cTarget, cSource, "-o", cObj]);

    writeFileSync(join(fallbackDir, "Main.tz"), `extern "pm13_big_c_frame" def pm13_big_c_frame :: i64 -> i64

def rec deep_sum :: i64 -> i64
fn rec deep_sum n =
    let pad: [i64; 64] = FixedArray.init (\\k -> k + n)
    if n <= 0 then pad[0] else pad[(n % 64)] + deep_sum (n - 1)

def run_indirect :: own Owned.Function<unit, i64> -> ref Channel<i64> -> unit
fn run_indirect work out =
    let ch = Channel.share out
    tzroutine {
        Channel.send ch (Owned.call (ref work) ())
    }

let out: Channel<i64> = Channel.make 4
let c_small = Channel.share (ref out)
tzroutine {
    Channel.send c_small 10i64
}
let c_ext = Channel.share (ref out)
tzroutine {
    Channel.send c_ext (pm13_big_c_frame 5i64)
}
let c_rec = Channel.share (ref out)
tzroutine {
    let v = deep_sum 400
    Channel.send c_rec (if v > 0 then 20i64 else 0i64)
}
run_indirect (Owned.function (\\() -> pm13_big_c_frame 6i64)) (ref out)

let mut sum = 0i64
for _ in 0 ..< 4 do
    match Channel.recv out with
    | Maybe.Some v -> sum = sum + v
    | Maybe.None -> ()
$"fallback={sum}"
`);
    for (const optimization of ["-O0", "-O3"]) {
      const exe = join(temporary, `pm13-fallback${optimization}${process.platform === "win32" ? ".exe" : ""}`);
      cli(["build", fallbackDir, optimization, "--link", cObj, "-o", exe]);
      const res = execute(exe, [], true, { TSUZURI_MAXPROCS: "4" });
      // 10 + (5+29+43=77) + 20 + (6+29+43=78) = 185
      assert.equal(lines(res.stdout), "fallback=185\n", `PM13 fallback ${optimization}`);
      runs++;
    }

    // PM25 Phase 2 (D5): a tzroutine formatting `{x:.6f}` via `@tsuzuri_soft_format_fixed_small`
    // stays within PM13 Class 0 (<= 48 KiB) and runs cleanly at -O0 and -O3 on all hosts.
    const fixedSmallDir = project(`let out: Channel<string> = Channel.make 1
let sender = Channel.share (ref out)
tzroutine {
    let a = 1.23456789
    let b = -0.0
    let c = 0.125
    let d = 0.375
    let big = 1e100
    let big_text = $"{big:.0f}"
    Channel.send sender $"{a:.6f}|{b:.6f}|{c:.2f}|{d:.2f}|{big_text.length}"
}
match Channel.recv out with
| Maybe.Some text -> text
| Maybe.None -> "missing"
`);
    const expectedFixedSmall = "1.234568|-0.000000|0.12|0.38|101\n";
    for (const optimization of ["-O0", "-O3"]) {
      const exe = join(temporary, `pm25-fixed-class0${optimization}${process.platform === "win32" ? ".exe" : ""}`);
      cli(["build", fixedSmallDir, optimization, "-o", exe]);
      const built = execute(exe, [], true, { TSUZURI_MAXPROCS: "4" });
      assert.equal(lines(built.stdout), expectedFixedSmall, `PM25 Class 0 build ${optimization}`);
      const ran = cli(["run", fixedSmallDir, optimization], true, { TSUZURI_MAXPROCS: "4" });
      assert.equal(lines(ran.stdout), expectedFixedSmall, `PM25 Class 0 run ${optimization}`);
      runs += 2;
    }
  }

  console.log(`tzroutine: ${runs} runs passed`);
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
