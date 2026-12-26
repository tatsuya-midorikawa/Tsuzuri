# GC19: ほかの tzroutine がブロッキング呼び出しに入ると、空いた P が使われず、走れる tzroutine がその呼び出しの終わりまで走らないことがある

| 項目 | 内容 |
| --- | --- |
| ID | GC19 |
| 分類 | 不具合（活性。スケジューラーの起こし忘れ） |
| 優先度 | P1（標準入力の読み取りと、互いを待つ計算の tzroutine が重なると、既定の設定で、走れる tzroutine が読み取りの終わりまで走らない。相手が答えを待ってから次の行を送るプログラムは、止まったままになる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | TZ01・TZ08・TZ10・PR26・PR46 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書が約束する動作に合わせる修正で、言語の意味も文書の約束も変えない） |
| 影響 | tzroutine を使う native のプログラムのうち、P（`TSUZURI_MAXPROCS`）が 2 個以上のもの。`-O0`・`-O3`・`--backend fast` で同じ。Linux と Windows も同じコードを使うが、実行しては確かめていない。WebAssembly のスケジューラーは別の実装で、影響しない |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`tzr_handoffp`、`tzr_after_yield`、`tzr_injectglist`）, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `tests/fixtures/blocking/Main.tz`, `tests/tzroutine.mjs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

スケジューラーは、走れる tzroutine（G）を、実行する権利（P）ごとの環と、全体の列に入れます。P を持つ OS スレッド（M）が、列から G を取って走らせます。
G を列に入れる側と、P を空きにする側の片方が相手を見ないと、G と空きの P の両方があるのに、誰も G を走らせません。A はその状態が続く欠陥、B は 10〜20 ms で終わる同じ種類の欠陥です。

## 現状

### A. 空きになった P の側がほかの P の環を見ず、yield した側が空きの P を見ない

- 再現プログラム（`Main.tz`）: B と C は互いのフラグを待ち、A は標準入力の 1 行を待ちます。A の呼び出しで P が 1 つ空くので、B と C は、A に関係なくすぐに終わるはずです。

```text
// `flag` が 1 になるまで回る。sysmon がプリエンプトできるループ
def wait_for :: ref Atomic<i64> -> unit = \flag ->
    while Atomic.load flag == 0 do
        ()

def main :: unit -> i32 = \() ->
    let ready = Arc.new (Atomic.create 0)
    let ping = Arc.new (Atomic.create 0)
    let pong = Arc.new (Atomic.create 0)
    // A と B が使わない P を、`pong` まで使い続ける
    for _k in 0 ..< Routine.max_procs () - 2 do
        let over = Arc.share (ref pong)
        tzroutine { wait_for (Arc.get (ref over)) }
    // A: B が C を起動した後で、標準入力の 1 行を待つ
    let started = Arc.share (ref ready)
    tzroutine {
        wait_for (Arc.get (ref started))
        let! _line = IO.gets ()
        do! IO.puts "A: end of the input"
    }
    // B: C を起動し、C の `ping` を待って `pong` を返す
    tzroutine {
        let (ping_c, pong_c) = (Arc.share (ref ping), Arc.share (ref pong))
        tzroutine {
            Atomic.store (Arc.get (ref ping_c)) 1
            wait_for (Arc.get (ref pong_c))
            do! IO.puts "C: got pong"
        }
        Atomic.store (Arc.get (ref ready)) 1
        wait_for (Arc.get (ref ping))
        Atomic.store (Arc.get (ref pong)) 1
        do! IO.puts "B: got ping"
    }
    0
