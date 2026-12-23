# GB20: `Context` のハンドルが drop された後は、親を取り消しても期限が来ても `done` のチャンネルが閉じず、待っている tzroutine が終わらない

| 項目 | 内容 |
| --- | --- |
| ID | GB20 |
| 分類 | 不具合（並行処理。取り消しと期限の通知が届かない） |
| 優先度 | P2（`done` だけを関数から返すか、tzroutine に捕捉させると起きる。実行が終わらないか、デッドロックの報告で終わる。メモリ安全性の問題はなく、`Context` のハンドルを残せば避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | TZ07・TZ05・TZ03 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 要承認: D1（残っている `done` と `AfterFunc` にも取り消しと期限を届けるか、最後の `Context` のハンドルの drop で `done` を閉じるか、制限として文書に書くか） |
| 影響 | `Context.done` と `Context.after_func`。native の `-O0`・`-O3`・`--backend fast` と、`--wasm-feature jspi` の wasm32（`-O0`・`-O3`）で同じ |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`struct tzr_chan`、`tsuzuri_tz_chan_release`、`tsuzuri_tz_ctx_new`・`_done`・`_release`・`_after`・`_free_after`）, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `tests/fixtures/context/Main.tz`, `tests/features.mjs`, `tests/tzroutine_wasm.mjs`, `std/Context.tz`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// 子の `done` だけを返す。子のハンドルは、この関数の終わりで drop される
def watch :: ref Context -> Channel<unit> = \parent ->
    let child = Context.with_cancel parent
    Context.done child

def main :: unit -> i32 = \() ->
    let root = Context.background ()
    let parent = Context.with_cancel root
    let done = watch parent
    Context.cancel parent
    match Channel.recv done with
    | Maybe.Some _ -> 1
    | Maybe.None ->
        do! IO.puts "closed"
        0
```

- 実際の結果: 既定・`-O0`・`-O3`・`--backend fast` のどれでも、`done` が閉じず、デッドロックの報告で終わります（続く `E2005` の診断は省きました）。`watch` をやめて `child` を `main` に置くと、`closed` と出力します。

```text
$ tsuzuri run Main.tz
Tsuzuri runtime: all tzroutines are asleep - deadlock! (1 waiting: Channel.recv)
trap: assertion failed at ./Main.tz:11:11
```

- 期待する結果と根拠: `closed` と出力し、終了コード 0 で終わるはずです。
  - `spec/rules/TSK.md` の TSK-029: "Canceling a `Context` MUST close the `done` channel of it and of every descendant."
  - `docs/language/05-control-and-expressions.md` の「取り消しと ErrGroup（TZ07）」: 「`cancel` は自分と子孫の `done`（容量 0、何も送られない `Channel<unit>`）を閉じ、`err` を `Context.Canceled` にします。」「`after_func` は取り消しの後に関数を新しい tzroutine で 1 回呼びます（終わっていればすぐ）。」
  - 同じ節は、期限を止めるものとして境界の終わりだけを挙げています。「境界の終わりは、まだ発火していない期限と、呼ばれていない `after_func` の関数を止めます（TZ05 の規則）。」
  - `std/Context.tz` の `done`: "A handle of the channel that closes when the context ends (Go's `ctx.Done()`)"。閉じない例外は `Context.background` だけです。

  一方で `docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」は、「最後のハンドルの drop は期限を早めに止めます」と書いています。`done` や `AfterFunc` が残っているときの結果はどの文書にもないので、D1 で決めます。

- 原因（行番号は HEAD `53d32133` の `src/runtime/tzroutine.c` のもの）: `Context` の記録（`struct tzr_ctx`）は、外にある `done` のハンドルを数えていません。
  - `tsuzuri_tz_ctx_done`（7257〜7261 行）は、チャンネルの参照を 1 つ増やすだけです。
  - `Context` の最後のハンドルが drop されると、`tsuzuri_tz_ctx_release`（7270〜7280 行）は、`handles` が 0 になったので期限のタイマーを止めます。続いて `tzr_ctx_unref`（6972〜6987 行）が、記録を親の子の一覧から外し、`done` を閉じずに解放します。この後は、親の取り消しも期限も `done` に届きません。
  - `AfterFunc` は記録の参照を持つ（`tsuzuri_tz_ctx_after` の 7293 行）ので、親の取り消しは届きます。しかし `handles` には数えられないので、自分の期限は止まります。

