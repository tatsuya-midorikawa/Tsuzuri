# GB20: `Context` のハンドルが drop された後は、親を取り消しても期限が来ても `done` のチャンネルが閉じず、待っている tzroutine が終わらない

| 項目 | 内容 |
| --- | --- |
| ID | GB20 |
| 分類 | 不具合（並行処理。取り消しと期限の通知が届かない） |
| 優先度 | P2（`done` だけを関数から返すか、tzroutine に捕捉させると起きる。実行が終わらないか、デッドロックの報告で終わる。メモリ安全性の問題はなく、`Context` のハンドルを残せば避けられる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | TZ07・TZ05・TZ03 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。残っている `done` と `AfterFunc` にも取り消しと期限を届ける。使っているハンドルは `Context` の側で数え、`done` の最後の drop だけがそれを知らせる。`Channel` の操作は今の命令数のままである |
| 影響 | `Context.done` と `Context.after_func`。native の `-O0`・`-O3`・`--backend fast` と、`--wasm-feature jspi` の wasm32（`-O0`・`-O3`）で同じ |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`struct tzr_chan`、`struct tzr_ctx`、`tzr_ctx_unref`・`_disarm`・`_after_unpin`・`_cancel`、`tsuzuri_tz_ctx_new`・`_share`・`_release`・`_after`・`_free_after`、`tsuzuri_tz_chan_unused`（新規））, `src/llvm_channel.rs`（`channel_release`）, `src/llvm.rs`（`ConcurrencyTraits`）, `src/llvm_tzroutine_stack.rs`, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `tests/fixtures/context/Main.tz`, `tests/features.mjs`, `tests/tzroutine_wasm.mjs`, `std/Context.tz`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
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

- **D1**（既定案）: 期限を止めて記録を解放するのは、`Context`・`done`・`AfterFunc` のハンドルがすべて drop されたときだけにする。Go の `ctx.Done()` と同じ動作になり、「期待する結果と根拠」に引用した仕様と `std` の文が、そのまま正しくなる。`done` が残っているかどうかは `Context` の側で覚え、`Context` が先に離れた `done` の最後の drop だけが、それを知らせる。`Channel` の操作は 1 命令も増えない。
  - 性能（macOS arm64、`-O3`、1 回の命令数。「数える案」は採らない案 1）:

    | 操作 | 今 | 数える案 | D1 |
    | --- | ---: | ---: | ---: |
    | `Channel` のハンドルの複製と drop | 17 | 22 | 17 |
    | `Channel` の作成と最後の drop（割り当てを含む） | 257 | 262 | 257 |
    | `send` と `recv` | 268 | 268 | 268 |
    | `Context` のハンドルの複製と drop | 33 | 33 | 16 |
    | `Context.done` と drop | 27 | 62 | 27 |
    | `with_cancel` と drop | 705 | 706 | 687 |
    | `with_cancel`・`done`・`cancel`・drop | 1,177 | 1,213 | 955 |
    | `with_timeout` と drop | 1,372 | 1,373 | 1,365 |
    | `after_func` と drop | 1,568 | 1,579 | 1,554 |

  - 避けられない費用: `Context` を使うプログラムの実行ファイルの `__text` が 184 B 増える（`-O3` で 40,992 B から 41,176 B。`--wasm-feature jspi` の wasm32 は 340 B）。`Context` を使わないプログラムは 264 B 減る。
  - 採らない案 1: `done` のハンドルの数が 1 と 2 の間を変わるたびに、`Context` のハンドルを増減する。直る範囲は同じだが、すべての `Channel` の drop が `context` を調べ、`Context.done` と drop の命令数が 2 倍を超える。
  - 採らない案 2: `Context` の最後のハンドルの drop で `done` を閉じる。待ち続けることはなくなるが、`with_timeout` の `done` が期限より前に閉じ、期限が来た場合と区別できない。`tests/fixtures/context/Main.tz` の `release_order`（ハンドルがなくなった後の `done` は `Channel.Empty`）も変わる。
  - 採らない案 3: 動作を変えず、`done` を使う間は `Context` のハンドルを残すことを、仕様と `tsuzuri-docs` に書く。TSK-029 の "every descendant" も弱める。報告なしに終わらないプログラムは残る。

