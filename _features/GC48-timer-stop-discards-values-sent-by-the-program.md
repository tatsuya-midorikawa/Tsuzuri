# GC48: `Timer.stop` と `Timer.reset` が、プログラムがタイマーのチャンネルに送った値も捨てる

| 項目 | 内容 |
| --- | --- |
| ID | GC48 |
| 分類 | 不具合（値の消失。捨てる値の区別の不足） |
| 優先度 | P3（`Timer.channel`・`Ticker.channel` のチャンネルにプログラムも送るときだけ起きる。送った値がエラーなしに消える） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | TZ05・TZ03 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（実装と仕様の文を読み比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。D1 の既定案の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`Timer.stop` と `Timer.reset` は、タイマー自身が送った時刻だけを捨て、プログラムが送った値を残す。チャンネルの送受信の処理は変わらない |
| 影響 | `Timer.stop`・`Timer.reset`・`Ticker.stop`・`Ticker.reset`。native の `-O0`・`-O3`・`--backend fast` と、`--wasm-feature jspi` の wasm32 で同じ |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`struct tzr_timer`、`tzr_timer_offer`、`tzr_timer_discard`）, `tests/tzroutine_runtime.c`, `tests/fixtures/timers/Main.tz`, `tests/features.mjs`, `tests/tzroutine_wasm.mjs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def take :: ref Channel<i64> -> string = \ch ->
    match Channel.try_recv ch with
    | Channel.Item value -> $"received {value}"
    | Channel.Empty -> "empty"
    | Channel.Disconnected -> "closed"

// 1 時間のタイマーのチャンネルへ、プログラムが 7 を送る。タイマーはまだ何も送っていない
def main :: unit -> i32 = \() ->
    let timer = Timer.create (Time.hour())
    let wake = Timer.channel (ref timer)
    Channel.send wake 7
    do! IO.puts $"no stop: {take (ref wake)}"

    Channel.send wake 7
    ignore (Timer.stop timer)
    do! IO.puts $"stop: {take (ref wake)}"

    // もう止まっているので、2 回目の `stop` が捨てる時刻はない
    Channel.send wake 7
    ignore (Timer.stop timer)
    do! IO.puts $"stop again: {take (ref wake)}"

    Channel.send wake 7
    ignore (Timer.reset timer (Time.hour()))
    do! IO.puts $"reset: {take (ref wake)}"

    Channel.send wake 7
    ignore (Timer.stop timer)
    Channel.close wake
    do! IO.puts $"stop, close: {take (ref wake)}"
    0
```

- 実際の結果: 既定（`-O3`）・`-O0`・`-O0 --backend fast` のどれでも、`stop` と `reset` の後の 7 が消えます。

```text
$ tsuzuri run Main.tz
no stop: received 7
stop: empty
stop again: empty
reset: empty
stop, close: closed
```

- 期待する結果と根拠: 5 行とも `received 7` になるはずです。
  - `docs/language/05-control-and-expressions.md` の「タイマー」は、「`stop` と `reset` の後のチャンネルには、その前に送った時刻は残りません（Go 1.23 以降と同じ）。」と書いています。`std/Timer.tz` の `stop` の説明も "the channel holds no time sent before" です。どちらも、捨てるのは時刻だけです。
  - 同じ節の表では、`Timer.channel t` の型は `Channel<i64>` なので、プログラムも送れます。Go の `t.C` は受信専用で、この問題は起きません。
  - `spec/rules/TSK.md` の TSK-016 は "`Channel.recv` MUST return `None` only after the channel is closed and every item sent before the close has been received." と決めています。5 行目の後に `Channel.recv` を呼ぶと、7 を受け取らないまま `None` が返ります。

- 原因（行番号は HEAD `53d32133` のもの）: `src/runtime/tzroutine.c` の `tzr_timer_discard`（4983〜4998 行）は、チャンネルのバッファー（容量 1）の値を誰が送ったかを調べずに捨てます。`tsuzuri_tz_timer_stop`（5264 行）と `tsuzuri_tz_timer_reset`（5284 行）は、タイマーが時刻を送ったかどうかによらず、これを呼びます。

- 同じ原因のほかの形:
  - `Ticker.stop` と `Ticker.reset` も、同じように 7 を捨てます。
  - 7 がバッファーにあり、別の tzroutine が `Channel.send` で 8 を送ろうとして待つときに `Timer.stop` を呼ぶと、7 が消え、8 が受け取れます。`tests/tzroutine_runtime.c` の `timer_senders`（1392〜1424 行）は、この動作を正しいものとして確かめています。
  - 7 を送って `Timer.stop`、`Channel.close` の順に呼んだチャンネルを `for` で読むと、本体が 1 回も実行されません。

