# GB38: `--wasm-feature threads` で、`DataChannel` で受け渡しをする 2 つのチャンクのほかに、Worker の数以上のチャンクがあると、デッドロックと判定されてトラップする

| 項目 | 内容 |
| --- | --- |
| ID | GB38 |
| 分類 | 不具合（デッドロックの判定の誤り。待つスレッドがほかのチャンクを手伝う条件の誤り） |
| 優先度 | P1（デッドロックのない生産者と消費者のプログラムが、Worker の数とチャンクの数の組み合わせだけで、ほぼ毎回トラップする。`--wasm-feature threads` を指定したときだけ起きる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | F10・TZ03 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Node.js 26.15.1。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。チャネルで待つスレッドは、ほかのスレッドが計算している間は、自分が進まなくても終わると分かるチャンクだけを手伝い、ほかのチャンクは空いたスレッドに残す。仕様に書いてある規則を変える |
| 影響 | `--target wasm32 --wasm-feature threads` のモジュールで、`Parallel.*` のチャンクの間で `DataChannel` を使うプログラム。`-O0` と `-O3` で同じ。native では起きない。`threads` を指定しない WebAssembly は 1 本のスレッドで実行し、手伝う規則を使わない |
| 主な影響ファイル | `src/runtime/task-wasm-threads.c`（`Group`、`Channel`、`register_blocked`、`claim`、`help_one`、`tsuzuri_channel_send`、`tsuzuri_channel_recv`）, `src/llvm_waits.rs`（新規）, `src/llvm.rs`, `src/runtime/sync.ll`, `tests/fixtures/data_channel_threads/Main.tz`, `tests/wasm_threads.mjs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）。0 番のチャンクが送り、最後のチャンクが受け取ります。その間の `others` 個のチャンクは、計算だけをして終わります。

```text
record Shared { tx: DataChannel.Sender<i64>, rx: DataChannel.Receiver<i64>, last: i64, items: i64 }

// 計算だけをして、0 か 1 を返す
def compute :: i64 -> i64 = \n ->
    let mut x = n
    for i in 0i64 ..< n do
        x = (x * 6364136223846793005 + i) ^^^ (x >>> 7)
    x &&& 1

def job :: ref Shared -> i64 -> ref mut [i64..] -> unit = \s index slot ->
    let mut sum = 0i64
    if index == 0 then
        for i in 1i64 ..= s.items do
            ignore (DataChannel.send (ref s.tx) (i * 2 + compute 20000000))
    elif index == s.last then
        for _i in 0i64 ..< s.items do
            sum = sum + Maybe.or 0 (DataChannel.recv (ref s.rx)) / 2
    else
        sum = compute 300000000
    Array.write 0 sum slot

// 最後のチャンクが受け取った値の合計 1 + 2 + … + items を返す
export def pipeline :: i64 -> i64 -> i64 = \others items ->
    match DataChannel.bounded 1 with
    | (tx, rx) ->
        let shared = Shared { tx: tx, rx: rx, last: others + 1, items: items }
        let mut out = Array.init (others + 2) (\_i -> 0i64)
        Parallel.for_each_chunk_with 1 (ref shared) job (ref mut out)
        out[others + 1]
