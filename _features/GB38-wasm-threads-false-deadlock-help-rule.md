# GB38: `--wasm-feature threads` で、`DataChannel` で受け渡しをする 2 つのチャンクのほかに、Worker の数以上のチャンクがあると、デッドロックと判定されてトラップする

| 項目 | 内容 |
| --- | --- |
| ID | GB38 |
| 分類 | 不具合（デッドロックの判定の誤り。待つスレッドがほかのチャンクを手伝う条件の誤り） |
| 優先度 | P1（デッドロックのない生産者と消費者のプログラムが、Worker の数とチャンクの数の組み合わせだけで、ほぼ毎回トラップする。`--wasm-feature threads` を指定したときだけ起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../_perfs/PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md) |
| 関連 | F10・TZ03 |
| 親 | [PW13](../_perfs/PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Node.js 26.15.1。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 要承認: D1（チャネルで待つスレッドが、未着手のチャンクを手伝う条件を狭める。仕様に書いてある規則が変わる） |
| 影響 | `--target wasm32 --wasm-feature threads` のモジュールで、`Parallel.*` のチャンクの間で `DataChannel` を使うプログラム。`-O0` と `-O3` で同じ。native では起きない。`threads` を指定しない WebAssembly は 1 本のスレッドで実行し、手伝う規則を使わない |
| 主な影響ファイル | `src/runtime/task-wasm-threads.c`（`Waiting`、`progress`、`register_blocked`、`channel_changed`、`help_one`）, `tests/fixtures/data_channel_threads/Main.tz`, `tests/wasm_threads.mjs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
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

- 見つけ方: `task-wasm-threads.c` のロックの区間を 1 歩とする Lean 4 のモデルで、すべての実行の順序を調べました。スレッドは 3 つ（メインと 2 つのワーカー）、チャネルは容量 1 が 2 つです。「直した規則」は「進め方」1 のもので、すべてのプログラムのどの順序でも、眠ったまま戻らなくなることはありませんでした。

| プログラム | 調べた数 | チャンクごとにスレッドがあれば必ず終わる数 | 今の規則でトラップしうる数 | 直した規則でトラップしうる数 |
| --- | --- | --- | --- | --- |
| 4 つのチャンク（それぞれ、送受信が 0〜4 回の 13 種類） | 28,561 | 3,065 | 2,298（42） | 39（0） |
| 1 つのチャンクが、もう 1 つの `Parallel` を呼ぶ | 6,000 | 844 | 160（4） | 0 |
| `Parallel` が 1 段か 2 段の入れ子になっている | 3,136 | 756 | 322（60） | 25（20） |

  かっこの中は、チャネルを使うチャンクが 2 つ以下のものです。今の規則で必ず終わり、直した規則でトラップしうるプログラムはありません（スレッドが 2 つの場合も同じ）。モデルの要点は、[GB38-appendix-model.md](GB38-appendix-model.md) にあります。

## 決定事項

- **D1**（既定案）: チャネルで待つスレッドは、ほかのスレッドもすべて待っているときだけ、未着手のチャンクを手伝う。ほかのスレッドが計算している間は、未着手のチャンクが残っていても眠ります。その間、計算に使われるスレッドは、チャネルで待つスレッドの数だけ減ります。受け取る側を 0 番のチャンクに置き、計算だけをするチャンクを 6 つ足して測ると、1 回の時間（12 回の最小）は、Worker が 1 つのとき 743 ms から 1,103 ms に、3 つのとき 283 ms から 338 ms に増えました。
  - 採らない案: 規則を変えず、計算だけをするチャンクが多いとトラップすることがあると文書に書く。同じプログラムが、実行する機械の Worker の数によって動いたりトラップしたりするままになります。

## 進め方

1. `task-wasm-threads.c` の、手伝う規則と判定の規則を、次のように変えます。
   - `help_one` は、ほかのスレッドがすべて眠っているとき（`waiting.blocked + 1 == thread_count()`）だけ手伝います。このとき、手伝わなければデッドロックになるので、積んでも失うものはありません。
   - `register_blocked` は、すべてのスレッドが眠っても、未着手のチャンクが残っていれば、すぐには判定しません。チャネルで待つスレッドを起こし、そのうちの 1 つに手伝わせます。誰も手伝えなければ（深さが `HELP_DEPTH` に達しているとき）、次に全員が眠ったときに判定します。

```c
/* Waiting に unsigned help を足し、progress と channel_changed で 0 にする */

/* register_blocked: 最後に眠るスレッド */
if (waiting.channel_waiters && waiting.blocked == thread_count()) {
    int ask = !waiting.help && unstarted(); /* next < length の Group があるか */
    if (!ask) ++waiting.verdicts;
    progress();
    waiting.help = ask;
}

/* help_one: チャンクを取れたら waiting.help を 0 にする */
if ((!waiting.help && waiting.blocked + 1 != thread_count()) || help_depth >= HELP_DEPTH) return 0;
```

   2 つ目の変更は省けません。最後に眠るのが、入れ子の `Parallel` の終わりを待つスレッドだと、そのスレッドはほかの呼び出しのチャンクを実行しないので、誰も手伝いません。1 つ目だけを変えると、今は動く次の `nested` が、Worker が 1 つのときにトラップしました（4 回中 4 回）。
   両方を変えた複製では、`pipeline` は 6 を、`nested` は 42 を返し、`tests/wasm_threads.mjs` と `tests/wasm_threads_stress.mjs` も成功しました。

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

2. 回帰テスト: `tests/fixtures/data_channel_threads/Main.tz` に `pipeline` と `nested` の 2 つの形を足し（`pipeline` は同じ名前の `export` があるので、別の名前にします）、`tests/wasm_threads.mjs` の、3 段のパイプラインを調べる部分の隣で、呼び出しごとに新しいプールを作って確かめます。Worker の数は、1 つ目が 2、2 つ目が 1 です。

3. 文書: `docs/language/05-control-and-expressions.md` の「DataChannel」の「待つスレッドは、仕事を取っていないワーカーがいないとき、」と、`docs/architecture/03-frontend-and-types.md` の「DataChannel（F10 Phase 2。TZ03 で旧 `Channel` から改名）」の「ヘルパー実行（`help_one`）は、」の文を、新しい条件に書き直します。入れ子の `Parallel` の終わりを待つスレッドは、ほかの呼び出しのチャンクを実行しないので、使えるスレッドがその分減ることも書きます。`node scripts/gen-docs.mjs` を実行し、`tsuzuri-docs/docs/stdlib/sync/datachannel.md` の「`--wasm-feature threads` での協調処理」も合わせます。

4. `DataChannel` を使わないプログラムは `help_one` を呼ばないので、実行時間は変わりません。使うプログラムで増える時間は、D1 に書きました。

## 受け入れ条件

- [ ] `tz_pipeline(2, 3)` が、Worker が 2 つのとき、`-O0` と `-O3` で、新しいプール 20 個のすべてで 6 を返す。
- [ ] `tz_pipeline(9, 3)` が、Worker が 9 つのとき、新しいプール 20 個のすべてで 6 を返す。
- [ ] `tz_nested()` が、Worker が 1 つのときと 2 つのとき、新しいプール 20 個のすべてで 42 を返す。
- [ ] 本当のデッドロックは、今までどおり `RuntimeError` になる（`node tests/wasm_threads.mjs target/debug/tsuzuri` の `leaked_sender` と `deadlock_pair`）。
- [ ] `node tests/wasm_threads.mjs target/debug/tsuzuri` と `node tests/wasm_threads_stress.mjs target/debug/tsuzuri` が成功する。

## 対象外

- 互いを待つチャンクの数が Worker の数を超えるプログラム。今までどおり、トラップすることがあります。
- 入れ子の `Parallel` の終わりを待つスレッドが多く、残りのスレッドが、互いを待つチャンクの数より少ないプログラム（上の表の 20 通り）。今もトラップします。終わりを待つスレッドにほかの呼び出しのチャンクを実行させると、F10 が直した別の誤った判定が戻ります。
