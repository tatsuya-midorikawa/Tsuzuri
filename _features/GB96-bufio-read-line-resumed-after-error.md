# GB96: `BufIo.read_line` をタイムアウトなどのエラーの後に呼び直すと、行末の `\r` が残ることと、改行のない最後の行が `Ok false` になることがある

| 項目 | 内容 |
| --- | --- |
| ID | GB96 |
| 分類 | 不具合（標準ライブラリ。行の区切りの判定が、今回の呼び出しで読んだバイトだけを見る） |
| 優先度 | P2（エラーが行の特定の位置で起き、プログラムが呼び直したときだけ、行の内容か結果が誤る。相手の送信のタイミングで結果が変わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | E24 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（今の約束をエラーの後にも成り立たせる修正。仕様が書いていない「途中の行の続け方」を明記する） |
| 影響 | `BufIo.read_line`。すべてのターゲットと最適化レベル（`std/BufIo.tz` の処理で、ストリームの種類によらない） |
| 主な影響ファイル | `std/BufIo.tz`（`BufReader`、`reader_cap`、`read_line`）, `tests/buf_io.rs`, `docs/language/02-io-trap-debug-test.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）。ソケットのタイムアウトの代わりに、決まった位置で 1 回だけエラーを返すストリームを使います。

```text
// 読み込みを 1 回ごとに台本どおりに返すストリーム。空の配列は、1 回だけ起きるエラーを表す
record Script { parts: [[ubyte]], next: i64 }

instance ByteStream.ByteRead<Script> {
    fn read_into buffer script =
        if script.next >= script.parts.length then Result.Ok 0
        else
            let part = Array.copy (ref script.parts[script.next])
            script.next = script.next + 1
            if part.length == 0 then Result.Error (Os.Error { kind: Os.Interrupted, code: 4i32 })
            else
                Array.blit 0 0 part.length (ref part) buffer
                Result.Ok part.length
}

// すべての行を読む。エラーのときは、同じ `line` で呼び直す
def lines :: own i64 -> own [[ubyte]] -> string = \max parts ->
    let mut reader = BufIo.reader_cap 64 (Script { parts: parts, next: 0 })
    let mut line: Vec<ubyte> = Vec.empty()
    let mut shown = ""
    let mut more = true
    while more do
        match BufIo.read_line max (ref mut line) (ref mut reader) with
        | Result.Ok true ->
            shown = shown + $"{Vec.to_array (Vec.clone (ref line))} "
            Vec.clear_mut (ref mut line)
        | Result.Ok false -> more = false
        | Result.Error _ -> shown = shown + "error "
    shown + $"left {Vec.to_array line}"

def main :: unit -> i32 = \() ->
    do! IO.puts (lines 100 ["abc\r"B, "\nx\r\n"B])
    do! IO.puts (lines 100 ["abc\r"B, [], "\nx\r\n"B])
    do! IO.puts (lines 4 ["abc\r\nx\r\n"B])
    do! IO.puts (lines 100 ["abc"B])
    do! IO.puts (lines 100 ["abc"B, []])
    0