- 同じ原因のほかの形（どれも native の既定・`-O0`・`-O3`・`--backend fast` で同じ結果。wasm32 では、1 つ目と 3 つ目を確かめた）:
  - 一時的な値の `done`。`let done = Context.done (Context.with_timeout root (5 * Time.millisecond()))` の後の `Channel.recv done` は、5 ms 後に閉じるはずですが、同じデッドロックの報告になります。
  - `done` だけを捕捉したワーカー。次のプログラムは `started` と出力した後、終わらず、報告も出ません（`Ticker` が動いている間は、デッドロックと判定されません）。`let done = Context.done ctx` を `tzroutine { }` の中へ移すと `ctx` も捕捉されるので、20 ms の期限で終わります。

```text
def start :: ref Context -> unit = \parent ->
    let ctx = Context.with_timeout parent (20 * Time.millisecond())
    let done = Context.done ctx
    tzroutine {
        let ticker = Ticker.create (5 * Time.millisecond())
        let ticks = Ticker.channel ticker
        let mut running = true
        while running do
            select
            | recv _ from done -> running = false
            | recv _ from ticks -> ()
    }

def main :: unit -> i32 = \() ->
    let root = Context.background ()
    start root
    do! IO.puts "started"
    0
```

  - 期限のある `Context` の `AfterFunc`。次のプログラムは `called 1, not started false` のはずですが、`called 0, not started true` と出力します。期限ではなく親の取り消しで終わる場合は、呼ばれます。

```text
// `ctx` のハンドルは `register` の終わりで drop され、`AfterFunc` のハンドルだけが残る
def register :: ref Context -> own Channel<string> -> Context.AfterFunc = \parent out ->
    let ctx = Context.with_timeout parent (5 * Time.millisecond())
    Context.after_func ctx (Owned.function (\() -> Channel.send out "called"))

def main :: unit -> i32 = \() ->
    let root = Context.background ()
    let calls: Channel<string> = Channel.make 1
    let after = register root (Channel.share calls)
    Time.sleep (100 * Time.millisecond())
    do! IO.puts $"called {Channel.len calls}, not started {Context.stop_after after}"
    0
```

- 見つけ方: 親と子の `Context`、2 本のスレッド、タイマーのスレッド、境界の終わりを Lean 4 のモデルに写し、取り消し・`after_func`・`done`・各ハンドルの drop の列（1 本のスレッドに 2 個まで）の 3,328 通りについて、すべての実行順を調べました（2,524,600 状態）。解放した記録の使用や参照の漏れはありませんでした。`done` を待つ側が止まったままになる終わり方が、子に期限がある場合に 153 個、期限のない子の親を取り消した場合に 36 個ありました。D1 の既定案の規則では、どちらも 0 個になり、解放した記録の使用・参照の漏れ・残ったタイマーもありません（3,263,452 状態）。ハンドルの数だけを取り出した最小のモデルは、[GB20-appendix-model.md](GB20-appendix-model.md) にあります。

## 決定事項

- **D1**（既定案）: `done` のチャンネルのハンドルと `AfterFunc` のハンドルも、`Context` のハンドルと同じように数える。期限を早めに止めて記録を解放するのは、3 種類のハンドルがすべて drop されたときだけにする。Go の `ctx.Done()` と同じ動作になり、「期待する結果と根拠」に引用した仕様と `std` の文が、そのまま正しくなる。
  - 別の案 1: `Context` の最後のハンドルの drop で `done` を閉じる。待ち続けることはなくなるが、`with_timeout` の `done` が期限より前に閉じ、期限が来た場合と区別できない。`tests/fixtures/context/Main.tz` の `release_order`（ハンドルがなくなった後の `done` は `Channel.Empty`）も変わる。
  - 別の案 2: 動作を変えず、`done` を使う間は `Context` のハンドルを残すことを、仕様と `tsuzuri-docs` に書く。TSK-029 の "every descendant" も弱める。報告なしに終わらないプログラムは残る。

## 進め方