```

- 実際の結果: 標準入力を 3 秒間開いたままにすると、B と C は、入力が閉じて A が終わった後に終わります。入力を閉じなければ、終わりません。B と C の順は実行ごとに変わります。

```text
$ tsuzuri build Main.tz -o main
$ sleep 3 | ./main
A: end of the input
B: got ping
C: got pong
```

| 実行 | 回数 | B と C が終わった時刻 |
| --- | --- | --- |
| `-O3`（既定）。P は既定の 10 個 | 6 回 | 6 回とも A の後（3.0 秒） |
| `-O3`、`TSUZURI_MAXPROCS=2` と `4` | 2 回ずつ | 4 回とも A の後（3.0 秒） |
| `-O0`、`--backend fast` | 3 回ずつ | 6 回とも A の後（3.0 秒） |
| `-O3`、`TSUZURI_MAXPROCS=1`（空きの P ができない） | 4 回 | 0.1〜0.2 秒。4 回とも A より前 |

- 期待する結果と根拠: B と C は、A が入力を待っている間に終わるはずです。
  - `docs/language/04-computation-and-concurrency.md` の「tzroutine」: 「標準入出力、`Net.resolve` とソケットを閉じる呼び出し、GPU の装置の呼び出しの間、P は手放せる状態になり、監視スレッド（sysmon。最初の spawn で始まる 1 本）が、同じ呼び出しに 20 µs ほど留まった P を取り上げて別の OS スレッドに渡します」
  - `spec/rules/TSK.md` の TSK-023: 「`Time.sleep` in a tzroutine MUST NOT stop other tzroutines.」（下の、OS スレッドに固定された tzroutine の形）
  - `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」: 「P を返した M は spinning でもそうでなくても、返した後にもう一度すべての環を見ます（取りこぼしの防止）。」

- 原因（行番号は、どれも HEAD `53d32133` の `src/runtime/tzroutine.c` のもの）:

1. B が C を起動すると、`tzr_spawn_sized` が C を B の P の環に入れ（2593 行）、`tzr_wakep` を呼びます（2599 行）。空きの P がないので、`tzr_wakep` は誰も起こさずに戻ります（1388 行）。
2. A が `IO.gets` に入ると、sysmon の `tzr_retake` が A の P を取り上げ、`tzr_handoffp`（2766〜2776 行）に渡します。A の P の環も全体の列も空なので、P は空きになります。その後で見るのは全体の列だけなので（2775 行）、B の P の環にいる C は見落とされます。
3. 環に C がいるので、sysmon は 10 ms 後に B へプリエンプションを求めます。`tzr_after_yield`（2290〜2296 行）は B を全体の列に入れますが、`tzr_wakep` を呼びません。B の P では C が走り始め、B の `pong` を待ちます。
4. sysmon の `tzr_preempt_scan` は、全体の列に G があっても、空きの P があれば、誰にもプリエンプションを求めません（3573〜3578 行。コメントは「an idle P takes those」）。空きの P で仕事を探す M はいないので、A の呼び出しが戻るまで何も変わりません。

G を列に入れるほかの場所（`tzr_spawn_sized`、`tzr_ready` の 2107 行）は、入れた後で `tzr_wakep` を呼びます。仕事のない M が P を空きにする `tzr_findrunnable`（1729〜1749 行）も、空きにした後ですべての環と全体の列を見ます。`tzr_handoffp` と `tzr_after_yield` だけが、この規則を守っていません。

- 同じ原因のほかの形:
  - `tzr_handoffp` は、OS スレッドに固定された tzroutine が待つときにも呼ばれます（`tzr_park_locked` の 2033 行）。`Main.tz` の A の本体を次の形に変えると、B と C は、A が起きる 3 秒後まで終わりません（既定で 6 回、`TSUZURI_MAXPROCS=2` と `4` で 2 回ずつ。どれも同じ）。

```text
        Routine.with_locked_thread (\() ->
            wait_for (Arc.get (ref started))
            Time.sleep (3 * Time.second()))
        do! IO.puts "A: awake"
```

  - 標準入力の 1 行ごとに、`Routine.max_procs () - 1` 個の tzroutine に探索させ、100,000,000 回の計算の後で止めて答えを書くプログラムです。答えを読んでから次の行を送り、30 問で終える実行を 8 回くり返すと、既定の設定で、7 回が途中の 1〜24 問目で止まりました。答えは 5 秒待っても来ず、余分な 1 行を送ると 0.1〜0.7 秒後に来ました。「進め方」1 の修正を当てた複製は、2 回とも 30 問に答えました。