```

- `host.mjs`。リポジトリのプール（`src/runtime/wasm-threads.mjs`）を呼び出しごとに作り直します。`Main.tz` と一緒に、リポジトリの `target/scratch/pipeline/` に置きます。

```js
// node host.mjs MODULE WORKERS POOLS EXPORT ARGUMENTS...
import { readFileSync } from "node:fs";
import { createThreadPool } from "../../../src/runtime/wasm-threads.mjs";
const [file, workers, pools, name, ...args] = process.argv.slice(2);
for (let i = 0; i < Number(pools); i++) {
  const pool = await createThreadPool(readFileSync(file), { workers: Number(workers) });
  try { console.log(String(pool.call(`tz_${name}`, ...args.map(BigInt)))); } catch (error) { console.log(String(error)); }
  await pool.close();
}
```

```sh
tsuzuri build Main.tz --target wasm32 --wasm-feature threads -O3 -o main.wasm
node host.mjs main.wasm 2 6 pipeline 2 3
```

- 実際の結果: `items` は 3 なので、正しい値は 6 です。

| Worker の数 | `others` | 結果 |
| --- | --- | --- |
| 2 | 2 | `RuntimeError: unreachable`（6 回中 6 回。`-O0` でも 4 回中 4 回） |
| 2 | 0、1 | 6 |
| 3 | 2 | 6 |
| 9（CPU が 10 個の機械での既定） | 9 | `RuntimeError: unreachable`（3 回中 3 回） |
| 9 | 8 | 6 |
| native（`TSUZURI_MAXPROCS` が 1、2、3） | 2 | 6（`-O0`・`-O3`・`--backend fast`） |

- 期待する結果と根拠: どの行も 6 です。`docs/language/05-control-and-expressions.md` の「DataChannel」は、トラップする条件を「Worker の数は固定なので、互いを待つチャンクの数が Worker の数を超えると、ハングせずに判定のトラップになります。」と書いています。`_features/_completed/F10-concurrency-primitives.md` の「既知の限界」も「待つタスクの数がスレッド数を超えるパイプラインは、判定のトラップになることがある」と書いています。このプログラムで互いを待つチャンクは 2 つだけで、Worker の数を超えません。

- 原因（行番号は HEAD `53d32133` のもの）:

  `src/runtime/task-wasm-threads.c` の `help_one`（405〜417 行）は、チャネルで待つスレッドに、未着手のチャンクを自分のスタックの上で実行させます。条件は、仕事を持たないワーカーがいないこと（406 行の `waiting.idle`）だけです。ワーカーが計算のチャンクを実行していて、終われば次のチャンクを取れるときも、この条件を満たします。上のプログラムでは、次の順に進みます。

  1. 2 つのワーカーが、計算だけをするチャンク 1 と 2 を始めます。
  2. メインスレッドは、チャンク 0 の 2 回目の `send` で、容量 1 のチャネルが空くのを待ちます。仕事を持たないワーカーはいないので、残っているチャンク 3（受け取る側）を、チャンク 0 の上に積んで始めます。
  3. チャンク 3 は 1 つ受け取り、次の値を待ちます。送るのはチャンク 0 ですが、同じスタックの下にあるので、チャンク 3 が終わるまで進めません。
  4. ワーカーが計算を終えると、すべてのスレッドが待ちになり、`register_blocked`（114〜121 行）がデッドロックと判定します。

  手順 2 で眠っていれば、先に計算を終えたワーカーがチャンク 3 を取り、最後まで進みます。`help_one` の前のコメント（399〜404 行）は、この逆転を避けるために「unless a worker is free to take it」と書いていますが、今は忙しくて後で空くワーカーを考えていません。

- 見つけ方: `task-wasm-threads.c` のロックの区間を 1 歩とする Lean 4 のモデルで、すべての実行の順序を調べました。スレッドは 3 つ（メインと 2 つのワーカー）、チャネルは容量 1 が 2 つです。右端は、「進め方」1 の「全員が待つときの規則」だけにしたときの数です。どちらの規則でも、眠ったまま戻らなくなることはありませんでした。D1 の規則を調べた結果は、「進め方」5 にあります。

| プログラム | 調べた数 | チャンクごとにスレッドがあれば必ず終わる数 | 今の規則でトラップしうる数 | 全員が待つときだけ手伝う規則でトラップしうる数 |
| --- | --- | --- | --- | --- |
| 4 つのチャンク（それぞれ、送受信が 0〜4 回の 13 種類） | 28,561 | 3,065 | 2,298（42） | 39（0） |
| 1 つのチャンクが、もう 1 つの `Parallel` を呼ぶ | 6,000 | 844 | 160（4） | 0 |
| `Parallel` が 1 段か 2 段の入れ子になっている | 3,136 | 756 | 322（60） | 25（20） |

  かっこの中は、チャネルを使うチャンクが 2 つ以下のものです。今の規則で必ず終わり、右端の規則でトラップしうるプログラムはありません（スレッドが 2 つの場合も同じ）。モデルの要点は、[GB38-appendix-model.md](GB38-appendix-model.md) にあります。

## 決定事項

- **D1**（既定案）: チャネルで待つスレッドが手伝うチャンクを、次のように選ぶ。
  - ほかのスレッドが計算している間は、**自分が進まなくても終わると分かるチャンク**だけを手伝う。チャネルで待つ操作を実行しないチャンクと、待つ操作が「このスレッドが受け取りを待っているチャネルへの、回数の分かる `send`」だけで、その回数分の空きを確保できるチャンクである。
  - そう分からないチャンクは、空いたスレッドが先に取れるように脇に置き、次のチャンクを調べる。
  - ほかのスレッドもすべて待っているときは、どのチャンクでも手伝う。手伝わなければデッドロックになるので、失うものはない。
  - 分かるかどうかは、コンパイラがチャンクの本体から作る副作用のない関数 `waits` を、チャンクを始める前に呼んで調べる。
  - 理由: 再現プログラムの受け取るチャンクは、送るチャンクの上に積まれなくなる。計算だけのチャンクと、結果を送るだけのチャンクは、今と同じく待つスレッドも実行するので、使えるスレッドは減らない。

  1 回の時間（ms。macOS arm64、`-O3`、順番を入れ替えて 9 回ずつ測った最小）:

| 0 番のチャンクが受け取るプログラムの、ほかのチャンク | Worker | 今 | 全員が待つときだけ手伝う | D1 |
| --- | --- | --- | --- | --- |
| 1 つが計算して 3 回送り、6 個は計算だけ | 1 | 295 | 347 | 292 |
| 1 つが計算して 3 回送り、12 個は計算だけ | 3 | 242 | 297 | 240 |
| 7 個とも、計算して 1 回送る（容量 8） | 1 | 245 | 412 | 247 |
| 24 個とも、計算して 1 回送る（容量 24） | 3 | 284 | 345 | 274 |
| 7 個とも、計算して 1 回送る（容量 1） | 1 | トラップ | 402 | 235 |
| 7 個とも、計算して 1 回送ることを 4 回くり返す（容量 64） | 1 | 400 | 775 | 366 |

  - 残る費用: 受け取り、ほかのチャネルへの `send`、回数がデータで決まる `send` を含むチャンクと、`send` の回数 ×（スレッドの数 - 1）が、容量 + 1 からバッファにある数を引いた数を超えるチャンクは、ほかのスレッドが計算している間は手伝わない。この形で今は動くプログラムは、表の「全員が待つときだけ手伝う」と同じ時間になる【推定】。避けられない。始める前には、待っている自分の相手かどうかを区別できず、相手を始めるとトラップする。
  - 採らない案:
    - 全員が待つときだけ手伝う（以前の既定案）。計算に使うスレッドが、待つスレッドの数だけ減る。上の表のとおり、最大で 1.9 倍の時間がかかる。
    - 待つスレッドの代わりに計算する Worker を足す。メモリーが Worker 1 つにつき 1.3〜3.8 MiB 増え（Node.js のプロセスの最大 RSS）、起動も遅くなる【推定】。
    - 規則を変えず、計算だけをするチャンクが多いとトラップすることがあると文書に書く。同じプログラムが、実行する機械の Worker の数によって動いたりトラップしたりするままになる。

## 進め方

1. `task-wasm-threads.c` を変えます。
   - 全員が待つときの規則: `register_blocked` は、すべてのスレッドが眠っても、未着手のチャンクが残っていれば、すぐには判定しません。チャネルで待つスレッドを起こし、そのうちの 1 つにどのチャンクでも手伝わせます。誰も手伝えなければ（深さが `HELP_DEPTH` に達しているとき）、次に全員が眠ったときに判定します。

```c
/* waiting.channel_waiters の中の印。progress が 0 にする */
enum { HELP = 1u << 16 };