- 見つけ方: ランタイムの実装と仕様の文を読み比べ、上のプログラムを実行して確かめました。モデルは使っていません。

## 決定事項

- **D1**（既定案）: プログラムが送った値は残し、タイマー自身が送った時刻だけを捨てる。上の 3 つの文がそのまま正しくなり、チャンネルの送受信の速さも、受け付けるプログラムも変わらない。
  - 別の案 1: 今の動作を残し、`stop` と `reset` がチャンネルのすべての値を捨てることを、`docs/language/05-control-and-expressions.md`・`std/Timer.tz`・`std/Ticker.tz` に書き、TSK-016 に例外を足す。
  - 別の案 2: `Timer.channel` と `Ticker.channel` の型を、Go と同じ受信専用の `ReceiveOnly<i64>` にする。型に `Channel<i64>` と書いているプログラムがコンパイルできなくなる。

## 進め方

1. D1 の既定案では、`src/runtime/tzroutine.c` を次のように変えます。
   - `struct tzr_timer` に、最後に送れた時刻 `sent` と、それを直前の `stop`・`reset` より後に送ったかどうか `offered` を足します。プログラムは 0 も送れるので、`sent` の 0 を「まだ送っていない」の印にしません。
   - `tzr_timer_offer` はチャンネルの代わりにタイマーを受け取り、`tzr_chan_send` が `TZR_OK` を返したときだけ 2 つの欄を書きます。呼ぶのは `tzr_timers.lock` の中なので、ほかの同期は要りません。
   - `tzr_timer_discard` もタイマーを受け取り、`offered` を下ろします。下ろす前に立っていて、バッファーの値が `sent` と同じときだけ、今と同じく値を捨て、待つ送り手を 1 人入れます。それ以外では、バッファーにも送り手にも触りません。

   タイマーが送った時刻を受け取ったプログラムが、同じ値を送り返したときは、区別できないので捨てます。この値は「その前に送った時刻」です。
2. テスト: `tests/tzroutine_runtime.c` の `timer_senders` を、7、42 の順に受け取る内容に変え、プログラムが送った 0 が残ることと、タイマーの時刻が捨てられて待つ送り手が入ることを足します。`tests/fixtures/timers/Main.tz` に、再現プログラムと同じ順の操作をして、受け取った 7 の数を返す関数を足し、`tests/features.mjs` と `tests/tzroutine_wasm.mjs` の `timers` に同じ名前と値を書きます。
3. 文書: `docs/language/05-control-and-expressions.md` の「タイマー」の文に、プログラムが送った値は残ることを足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の `Timer` のページも同じように直します。

1 の修正を当てたコンパイラーでは、再現プログラムが 3 つの経路のどれでも、5 行とも `received 7` を出しました。「同じ原因のほかの形」では、`Ticker` でも 7 が残り、待つ送り手がいる形では 7、8 の順に受け取れ、`for` の本体は 1 回実行されます。`--wasm-feature jspi` の wasm32 でも 5 回とも 7 を受け取り、タイマーが自分で送った時刻は今と同じく捨てられます。
`tests/tzroutine_runtime.c` の `timer_channel`・`timer_stop`・`timer_senders`（変えたもの）・`ticker`・`ticker_drop` は、`-O3`・`-O0`・AddressSanitizer・ThreadSanitizer で、P が 1 個でも 4 個でも通りました。`tests/features.mjs` の `timers`（今ある関数だけ）も通りました。Linux と Windows では確かめていません。

## 受け入れ条件

- [ ] 再現プログラムが、既定・`-O0`・`-O0 --backend fast` で、5 行とも `received 7` を出す。
- [ ] 7 がバッファーにあり 8 が待つときに `Timer.stop` を呼ぶと、7、8 の順に受け取れる。
- [ ] `Ticker.stop` と `Ticker.reset` の後も、プログラムが送った 7 を受け取れる。
- [ ] `node tests/tzroutine_runtime.mjs` が、変えた `timer_senders` と、変えていない `timer_stop`・`ticker`（自分の時刻を捨てることを確かめる）を含めて通る。
- [ ] `node tests/features.mjs target/debug/tsuzuri timers` と `node tests/tzroutine_wasm.mjs target/debug/tsuzuri` が、足した関数を含めて通る。

## 対象外

- プログラムの値がバッファーにある間に期限が来ると、タイマーの時刻が送られずに消えること。容量 1 のチャンネルをプログラムと分け合う限り、避けられない。
- `Time.after` と `Time.tick`。止める操作がないので、この問題は起きない。