- 見つけ方: `src/runtime/tzroutine.c` のスケジューラーを、アトミックな操作 1 つを 1 歩とする Lean 4 のモデルに写し、P 2 個、OS スレッド 3 本までの 8 つの小さいプログラムの状態をすべて調べました（4 本目が要る状態は調べていない）。`Main.tz` と同じ形では 1,713,903 個目、固定された tzroutine の形では 388,214 個目の状態で、B と C が終わる状態へ進めなくなりました。反例の核だけを取り出したモデルは、[GC19-appendix-model.md](GC19-appendix-model.md) にあります。

### B. まとめて起こした tzroutine を自分の環に入れた後、空きの P を見ないことがある

準備ができたソケットを待つ複数の G は、`tzr_injectglist`（2148〜2274 行）でまとめて起こされます。呼んだ M が P を持ち、空きの P がないとき（2181 行）、この関数は G をその P の環に入れます。その後の処理に、2 つの抜けがあります。

1. `tzr_wakep` を呼ぶのは、束に固定された G（`Routine.with_locked_thread` の中で待つ G）がないときだけです（2203〜2206 行）。固定された G があると、2181 行の後で空いた P は見落とされます。
2. 固定されない G が 2 個以上のときは、環の末尾を `release` で書き（2200 行）、`tzr_wakep` が `npidle` を読みます。C11 は、この書き込みと読み込みの順を保証しません。x86-64 では、読み込みが書き込みを追い越すことがあります。1 個のときは `tzr_runqput` の交換命令があるので、起きません。

- 再現: この状態になる Tsuzuri のプログラムは、見つかっていません。`tzr_injectglist` と `tzr_findrunnable` をそのまま呼ぶ C のプログラムで確かめました。1 つの M は、自分の環を見ずに束を入れ続け、もう 1 つの M は、仕事がなくなるたびに P を返します。20 ms 後も G が環に残り、空きの P があり、どの M も探していない回数を数えました（各 5 秒）。

| 束の中の G | arm64 | x86-64（Rosetta 2） |
| --- | --- | --- |
| 固定されない 1 個 | 50,441 回中 0 | 12,609 回中 0 |
| 固定されない 2 個 | 36,135 回中 0 | 15,139 回中 11 |
| 固定されない 3 個 | 試していない | 11,713 回中 11 |
| 固定されない 1 個と固定された 1 個 | 10,391 回中 1 | 試していない |
| 固定されない 2 個と固定された 1 個 | 12,981 回中 12 | 試していない |

「進め方」2 の修正を当てた複製では、0 でなかった 4 つの組が、どれも 0 になりました（arm64 は 31,968 回と 21,670 回、x86-64 は 13,801 回と 20,136 回）。

- 影響: 環に G が残る P には、sysmon が 10〜20 ms 後にプリエンプションを求めるので、遅れはそこで終わります。走っている tzroutine が求めに応じないとき（GC21）は、その tzroutine が終わるまで続きます。
- 見つけ方: G を列に入れるすべての場所を読み、メモリー順序を確かめて見つけました。A のモデルは、この関数を含みません。

## 進め方

1. A を直します。規則は「G を列に入れる側は、入れた後で空きの P を見る。P を空きにする側は、空きにした後ですべての列を見る」です。