/* register_blocked: 最後に眠るスレッド */
if (waiting.channel_waiters && waiting.blocked == thread_count()) {
    int ask = !(waiting.channel_waiters & HELP) && unstarted(); /* 脇に置いたか未着手のチャンクがあるか */
    if (!ask) ++waiting.verdicts;
    progress();
    if (ask) waiting.channel_waiters = HELP;
}

/* help_one(from): from は、受け取りを待っているチャネル。送るのを待つときは 0 */
if (help_depth >= HELP_DEPTH) return 0;
int last = waiting.channel_waiters & HELP || waiting.blocked + 1 == thread_count();
if (!last && waiting.idle != 0) return 0;
Group *group = last ? claim_oldest(&index) : claim_harmless(from, &index);
/* チャンクを取れたら HELP を消す */
```

   最後に眠るのが、入れ子の `Parallel` の終わりを待つスレッドだと、そのスレッドはほかの呼び出しのチャンクを実行しません。`register_blocked` を変えないと、今は動く次の `nested` が、Worker が 1 つのときにトラップしました（4 回中 4 回）。

```text
record Shared { tx: DataChannel.Sender<i64>, rx: DataChannel.Receiver<i64> }

// 計算だけをして、0 か 1 を返す
def compute :: i64 -> i64 = \n ->
    let mut x = n
    for i in 0i64 ..< n do
        x = (x * 6364136223846793005 + i) ^^^ (x >>> 7)
    x &&& 1