1. `src/runtime/tzroutine.c` を次のように変えます（この変更をランタイムの複製に当て、手順 2 の C のテスト 2 件が、直す前は失敗し、直した後は `-O0`・`-O3`・ThreadSanitizer・AddressSanitizer で通ることと、「現状」のプログラムが native の `-O0` と `-O3` で期待どおりに動くことを確かめました。`--backend fast` と wasm32 では試していません）。
   - `struct tzr_chan` の `reserved` の 1 語を、`struct tzr_ctx *context` にする。`tsuzuri_tz_ctx_new` が `done` のチャンネルにだけ設定し、ほかのチャンネルでは `NULL` のままにする（`tsuzuri_tz_chan_init` がヘッダーを 0 で埋める）。ヘッダーは 128 バイトのままである。
   - `tsuzuri_tz_ctx_done`: チャンネルの参照が 1（記録自身の分だけ）から増えたときに、`tsuzuri_tz_ctx_share(ctx)` を呼ぶ。外にある `done` のハンドルは、いくつあっても、まとめて 1 つのハンドルとして数える。
   - `tsuzuri_tz_chan_release`: 参照が 2 から 1 に減り、`context` があれば、`tsuzuri_tz_ctx_release(context)` を呼んで 0 を返す。チャンネルのブロックは、記録の解放が `ctx->release` で解放する。**`context` は、参照を減らす前に読む**。減らした後は、別のスレッドがチャンネルを解放していることがある。`TZR_SINGLE` のビルドには `Context` がないので、今のコードを残す。
   - `tsuzuri_tz_ctx_release`: 「`handles` を減らし、0 なら期限を止める」部分を別の関数（例: `tzr_ctx_unuse`）に分ける。`tsuzuri_tz_ctx_after` は `refs` に加えて `handles` も増やし、`tsuzuri_tz_ctx_free_after` は `tzr_ctx_after_unpin` の前に `tzr_ctx_unuse(after->ctx)` を呼ぶ。`refs` を減らす場所は `tzr_ctx_after_unpin` のままにする（取り消しが `AfterFunc` の記録を使っていることがある）。

   期限を早めに止める処理を消すだけでは直りません。期限のない子は最後の参照で親の一覧から外れるので、再現プログラムの取り消しは届かないままです（付録の `no_stop_is_not_enough`）。

2. 回帰テストを足します。
   - `tests/tzroutine_runtime.c` と `tests/tzroutine_runtime.mjs` の `cases`: 次の 2 件。
     - `context_users`: `Context` のハンドルを先に drop し、期限と親の取り消しが `done` を閉じること、期限が `AfterFunc` を呼ぶことを確かめる。1 時間の期限では、`done` 2 つと `AfterFunc` 1 つの最後の drop で `pending_timers()` が 1 から 0 になり、`ctx_blocks` も減ることを確かめる。
     - `context_done_race`: 0〜0.2 ms の期限の発火と親の取り消しに重ねて、`done` のハンドルを別の tzroutine で drop する（2,000 回）。
   - `tests/fixtures/context/Main.tz` と、`tests/features.mjs`・`tests/tzroutine_wasm.mjs` の `context`: 再現プログラム、一時的な値の `done`、期限で終わるワーカー（`Ticker` の回数に上限を付け、直す前も終わるようにする）、期限で呼ばれる `AfterFunc` を、`export def` にして足す。

3. 文書を直します。`docs/architecture/03-frontend-and-types.md` の「最後のハンドルの drop」に、`done` と `AfterFunc` のハンドルも数えることを書きます。`docs/language/05-control-and-expressions.md` の「取り消しと ErrGroup（TZ07）」と `std/Context.tz` の `done`・`after_func` には、「`Context` のハンドルが先になくなっても届く」と 1 文ずつ足します。`tsuzuri-docs/docs/stdlib/sync/context.md` は、ハンドルの破棄でタイマーを手放せるという説明（77 行目）に、「`done` と `AfterFunc` のハンドルも残っていなければ」と加えます。その後で `node scripts/gen-docs.mjs` を実行します。

4. ふつうのチャンネルで増える処理は、ハンドルの drop ごとの読み出し 1 回と比較 1 回だけです。`send`・`recv`・`select` の経路は変わりません。`Context` のハンドルより長く残る `done` があると、期限のタイマーは期限か境界の終わりまで残ります。

## 受け入れ条件

- [ ] `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると、`closed` と出力して終了コード 0 で終わる。
- [ ] 「同じ原因のほかの形」の `start` のプログラムが、`started` と出力した後、期限が来ると終わる（`TSUZURI_MAXPROCS` が 1 と 4）。
- [ ] 一時的な値の `done` は期限の後に閉じ、`register` のプログラムは `called 1, not started false` と出力する。`node tests/features.mjs target/debug/tsuzuri context` が、足した `export def` を含めて通る。
- [ ] `--wasm-feature jspi` の wasm32 でも、足した `export def` が native と同じ値を返す（`node tests/tzroutine_wasm.mjs target/debug/tsuzuri`）。
- [ ] `context_users` と `context_done_race` を含む `node tests/tzroutine_runtime.mjs` が、`TSUZURI_TSAN=1` と `TSUZURI_ASAN=1` を付けても通る。
- [ ] だれも `done` を持たないときの早い停止が残る。`tests/tzroutine_runtime.c` の `test_context_deadline` の「`distant` の drop の直後に `pending_timers() == 0`」と、`context` の `release_order` を変えずに通す。
- [ ] `cargo nextest run --locked --test suite_concurrency context::`、`node tests/tzroutine.mjs target/debug/tsuzuri`、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- `Timer`・`Ticker`・タイマーの `AfterFunc` の drop。仕様が「`Drop` で止めてランタイムレコードを解放します」と決めている。
- 境界の終わりが、発火していない期限と、呼ばれていない `after_func` の関数を止める規則。