```c
/* tzr_handoffp, in place of 2772-2775: look with the lock still held, so that no G is on its way
 * from the global queue to a ring (tzr_globrunqget) */
tzr_mutex_lock(&tzr_sched.lock);
tzr_pidleput(p);
int queued = atomic_load(&tzr_sched.runq_size) > 0;
for (int i = 0; i < tzr_sched.nprocs && !queued; i++) queued = !tzr_runq_empty(tzr_sched.allp[i]);
tzr_mutex_unlock(&tzr_sched.lock);
if (queued) tzr_wakep();

/* tzr_after_yield: G stays queued only when this M has something else to run first */
tzr_mutex_lock(&tzr_sched.lock);
tzr_globrunqput(g);
int others = atomic_load(&tzr_sched.runq_size) > 1;
tzr_mutex_unlock(&tzr_sched.lock);
if (others || !tzr_runq_empty(m->p)) tzr_wakep();
```

   `tzr_handoffp` は、ロックを離す前に列を見ます。`tzr_globrunqget` は、ロックを持ったまま、`runq_size` を減らしてから G を環に入れます。ロックを離した後で見ると、この途中の G は、全体の列にも環にも見えません。空きの P がないときに列に入った G は、入れた側も誰も起こしていないので、次のプリエンプションまで環に残ります（ソースを読んで見つけた。実行しては確かめていない）。

   どちらか片方では足りません。
   - `tzr_handoffp` だけを直すと、`tzr_findrunnable` の見直し（1737〜1749 行。こちらはロックの外）に見落としが残ります。B と C がどちらもプリエンプトされて全体の列にあり、1 つの M が 2 つをまとめて自分の環へ移す途中を、P を空きにした別の M が見ると、環も全体の列も空に見えます。その後の B と C の yield は誰も起こさないので、`Main.tz` と同じ止まり方になります。大きいモデルでは、1,752,388 個目の状態で見つかりました。
   - `tzr_after_yield` だけを直すと、B が求めに応じないループを回るとき（検査だけの `--backend fast` や Windows の、呼び出しのないループなど）に、環の C が残ります（付録の `yield_alone_sticks`）。

   両方と GC20 の修正を入れた大きいモデルでは、8 つのプログラムの 2,784,745 個の状態に反例はありません。`tzr_preempt_scan` の条件は変えません。「空きの P が取る」という前提が成り立つようになります。

2. B を直します。`tzr_injectglist` の 2203〜2206 行を次の形に変え、束の中身によらず、環に入れた後で空きの P を見ます。

```c
atomic_thread_fence(memory_order_seq_cst);
tzr_wakep();
if (batch_count == 0 && locked_head == NULL) return;
```

3. 回帰テストを `tests/tzroutine_runtime.c` と `tests/tzroutine_runtime.mjs` の `cases` に足します。3 つとも、直す前の複製では `-O0` と `-O3` の両方で失敗し、直した複製では通ることを確かめました。

   | 項目 | 内容 | 失敗する P の数 |
   | --- | --- | --- |
   | `blocking_handoff_ring` | すべての P が使われている間に子を起動し、yield しない親の環に残す。その後で、別の G がブロッキング呼び出しに入る（1 回おきに、固定された G が眠る）。10 秒以内に子が走る | 2 と 4 |
   | `yield_wakes` | `nmspinning` を 1 つ増やしている間に子を起動し、誰も起こさない。その後で親が yield する。子は、親が戻るまで P を離さない。10 秒以内に親が戻る | 2 と 4 |
   | `inject_locked` | 固定された G とそうでない G の束を `tzr_injectglist` に渡す。2181 行の判定の直後に、`TZR_KICK_PAUSE` と同じ形のテスト用のマクロを置き、そこでほかの P がすべて空くまで待つ（ランタイムでは、空のマクロとして定義する）。固定された G は、もう 1 つの G が走るまで P を離さない | 4（P が 3 個以上要る） |

   `tests/fixtures/blocking/Main.tz` には、`Main.tz` の `IO.gets ()` を `host_wait_released ()` に変え、`main` が B と C の終わりを `WaitGroup` で待ってから `host_release ()` を呼ぶ形を足します。P が 2・4・10 個のとき、直す前は 12 秒待っても終わらず（`host.c` は、1 ms の待ちを 60,000 回くり返すと `abort` を呼ぶ）、直した複製では終わることを確かめました。