## 進め方

1. `src/runtime/tzroutine.c` とコード生成を、次のように変えます。
   - **数え方**: `done` のチャンネルの参照は、`Context` と `AfterFunc` のハンドル全体で 1 つと、`Context.done` が作ったハンドルの数にします。`ctx->handles` は、`Context` と `AfterFunc` のハンドルの数にします。`ctx->refs` は、これらのハンドル全体で 1 つと、生きている子と、発火していない期限のタイマーの数にします。`tsuzuri_tz_ctx_share`（7263 行）が増やすのは `handles` だけになります。
   - **`Context` と `AfterFunc` の最後の drop**（`tsuzuri_tz_ctx_release`・`tsuzuri_tz_ctx_free_after`）:
     - `done->refs` が 1 なら、外に `done` はないので、今と同じように期限を止めて記録を手放します。
     - 外に `done` があり、`Context` がまだ終わっていなければ、`done` の全体の 1 つだけを手放します。記録と期限のタイマーは残り、親の取り消しも期限も `done` を閉じます。
     - 外に `done` があり、`Context` がもう終わっていれば、`tzr_ctx_lock` を 1 度取って取り消しの処理が終わるのを待ち、`ctx->done` と `done->context` を `NULL` にして、記録だけを先に解放します。`done` のブロックは、残りのハンドルがふつうのチャンネルと同じように解放します。
   - **`done` の最後の drop**: `struct tzr_chan`（4382 行）の `reserved` の 2 語を、`void *context` と `void (*unused)(void *)` にします。`tsuzuri_tz_ctx_new` が `done` のチャンネルにだけ設定し、ほかのチャンネルでは `NULL` のままです（`tsuzuri_tz_chan_init` がヘッダーを 0 で埋めます）。ヘッダーは 128 バイトのままです。`src/llvm_channel.rs` の `channel_release`（187 行）は、プログラムが `Context.done` を使い、要素の型が `unit` のときだけ、最後のハンドルの分岐の中で `context` を読みます。`NULL` でなければ、`tz.free` の代わりに `tsuzuri_tz_chan_unused` を呼びます。この関数が期限を止め、記録とチャンネルを解放します。それ以外のプログラムとチャンネルの drop の IR は変わりません。
   - **`context` の位置**: コード生成が読むので、`_Alignas(8)` で 112 バイト目に置き、静的アサーションで確かめます。
   - **守る条件**: `armed` が 1 の間は、期限のタイマーの参照が `ctx->refs` に含まれていなければなりません。`armed` は、最後の参照を手放す前に、`tzr_ctx_lock` の中で 0 にします。この条件を破っても、ThreadSanitizer と AddressSanitizer のテストでは見つからないことがあります。
   - **命令数を減らす変更**: 期限のない `Context` の drop は `tzr_ctx_lock` を取りません。`tzr_ctx_cancel`（7009 行）は、子のない `Context` の取り消しで、子をたどるためのスタックを割り当てません。

   期限を早めに止める処理を消すだけでは直りません。期限のない子は最後の参照で親の一覧から外れるので、再現プログラムの取り消しは届かないままです（付録の `no_stop_is_not_enough`）。

   この設計の試作では、手順 2 の C のテスト 2 件が、直す前は失敗し、直した後は `-O0`・`-O3`・ThreadSanitizer・AddressSanitizer で通りました。「現状」の 4 つのプログラムは、native の `-O0`・`-O3`・`--backend fast` で期待どおりに動き、足した fixture は jspi の wasm32 でも native と同じ値を返しました。Linux と Windows では確かめていません。