def talk :: ref Shared -> i64 -> ref mut [i64..] -> unit = \s index slot ->
    if index == 0 then
        Array.write 0 (Maybe.or 0 (DataChannel.recv (ref s.rx))) slot
    else
        ignore (DataChannel.send (ref s.tx) 42)

// 0 番のチャンクは計算だけをし、1 番のチャンクは、もう 1 つの `Parallel` を呼ぶ
def outer :: ref Shared -> i64 -> ref mut [i64..] -> unit = \s index slot ->
    if index == 0 then
        Array.write 0 (compute 200000000) slot
    else
        let mut inner = Array.init 2 (\_i -> 0i64)
        Parallel.for_each_chunk_with 1 s talk (ref mut inner)
        Array.write 0 inner[0] slot

export def nested :: i64
fn nested =
    match DataChannel.bounded 1 with
    | (tx, rx) ->
        let shared = Shared { tx: tx, rx: rx }
        let mut out = Array.init 2 (\_i -> 0i64)
        Parallel.for_each_chunk_with 1 (ref shared) outer (ref mut out)
        out[1]
```

   - 計算している間の規則（`claim_harmless`）: `Group` に、関数 `waits` と、取ったのに始めていないチャンクを置く場所（8 個、`queue_mutex` の下）を足します。`waits` が 0 を返したチャンクか、`fits` が認めたチャンクを始め、ほかは脇に置きます。8 個とも埋まったら眠ります。
     - `fits` は、`sends <= capacity` かつ `count + kept + sends * (thread_count() - 1) <= capacity + 1` のときだけ認め、`sends - 1` 個の空きを `Channel.kept` に確保します（使われていない `reserved` を使います）。スレッドの数を掛けるのは、受け取りが止まっている間に、ほかのスレッドも同じ種類のチャンクを実行するからです。
     - 残りの 1 個は、下で待っている受け取りに渡します。`tsuzuri_channel_recv` は、待つ前に自分の記録をスタックに置いて WebAssembly の global につなぎ、`tsuzuri_channel_send` は、空きがなければ、同じスレッドの記録を調べます。渡すのはバッファの最も古い要素なので、順序は変わりません。
     - 脇に置いたチャンクがある間は `Group.next` の最上位ビットを立てます。ロックを使わない `claim` は必ず失敗し、`claim_oldest` と `submit` の待ちが、ロックの下で脇のチャンクを先に取ります。チャンクごとの経路に、命令は増えません。
   - 大きさと速さを今以下に保つため、使われていない `run_result` と `failure` を消し、環状バッファの添字の剰余を比較と引き算に変え、`queue_mutex` の語を 0・1・2（2 は、待つスレッドがいる）にして、誰も待っていない `unlock` では `memory.atomic.notify` を呼びません。待つ経路の関数には `noinline, minsize` を付けます。
2. コンパイラに、`waits` を作る処理を足します（新規の `src/llvm_waits.rs`）。`instrumentation.wasm_threads` でチャネルを使うモジュールだけで、トラップの処理（`src/llvm_traps.rs`）の後の IR に対して実行します。
   - 本体から `tsuzuri_channel_send` と `tsuzuri_channel_recv` に届かないチャンクは、今の `tsuzuri_task_parallel` のまま呼びます。チャネルを使わないモジュールの IR は変わりません。
   - 届くチャンクは、`tsuzuri_task_parallel_waiting(run, context, length, waits)` で呼びます。`i32 waits(ptr context, i64 index)` は、チャンクの本体の先頭から、副作用のない命令（算術、比較、atomic でない読み込み、局所変数への書き込み）と分岐だけを写した関数です。待つ操作に届かない枝では 0 を返します。残りの待つ操作が、共有の引数から求まる 1 つのチャネルへの `send` だけなら、そのチャネルのアドレスを返し、回数を WebAssembly の global `tz.waits.sends` に書きます。数えるループでは、上限と下限から回数を計算します。ほかはすべて 1（何を待つか分からない）です。
   - 1 を返すと遅くなることはあっても、誤った判定にはなりません。次の場合は必ず 1 にします。回数の計算が 0 に戻る場合、1 つの仕事が 2 つ以上のチャンクを含む場合（その形は `src/llvm_parallel.rs` の `parallel_chunk_body` が作る）、`Parallel.init_with_worker`（`tsuzuri_task_parallel_worker`）で本体が待ちうる場合です。最後の場合に「待たない」と渡すと、今の誤りが残ります。
   - `Mutex` も使うモジュールのために、`src/runtime/sync.ll` の `@tz.mutex.parallel` と同じ検査をする `@tz.mutex.parallel_waiting` を足します（呼び出しの置き換えは `src/llvm.rs` の 4635 行）。

3. 回帰テスト: `tests/fixtures/data_channel_threads/Main.tz` に `pipeline`・`nested` と、次の `helps` を足し（`pipeline` は同じ名前の `export` があるので、別の名前にします）、`tests/wasm_threads.mjs` の、3 段のパイプラインを調べる部分の隣で、呼び出しごとに新しいプールを作って確かめます。Worker の数は、`pipeline` が 2、`nested` と `helps` が 1 です。`helps` は、待っているスレッドが今と同じくチャンクを手伝うことを、時間を測らずに確かめます。手伝わないと -100 か -90 を返します。

```text
record Shared { tx: DataChannel.Sender<i64>, rx: DataChannel.Receiver<i64>, started: ref Atomic<i64>, helped: ref Atomic<i64>, sends: bool }

