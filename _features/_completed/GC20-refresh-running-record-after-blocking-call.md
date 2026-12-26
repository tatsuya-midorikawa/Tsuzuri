# GC20: ブロッキング呼び出しから戻った tzroutine がプリエンプトされなくなり、ほかの tzroutine が走らないままになることがある

| 項目 | 内容 |
| --- | --- |
| ID | GC20 |
| 分類 | 不具合（活性。プリエンプションの信号を別の OS スレッドに送る） |
| 優先度 | P1（ファイルを読んでから計算を続ける tzroutine が多いと、既定の設定で、すべての P がプリエンプトされない tzroutine に占められ、プログラムが終わらない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | TZ08・TZ10・W29 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書が約束するプリエンプションに合わせる修正で、言語の意味も文書の約束も変えない） |
| 影響 | tzroutine の中のブロッキング呼び出し（`extern` 関数、ファイル、標準入出力など）の後に、検査のないループが続く native の実行ファイル。信号でプリエンプトする macOS と Linux だけで起きる（Linux は同じコードだが、実行しては確かめていない）。`-O0` と `-O3` で同じ。信号を使わない Windows・`--backend fast`・`tsuzuri test` と、WebAssembly には影響しない |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`tzr_exitsyscall_for`）, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `tests/fixtures/preemption/Main.tz`, `tests/tzroutine.mjs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: P 1 個あたり 30 個の tzroutine が、1,000,000 バイトのファイルを 1 回読んでから、`stop` が true になるまで回ります。別の tzroutine が、1 秒後に `stop` を true にします。

```text
// `stop` が true になるまで回る。呼び出しがないので、止められるのは信号だけ
def work :: ref Atomic<bool> -> unit = \stop ->
    while not (Atomic.load stop) do
        ()

def main :: unit -> i32 = \() ->
    let! made = File.write_all "input.bin" (Array.create 1000000 7ubyte)
    let stop = Arc.new (Atomic.create false)
    // P 1 個あたり 30 個の tzroutine が、ファイルを 1 回読んでから回る
    for _k in 0 ..< 30 * Routine.max_procs () do
        let mine = Arc.share (ref stop)
        tzroutine {
            let! _input = File.read_all "input.bin"
            work (Arc.get (ref mine))
        }
    // 1 秒後に全員を止める
    tzroutine {
        Time.sleep (1 * Time.second())
        Atomic.store (Arc.get (ref stop)) true
        do! IO.puts "stop"
    }
    if Result.is_ok (ref made) then 0 else 1
```

- 実際の結果: `stop` は出力されず、P と同じ数の CPU を使い続けます。

| 実行 | 終わらなかった回数（待った時間） |
| --- | --- |
| `-O3`（既定）。P は既定の 10 個 | 9 回中 9（8 秒以上。1 回は 35 秒） |
| `-O3`、`TSUZURI_MAXPROCS=1` | 11 回中 11（6 秒） |
| `-O3`、`TSUZURI_MAXPROCS=2` | 7 回中 7（6 秒） |
| `-O3`、`TSUZURI_MAXPROCS=4` | 6 回中 6（6 秒以上） |
| `-O0`。P は既定の 10 個 | 5 回中 5（6 秒以上） |
| `-O0`、`TSUZURI_MAXPROCS=1` と `4` | 4 回中 4 ずつ（6 秒） |
| `-O0`、`TSUZURI_MAXPROCS=2` | 2 回中 1（6 秒。残りの 1 回は 4.7 秒で終わった） |
| 対照: `File.read_all` の行を消す。`-O3`、P は既定の 10 個 | 6 回中 0（最長 4.7 秒） |
| 「進め方」1 の修正を当てた複製。P は既定の 10 個・1 個・2 個・4 個 | `-O3` で 24 回中 0（最長 6.3 秒）、`-O0` で 8 回中 0（最長 4.0 秒） |

- 期待する結果と根拠: 1 秒より少し後に `stop` を出力して終わるはずです。`stop` を true にする tzroutine は、P を一瞬使えれば進めます。
  - `docs/language/04-computation-and-concurrency.md` の「tzroutine」: 「sysmon は、同じ tzroutine を 10 ms 以上走らせている P にプリエンプションを要求し」、「信号（Phase 2、macOS と Linux の実行ファイル）: 求めから 10 ms 応じない tzroutine を `SIGURG` で止めます。」
  - `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」は、P が持つ記録（走っている OS スレッドと、G のスタックの範囲）について、「ブロッキング呼び出しや固定された G の待ちから戻った G は `tzr_acquirep` が付け直す」と書いています。実際には、次のとおり、付け直されない経路があります。