```

- 実際の結果: `-O0`・`-O3`・`--backend fast` のどれでも同じです（97・98・99 は `abc`、120 は `x`、13 は `\r`）。

```text
$ tsuzuri run Main.tz
[97, 98, 99] [120] left []
error [97, 98, 99, 13] [120] left []
error [97, 98, 99, 13] [120] left []
[97, 98, 99] left []
error left [97, 98, 99]
```

| 出力の行 | 読み込みの列 | 期待する結果 | 実際 |
| --- | --- | --- | --- |
| 1 | `abc\r`、`\nx\r\n` | `abc`、`x` | 期待どおり |
| 2 | `abc\r`、エラー、`\nx\r\n` | エラー、`abc`、`x` | `abc\r` になる |
| 3 | `abc\r\nx\r\n`、`max_bytes` が 4 | `LimitExceeded`、`abc`、`x` | `abc\r` になる |
| 4 | `abc`、終端 | `abc` | 期待どおり |
| 5 | `abc`、エラー、終端 | エラー、`abc` | `Ok false` が返り、`abc` は行として返らない |

`BufIo.tcp_with_timeout (Maybe.Some 100)` のソケットでも、相手が `abc\r` を送り、300 ミリ秒後に `\n` を送ると、2 行目と同じ結果になることを確かめました。

- 期待する結果と根拠: `docs/language/02-io-trap-debug-test.md` の「バッファ付きストリーム I/O（BufIo・ByteStream）」は、`read_line` について「チャンク境界を跨ぐ `\r\n` を末尾から除去し、空行・改行なしの最終行を含む行読み取り成功時は `Ok true`、直ちの EOF では `Ok false` を返します」と書いています。読んだバイトは `reader` から消費されて `output` だけに残るので、`read_line` で続きを読む方法は、同じ `output` で呼び直すことだけです。仕様は、エラーの後の `output` の内容と呼び直しについて何も書いていません。

- 原因（行番号は HEAD `53d32133` のもの）: `std/BufIo.tz` の `read_line`（456〜468 行）は、`read_until` が返した `count`、つまり今回の呼び出しで追記したバイト数だけで判定します。
  - 465 行の `count >= 2 && …[end_index - 1] == 13uy`: `\r` を前の呼び出しが追記していると、`count` は 1 で、`\n` だけが除かれます。
  - 460 行の `Result.Ok 0 -> Result.Ok false`: 前の呼び出しが行の前半を追記していても、直ちの EOF と判定します。

  `count >= 2` の条件を外すだけでは直りません。最初の呼び出しより前から `output` にある `\r` は、利用者のデータなので除けません（`tests/buf_io.rs` の 322〜326 行がこれを確かめています）。
- 見つけ方: `std/BufIo.tz` の読み取りの関数と、仕様から書いた動作を Lean 4 で書いて比べました。エラーのない 1,068,118 回の呼び出しに違いはなく、エラーの後に 1 回呼び直す 320,054 通りでは、`read_until` に違いはなく、`read_line` だけに違いがありました。反例の核と、直した規則の確認は [GB96-appendix-model.md](GB96-appendix-model.md) にあります。

## 進め方

1. `BufReader` に、エラーで終わった `read_line` の記録として、今の行に追記したバイト数 `partial: i64` と、そのときの `output` の長さ `partial_end: i64` を足します（`reader_cap` は、どちらも `0` で作ります。レコードはオペークなので、利用者のコードは変わりません）。`read_line` を次の規則に変えます。
   - 初めに `before` を決めます。`output` の長さが `source.partial_end` と等しければ `source.partial`、違えば（利用者が `output` を空にしたか、行の前の長さに戻した）`0` です。長さが `partial` 以上かどうかだけで決めると、`[65, 13]` の後に `b` を追記してエラーになり、利用者が長さを 2 に戻したとき、続きの `\n` で利用者の `\r` まで除いてしまいます。
   - `read_until` がエラーなら、`source.partial` を「`before` + 今回追記したバイト数」、`source.partial_end` を今の `output` の長さにして、エラーを返します。
   - 成功なら、`source.partial` を `0` に戻し、`before + count` を行のバイト数として、460 行の `0` の判定と 465 行の `>= 2` の判定に使います。`count` が `0` で `before` が正のとき（改行のない最後の行）は、`output` を変えずに `Ok true` を返します。

   同じ規則を利用者のコードの関数として書いて再現プログラムで実行すると、`-O0` と `-O3` で、5 行とも表の「期待する結果」になり、長さを戻した上の例は `[65, 13]` のままでした。`std/BufIo.tz` への変更は試していません。
2. 仕様の「上限付きデリミタ走査と改行処理」と、`read_until`・`read_line` の `///` に、次の 2 点を書きます。`node scripts/gen-docs.mjs` を実行し、`tsuzuri-docs` の `buf-io.md` も同じ内容に直します。
   - エラー（`IoError`・`LimitExceeded`）のとき、読んだバイトは `output` に追記されている。
   - `read_line` は、間にほかの読み取りを挟まず、同じ `output` で呼び直すと、行の続きを読む。`Vec.clear_mut` は、行が返った後だけに呼ぶ。
3. `tests/buf_io.rs` の `read_until and read_line: …` のテスト（308 行から）に、再現プログラムの 5 つの列を、`reader_cap` の容量 1・2・64 で足します。エラーの後に `output` を空にしてから呼び直す場合（空にした後のバイトだけが返る）と、行の前の長さに戻してから呼び直す場合も足します。

## 受け入れ条件

- [ ] 再現プログラムの出力が、`-O0`・`-O3`・`--backend fast` で次のとおりになる。

```text
[97, 98, 99] [120] left []
error [97, 98, 99] [120] left []
error [97, 98, 99] [120] left []
[97, 98, 99] left []
error [97, 98, 99] left []
```

- [ ] `output` が `[65, 13]` の状態で、`\n` だけのストリームに最初の `read_line` を呼ぶと、`output` は `[65, 13]` のままになる（今のテスト）。
- [ ] `output` が `[65, 13]` の状態で、`b`、エラー、`\n` の順に届くストリームを読み、エラーの後に `Vec.truncate_mut 2` で戻して呼び直すと、`output` は `[65, 13]` のままになる。
- [ ] エラーの後に `output` を空にして呼び直すと、空にした後に届いたバイトだけが行になる。
- [ ] `cargo nextest run --locked --test suite_stdlib buf_io::` が通る（`@no_alloc` の検査を含む）。

## 対象外

- `max_bytes` の数え方。今と同じく、呼び出しごとに数える。
- エラーの後に `read_byte`・`read_until` などで続きを読み、また `read_line` に戻る使い方。行のどこまでが `output` にあるかを、`BufReader` は知らない。