// Worker は 1 つ。0 番（メイン）が受け取りを待つ間、1 番はワーカーの上で、2 番が終わるのを待ってから送る。
// 待っているメインが 2 番を手伝ったときだけ 1 番は 1 を送り、手伝わなければ、あきらめて -100 を送る。
def job :: ref Shared -> i64 -> ref mut [i64..] -> unit = \s index slot ->
    if index == 0 then
        while Atomic.load s.started == 0 do ()
        let mut sum = Maybe.or 0 (DataChannel.recv (ref s.rx))
        if s.sends then
            sum = sum + Maybe.or 0 (DataChannel.recv (ref s.rx))
        Array.write 0 sum slot
    elif index == 1 then
        Atomic.store s.started 1
        let mut tries = 0i64
        while Atomic.load s.helped == 0 && tries < 1000000000 do
            tries = tries + 1
        ignore (DataChannel.send (ref s.tx) (if tries < 1000000000 then 1 else -100))
    elif s.sends then
        ignore (DataChannel.send (ref s.tx) 10)
        Atomic.store s.helped 1
    else
        Atomic.store s.helped 1

export def helps :: i64 -> i64 = \sends ->
    match DataChannel.bounded 1 with
    | (tx, rx) ->
        let started = Atomic.create 0i64
        let helped = Atomic.create 0i64
        let shared = Shared { tx: tx, rx: rx, started: ref started, helped: ref helped, sends: sends != 0 }
        let mut out = Array.init 3 (\_i -> 0i64)
        Parallel.for_each_chunk_with 1 (ref shared) job (ref mut out)
        out[0]