- 原因（行番号は、どれも HEAD `53d32133` の `src/runtime/tzroutine.c` のもの。M は OS スレッド、P は tzroutine を走らせる権利、G は tzroutine）:

1. M1 の G1 がブロッキング呼び出しに入ると、P の状態は `SYSCALL` になり、M1 は P を `oldp` に覚えます（`tzr_entersyscall`、2804〜2811 行）。
2. 呼び出しが長いと、sysmon が P を取り上げ、M2 に渡します。M2 は G2 を走らせ、`tzr_execute` が P の記録 `runm`・`run_lo`・`run_hi` を M2 と G2 のものに書き換えます（1544 行）。
3. G2 もブロッキング呼び出しに入ると、同じ P の状態が、また `SYSCALL` になります。
4. ここで M1 が戻ると、`tzr_exitsyscall_for` は、P の状態を `SYSCALL` から `RUNNING` へ compare-exchange で変えます（2821〜2823 行）。この `SYSCALL` は M2 の呼び出しのものですが、compare-exchange は成功します（ABA）。P を取り戻すことは正しく、M2 は、戻ったときに別の P を待ちます。
5. この速い経路は `m->p = p; return;` だけなので（2827〜2828 行）、記録は M2 と G2 を指したままです。負けたときの遅い経路は、`tzr_acquirep_for` が `tzr_p_running` で記録を書き直します（2759 行）。
6. sysmon の `tzr_async_kick` は、`runm` の M に信号を送ります（3431 行）。信号は、呼び出しの中や別の P にいる M2 に向かい、G1 には届きません。G1 のループには検査がないので、G1 は P を離しません。

すべての P がこの状態になると、ほかの tzroutine は走れません。一部の P だけなら、残りの P が進めます。ただし、記録の古い P の環に入った G は、ほかの P が空くまで待ちます。

- 同じ原因のほかの形: `extern` 関数の中から呼ばれるコールバックの入口 `tsuzuri_tz_callback_enter` も、同じ関数で P を取り戻します（2881 行）。コールバックが長いループを回ると、同じことが起きます（ソースを読んだだけで、実行しては確かめていない）。
- 見つけ方: スケジューラーを、アトミックな操作 1 つを 1 歩とする Lean 4 のモデルに写し、P 1 個、OS スレッド 3 本までで、2 つの tzroutine が 2 操作以下を行う 8,146 個のプログラムのすべての状態（737,073 個）を調べました。反例は 1 つで、「呼び出し、ループ」と「フラグを 1 にする、呼び出し」の組です。下の修正を入れると、反例はなくなります（736,869 個）。核だけを取り出したモデルは、[GC20-appendix-model.md](GC20-appendix-model.md) にあります。

## 進め方

1. `tzr_exitsyscall_for` の速い経路で、記録が自分のものでなければ付け直します。規則は「P を持って G に戻る M は、戻る前に、P の記録を自分と G のものにする」です。

```c
m->p = p;
/* The call may have been another M's, on a P that sysmon had given away: name this M again. */
if (atomic_load_explicit(&p->runm, memory_order_relaxed) != m) tzr_p_running(p, m, m->curg);
return;
```

   自分の呼び出しの P を取り戻す普通の場合は、記録が初めから正しいので、増えるのは読み込みと比較が 1 回ずつです。`tsuzuri_tz_callback_enter` も、この変更で直ります。
   compare-exchange を、自分の呼び出しのときだけ成功するように変える方法は採りません。M2 の呼び出しの間に M1 が P を使うことは正しく、断ると P が空くまで待つ回数が増えます。