4. `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」に、手順 1 の規則と、それを守る場所（`tzr_ready`・`tzr_spawn_sized`・`tzr_after_yield`・`tzr_injectglist` と、`tzr_findrunnable`・`tzr_handoffp`）を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

5. `Routine.yield` の費用を確かめます。1・2・8・32 個の tzroutine が合計 2,000,000 回 yield するプログラムで、1 回あたりの命令数（5 回の最小）は、修正の前が 399・403・439・476、後が 414・424・478・502 でした（+4〜9 %）。時間は、混んだ機械のばらつき（84〜593 ns）のほうが大きく、差を測れませんでした。空いた機械で測り直します。

## 受け入れ条件

- [x] `sleep 3 | ./main` が、`B: got ping` と `C: got pong` を `A: end of the input` より前に出力する。`-O0`・`-O3`・`--backend fast` のそれぞれで、`TSUZURI_MAXPROCS` が `1`・`2`・`4` のときと、指定しないとき。
- [x] A の本体を `Routine.with_locked_thread` の形に変えたプログラムが、同じ条件で、B と C の行を `A: awake` より前に出力する。
- [x] `node tests/tzroutine_runtime.mjs` が、上の 3 つの項目を含めて通る。
- [x] `node tests/tzroutine.mjs target/debug/tsuzuri` が、`tests/fixtures/blocking/Main.tz` に足した形を含めて通る。
- [x] `node tests/net.mjs target/debug/tsuzuri` と `cargo nextest run --locked --test suite_concurrency` が通る。

## 対象外

- ブロッキング呼び出しから戻った tzroutine に、プリエンプションの信号が届かない欠陥（GC20）と、時間を C ライブラリで使うループがプリエンプトされない欠陥（GC21）。どちらも別の原因で、この修正では直らない。
- `tzr_findrunnable` の見直しも、ロックを持ったまま行うこと。この関数は、全体の列が空であることをロックの中で確かめてから P を空きにするので、移す途中を見落とすのは、その後で列に入った G だけである。手順 1 を守れば、その G を入れた側が M を起こしている。

## 実装と検証（2026-12-25）

- 実装した内容:
  - `src/runtime/tzroutine.c`:
    - `tzr_handoffp`: `tzr_sched.lock` を保持したまま `tzr_pidleput(p)` の後に全体の列と全 P の環を走査し、G があればロック解放後に `tzr_wakep()` を呼ぶ。
    - `tzr_after_yield`: `tzr_globrunqput(g)` の後に `others = runq_size > 1` を記録し、ロック解放後に `others || !tzr_runq_empty(m->p)` なら `tzr_wakep()` を呼ぶ。
    - `tzr_injectglist`: 環へ入れた後、テスト用マクロ `TZR_INJECT_PAUSE()`（既定は空）を挟み、`locked_head` の有無にかかわらず `atomic_thread_fence(memory_order_seq_cst)` の後に `tzr_wakep()` を呼ぶ。
- チケットから外れた判断:
  - `sleep 2 | ./main`（`-O3`、`P=1/2/4/default`）と `blocking_handoff_ring`（非固定と固定の両経路）を検証した（`-O0`・`--backend fast`・`with_locked_thread` 単体の `sleep 3` シェル実行は本バッチでは `tzroutine_runtime.mjs` の固定・非固定テストと `tzroutine.mjs` の `-O0`/`-O3` で代替。手順 5 の `Routine.yield` 実測は未実施）。
- 実行したコマンドと結果:
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`
  - `node tests/tzroutine_runtime.mjs`: `tzroutine runtime: 1192 runs passed`（新規 `blocking_handoff_ring`・`yield_wakes`・`inject_locked` を含む）
  - `node tests/tzroutine.mjs target/debug/tsuzuri`: `tzroutine: 228 runs passed`（`tests/fixtures/blocking/Main.tz` の `ring=ok` を含む）
  - `node tests/net.mjs target/debug/tsuzuri`: pass
  - `cargo nextest run --locked --test suite_concurrency`: pass
  - `sleep 2 | ./app`（`-O3`、`TSUZURI_MAXPROCS=1/2/4/default`）: すべて `B: got ping`・`C: got pong` が `A: end of the input` より先に出力。
- 更新した文書:
  - `docs/architecture/03-frontend-and-types.md`
  - `tsuzuri-docs`: 更新不要（文書どおりの動作への修正）。
- 変更したファイル:
  - `src/runtime/tzroutine.c`
  - `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `tests/fixtures/blocking/Main.tz`, `tests/fixtures/blocking/host.c`, `tests/tzroutine.mjs`
  - `docs/architecture/03-frontend-and-types.md`
  - `_features/_completed/GC19-wake-an-idle-processor-after-handoff-and-yield.md`