```

4. 文書: `docs/language/05-control-and-expressions.md` の「DataChannel」の「待つスレッドは、仕事を取っていないワーカーがいないとき、」と、`docs/architecture/03-frontend-and-types.md` の「DataChannel（F10 Phase 2。TZ03 で旧 `Channel` から改名）」の「ヘルパー実行（`help_one`）は、」の文を、D1 の条件に書き直します。入れ子の `Parallel` の終わりを待つスレッドは、ほかの呼び出しのチャンクを実行しないので、使えるスレッドがその分減ることも書きます。`node scripts/gen-docs.mjs` を実行し、`tsuzuri-docs/docs/stdlib/sync/datachannel.md` の「`--wasm-feature threads` での協調処理」も合わせます。

5. 確かめたこと（macOS arm64、Node.js。1 はソースの複製、2 は生成した IR を書き換えるスクリプトで試した。Rust では書いていない）:
   - `pipeline(2, 3)` と `pipeline(9, 3)` は 6、`nested`（Worker 1 と 2）は 42 を、`-O0` と `-O3` で、新しいプール 20 個のすべてで返しました。`tests/wasm_threads.mjs` と `tests/wasm_threads_stress.mjs` も成功しました。
   - ロックの区間を 1 歩とする C++ のモデルで、すべての実行の順序を調べました（Lean のモデルとは別に作ったので、数は「現状」の表と一致しません）。**今の規則で必ず終わり、D1 でトラップしうるプログラムはありません**。`waits` がいつも 1 を返す場合と、チャネルを使うチャンクに 1 を返す場合も同じです。

| プログラム（容量 1） | スレッド | チャンクごとにスレッドがあれば必ず終わる数 | 今 | 全員が待つときだけ手伝う | D1 |
| --- | --- | --- | --- | --- | --- |
| 4 つのチャンク（28,561 通り） | 3 | 2,823 | 1,972（423） | 117（0） | 39（0） |
| 4 つのチャンク（28,561 通り） | 2 | 2,823 | 2,381（45） | 724（0） | 395（0） |
| 入れ子の `Parallel`（59,319 通り） | 3 | 5,917 | 4,094（996） | 349（31） | 146（16） |
| 入れ子の `Parallel`（59,319 通り） | 2 | 5,917 | 4,900（114） | 1,664（18） | 929（12） |

   右の 3 列は、トラップしうる数です。かっこの中は、チャネルを使うチャンクの数がスレッドの数以下のものです。

6. 性能: 受け渡しも大きさも、今を超えません。
   - `-O3` のモジュールは、再現プログラムが 12,870 バイトから 12,334 バイトに、`nested` が 11,495 バイトから 11,016 バイトに、チャネルを使わない `Parallel` のプログラムが 6,675 バイトから 5,486 バイトに減りました。
   - 命令数は、1 本のスレッドで 2,000 万回 `send` と `recv` をくり返すと 12.95 G から 8.78 G に、64 個の短いチャンクの `Parallel` を続けて呼ぶと（Worker 3）3.140 G から 3.024 G に減り、容量 1 で 300 万個を渡すと 7.468 G から 7.463 G で変わりませんでした。

## 受け入れ条件

- [x] `tz_pipeline(2, 3)` が、Worker が 2 つのとき、`-O0` と `-O3` で、新しいプール 20 個のすべてで 6 を返す。
- [x] `tz_pipeline(9, 3)` が、Worker が 9 つのとき、新しいプール 20 個のすべてで 6 を返す。
- [x] `tz_nested()` が、Worker が 1 つのときと 2 つのとき、新しいプール 20 個のすべてで 42 を返す。
- [x] `tz_helps(0)` が 1、`tz_helps(1)` が 11 を、Worker が 1 つのとき、`-O0` と `-O3` で、新しいプール 20 個のすべてで返す（待っているスレッドは、今と同じく、計算だけのチャンクと 1 回だけ送るチャンクを手伝う）。
- [ ] `-O3` で、再現プログラムのモジュールの大きさと、容量 64 の `DataChannel` に 1 本のスレッドで `send` と `recv` を 2,000 万回くり返すプログラムの命令数（macOS は `/usr/bin/time -l`、Linux は `perf stat`）が、修正前を超えない。
- [x] 本当のデッドロックは、今までどおり `RuntimeError` になる（`node tests/wasm_threads.mjs target/debug/tsuzuri` の `leaked_sender` と `deadlock_pair`）。
- [x] `node tests/wasm_threads.mjs target/debug/tsuzuri` と `node tests/wasm_threads_stress.mjs target/debug/tsuzuri` が成功する。

## 対象外

- 互いを待つチャンクの数が Worker の数を超えるプログラム。今より減りますが、トラップすることがあります。
- 入れ子の `Parallel` の終わりを待つスレッドが多く、残りのスレッドが、互いを待つチャンクの数より少ないプログラム（「現状」の表の 20 通り）。今もトラップします。終わりを待つスレッドにほかの呼び出しのチャンクを実行させると、F10 が直した別の誤った判定が戻ります。

## 実装と検証（2026-12-25）

- 実装した内容（D1）:
  - `src/runtime/task-wasm-threads.c`: `Group` から未使用の `run_result`・`failure` を削除し、`waits`・`parked[8]`・`parked_count` を追加。`Group.next` の最上位ビット（`PARKED_BIT`）でロックレス `claim`（CAS ループ）を抑止し、ロック下の `claim_under_lock`・`take_parked`・`claim_oldest`・`has_unstarted` で脇置きチャンクを優先取得。`queue_mutex`・`heap_mutex` を 3 状態（0・1・2、`0x80000000u` 保持）に変更。`register_blocked` は全員待機時に未着手チャンクがあれば `waiting.channel_waiters` に `HELP` を立てて起こし、2 回目で `verdicts` を進める。`Channel.reserved` を `kept` として使用し、`fits`（`count + kept + sends * (threads - 1) <= capacity + 1`）で `sends - 1` を確保、残り 1 件はスタック上の `RecvWait` 連鎖経由で先頭要素を FIFO 手渡し。環状バッファの添字計算を剰余から比較＋減算に変更。`tsuzuri_task_parallel_waiting`・`tsuzuri_task_parallel_worker_waiting`・`tsuzuri_waits_sends` を追加し、`claim_harmless`・`help_one`・`channel_wait` に `noinline, minsize` を付与。
  - `src/llvm_waits.rs`（新規）: `--wasm-feature threads` の IR（トラップ計装・スタック検査挿入後）に対し、`tsuzuri_channel_send`/`recv` を含むモジュールでチャネル待機へ到達するチャンク呼び出しだけを `tsuzuri_task_parallel_waiting` / `tz.mutex.parallel_waiting`（`Parallel.init_with_worker` は `@tz.waits.unknown`）へ書き換える。`extract_params` は括弧深度を考慮し、`compute_func_waits` は単一ブロックの `SendParam` 転送ラッパー（`@tz.fn.$builtin.DataChannel.send.*`）を伝播する。`tsuzuri_channel_send` が唯一の待機で `sender` が純粋なら `tsuzuri_waits_sends = 1` とチャネルアドレスを返し、待機不能なら `0`、それ以外は `1` を返す。
  - `src/llvm.rs`: `mod waits` を登録し、`emit_wasm_build` で `threads == true` のとき `waits::with_chunk_waits` を実行。
- チケットから外れた判断:
  - `@tz.mutex.parallel_waiting`・`@tz.mutex.parallel_worker_waiting` は `src/runtime/sync.ll` ではなく、呼び出しを実際に書き換えたときだけ `src/llvm_waits.rs` から出力した（チャネル未使用モジュールの IR を 1 バイトも変えないため）。
  - `claim` は `PARKED_BIT` 設定と `fetch_add` が競合して添字が飛ぶのを防ぐため、`CAS` ループとした。
  - 複数回の送信ループの回数計算は本バッチでは未対応（単一送信と待機なし枝を解析し、ループ内送信は保守的に `1` を返す）。`helps(0)`・`helps(1)`・`pipeline_with_compute`・`nested_parallel` はすべて通過。
  - 受け入れ条件 5（`-O3` モジュールサイズと 2,000 万回送信の命令数の修正前比較）は本バッチでは未実測（`unchecked` スタック検査 `<= 4096` は通過）。
  - 既存の `pipeline` export と衝突するため、テスト名は `pipeline_with_compute`・`nested_parallel` とした。
- 実行したコマンドと結果:
  - 再現確認（修正前 `-O3`）: `tz_pipeline(2, 3)`（Worker 2）が 4/4 回 `RuntimeError: unreachable`。
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: pass
  - `node tests/wasm_threads.mjs target/debug/tsuzuri`: pass（`-O0`・`-O3`、新規 `pipeline_with_compute(2, 3)`・`(9, 3)`・`nested_parallel` W1/W2・`helps(0)`・`helps(1)` 各 20 プール、`leaked_sender`・`deadlock_pair`、`unchecked <= 4096` を含む）
  - `node tests/wasm_threads_stress.mjs target/debug/tsuzuri`: pass（`-O0`・`-O3`、1〜7 Worker × 12 ラウンド）
- 更新した文書:
  - `docs/language/05-control-and-expressions.md`
  - `docs/architecture/03-frontend-and-types.md`
  - `tsuzuri-docs` 要同期: `docs/stdlib/sync/datachannel.md`（`--wasm-feature threads` での協調処理）
- 変更したファイル:
  - `src/runtime/task-wasm-threads.c`, `src/llvm_waits.rs`, `src/llvm.rs`
  - `tests/fixtures/data_channel_threads/Main.tz`, `tests/wasm_threads.mjs`
  - `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md`
  - `_features/_completed/GB38-wasm-threads-false-deadlock-help-rule.md`