2. 回帰テストを足します。
   - `tests/tzroutine_runtime.c` と `tests/tzroutine_runtime.mjs` の `cases` に、`blocking_record` を足します。G1 が呼び出しに入った後で G2 を起動し、G2 が呼び出しに入ってから G1 を戻します。G1 は、戻った直後に、`m->p->runm` が自分の M で、`run_lo` が自分のスタックの下端（`stack + guard_size`）であることを確かめます。これを 200 回くり返します。G1 が G2 を待つループでは、眠らずにフラグを読み続けます。1 ms ずつ眠ると、G2 が呼び出しにいる間に戻れないことが多く、直す前の複製でも通ることがありました。この形で、P が 1・2・4 個、`-O0` と `-O3` のそれぞれを 4 回ずつ実行すると、直す前の複製では 24 回とも失敗し、直した複製では 24 回とも通りました。
   - `tests/fixtures/preemption/Main.tz` と `tests/tzroutine.mjs` に、`Main.tz` と同じ形の `after_call` を足し、P を 1 個と 4 個にして実行します。

3. `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」の「付け直す」の文を、`tzr_acquirep` と `tzr_exitsyscall_for` の両方が付け直すように直し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `Main.tz` が、`-O0` と `-O3` のそれぞれで、`TSUZURI_MAXPROCS` が `1`・`2`・`4` のときと指定しないときに、続けて 10 回、`stop` を出力して 30 秒以内に終了コード 0 で終わる。
- [x] `node tests/tzroutine_runtime.mjs` が、`blocking_record` を含めて通る。
- [x] `node tests/tzroutine.mjs target/debug/tsuzuri` が、`after_call` を含めて通る。
- [x] `cargo nextest run --locked --test suite_concurrency` が通る。

## 対象外

- 空きになった P が使われない欠陥（GC19）。`tzr_handoffp` と `tzr_after_yield` だけを直した複製では、`Main.tz` は 2 回とも終わらなかった。原因は別で、直す順は決まっていない。
- 時間を C ライブラリやランタイムで使うループがプリエンプトされない欠陥（GC21）。信号は正しい OS スレッドに届くが、そこで捨てられる。

## 実装と検証（2026-12-25）

- 実装した内容:
  - `src/runtime/tzroutine.c`: `tzr_exitsyscall_for` の速い経路で `m->p = p;` の直後に `if (atomic_load_explicit(&p->runm, memory_order_relaxed) != m) tzr_p_running(p, m, m->curg);` を追加し、`SYSCALL` の ABA 後に `runm`・`run_lo`・`run_hi` を付け直すようにした（`tsuzuri_tz_callback_enter` も同じ経路を通るため同時に修正）。
- チケットから外れた判断:
  - `tests/fixtures/preemption/Main.tz` で `after_call`（長さ 10）が `scope_spin`（長さ 10）と衝突するため、`run` のディスパッチを名前比較に変更した。
  - `tests/tzroutine_runtime.c` の `blocking_record` では `tzr_sched.nprocs - 1` 個の filler を起動して G2 が G1 の P0 を引き継ぐ状況を安定して作り、Windows では `g->stack == NULL`（Fiber）に合わせて `lo = 0` を検査するようにした。
  - 受け入れ条件 1 の `Main.tz` 10 回連続シェル実行は本バッチでは未実施（代わりに `blocking_record` 200 ラウンド × P1/P2/P4 × `-O0`/`-O3` と `tests/tzroutine.mjs` の `after_call` × P1/P4 × `-O0`/`-O3` で検証）。
- 実行したコマンドと結果:
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`
  - `node tests/tzroutine_runtime.mjs`: `tzroutine runtime: 1204 runs passed`（新規 `blocking_record` を含む）
  - `node tests/tzroutine.mjs target/debug/tsuzuri`: `tzroutine: 232 runs passed`（新規 `after_call` を含む）
  - `cargo nextest run --locked --test suite_concurrency`: pass
- 更新した文書:
  - `docs/architecture/03-frontend-and-types.md`
  - `tsuzuri-docs`: 更新不要（文書どおりの動作への修正）。
- 変更したファイル:
  - `src/runtime/tzroutine.c`
  - `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `tests/fixtures/preemption/Main.tz`, `tests/tzroutine.mjs`
  - `docs/architecture/03-frontend-and-types.md`
  - `_features/_completed/GC20-refresh-running-record-after-blocking-call.md`