2. 回帰テストを足します。
   - `tests/tzroutine_runtime.c` と `tests/tzroutine_runtime.mjs` の `cases`: 次の 2 件。
     - `context_users`: `Context` のハンドルを先に drop し、期限と親の取り消しが `done` を閉じること、期限が `AfterFunc` を呼ぶことを確かめる。1 時間の期限では、`done` 2 つと `AfterFunc` 1 つの最後の drop で `pending_timers()` が 1 から 0 になり、`ctx_blocks` も減ることを確かめる。
     - `context_done_race`: 0〜0.2 ms の期限の発火と親の取り消しに重ねて、`done` のハンドルを別の tzroutine で drop する（2,000 回）。
   - `tests/fixtures/context/Main.tz` と、`tests/features.mjs`・`tests/tzroutine_wasm.mjs` の `context`: 再現プログラム、一時的な値の `done`、期限で終わるワーカー（`Ticker` の回数に上限を付け、直す前も終わるようにする）、期限で呼ばれる `AfterFunc` を、`export def` にして足す。

3. 文書を直します。`docs/architecture/03-frontend-and-types.md` の「最後のハンドルの drop」に、`done` と `AfterFunc` のハンドルも数えることを書きます。`docs/language/05-control-and-expressions.md` の「取り消しと ErrGroup（TZ07）」と `std/Context.tz` の `done`・`after_func` には、「`Context` のハンドルが先になくなっても届く」と 1 文ずつ足します。`tsuzuri-docs/docs/stdlib/sync/context.md` は、ハンドルの破棄でタイマーを手放せるという説明（77 行目）に、「`done` と `AfterFunc` のハンドルも残っていなければ」と加えます。その後で `node scripts/gen-docs.mjs` を実行します。

4. まだ終わっていない `Context` の `done` か `AfterFunc` が、`Context` のハンドルより長く残ると、224 バイトの記録と期限のタイマーも残ります。残るのは、取り消し、期限、最後のハンドルの drop、境界の終わりのうち、最も早いものまでです。取り消しと期限を届けるために要る記録なので、減らせません。

## 受け入れ条件

- [ ] `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると、`closed` と出力して終了コード 0 で終わる。
- [ ] 「同じ原因のほかの形」の `start` のプログラムが、`started` と出力した後、期限が来ると終わる（`TSUZURI_MAXPROCS` が 1 と 4）。
- [ ] 一時的な値の `done` は期限の後に閉じ、`register` のプログラムは `called 1, not started false` と出力する。`node tests/features.mjs target/debug/tsuzuri context` が、足した `export def` を含めて通る。
- [ ] `--wasm-feature jspi` の wasm32 でも、足した `export def` が native と同じ値を返す（`node tests/tzroutine_wasm.mjs target/debug/tsuzuri`）。
- [ ] `context_users` と `context_done_race` を含む `node tests/tzroutine_runtime.mjs` が、`TSUZURI_TSAN=1` と `TSUZURI_ASAN=1` を付けても通る。
- [ ] だれも `done` を持たないときの早い停止が残る。`tests/tzroutine_runtime.c` の `test_context_deadline` の「`distant` の drop の直後に `pending_timers() == 0`」と、`context` の `release_order` を変えずに通す。
- [ ] D1 の表の 9 つの操作の命令数が、修正前を超えない。`src/runtime/tzroutine.c` を取り込んで `-O3` でコンパイルした C のプログラムで、`proc_pid_rusage` の `ri_instructions` を、修正前と交互に測った最小値で比べる。手元で 1 度確かめ、CI には入れない。
- [ ] `Context.done` を使わないプログラムの `Channel` の drop の IR が、修正前と同じである。
- [ ] `cargo nextest run --locked --test suite_concurrency context::`、`node tests/tzroutine.mjs target/debug/tsuzuri`、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- `Timer`・`Ticker`・タイマーの `AfterFunc` の drop。仕様が「`Drop` で止めてランタイムレコードを解放します」と決めている。
- 境界の終わりが、発火していない期限と、呼ばれていない `after_func` の関数を止める規則。
