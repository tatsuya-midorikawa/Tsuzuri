# GB93: `TensorCodec.decode_text` が TSV の行頭の空のフィールドをエラーにせずに捨て、値が左の列へずれる

| 項目 | 内容 |
| --- | --- |
| ID | GB93 |
| 分類 | 不具合（標準ライブラリ。不正な入力の検査の漏れ） |
| 優先度 | P2（1 列目が空の TSV を読むと、エラーにならずに別の列の値になる。空のセルのない表では起きない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | NC11 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおりにエラーを返す修正で、文書の約束を変えない） |
| 影響 | `tsv ()` か、空白の文字だけの `delimiter` を使う `TensorCodec.decode_text` と `TensorIO.load_text`。native の `-O0`・`-O3` と `--backend fast` で同じ結果になる（wasm32 は確かめていない） |
| 主な影響ファイル | `std/TensorCodec.tz`（`decode_text`）, `tests/tensor_codec.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）。同じ表を、カンマ区切りとタブ区切りで読みます。

```text
def show :: own string -> own Result<Tensor<i64>, TensorCodec.Error> -> string = \name result ->
    match result with
    | Ok table ->
        let window = Tensor.view (ref table)
        $"{name}: Ok {Tensor.shape (ref window)} {Tensor.as_array (ref table)}"
    | Error error -> $"{name}: {error}"

def main :: unit -> i32 = \() ->
    // どの行も 1 列目が空
    do! IO.puts (show "csv 1" (TensorCodec.decode_text (TensorCodec.csv ()) u8",2\n,4\n"))
    do! IO.puts (show "tsv 1" (TensorCodec.decode_text (TensorCodec.tsv ()) u8"\t2\n\t4\n"))
    // 3 列の表の 2 行目に、フィールドが 4 つある
    do! IO.puts (show "csv 2" (TensorCodec.decode_text (TensorCodec.csv ()) u8"1,2,3\n,4,5,6\n"))
    do! IO.puts (show "tsv 2" (TensorCodec.decode_text (TensorCodec.tsv ()) u8"1\t2\t3\n\t4\t5\t6\n"))
    // 1 行目だけ、1 列目が空
    do! IO.puts (show "csv 3" (TensorCodec.decode_text (TensorCodec.csv ()) u8",2\n3,4\n"))
    do! IO.puts (show "tsv 3" (TensorCodec.decode_text (TensorCodec.tsv ()) u8"\t2\n3\t4\n"))
    0
```

- 実際の結果（`tsuzuri run Main.tz`）:

```text
csv 1: line 1: a field is not a value of the element type
tsv 1: Ok [2, 1] [2, 4]
csv 2: line 2: a field is not a value of the element type
tsv 2: Ok [2, 3] [1, 2, 3, 4, 5, 6]
csv 3: line 1: a field is not a value of the element type
tsv 3: line 2: expected 1 fields, found 2
```

`tsv 1` は 2 列の表を 1 列として、`tsv 2` は 4 つのフィールドがある行を 3 列として受理します。`tsv 3` はエラーになりますが、報告する 2 行目は正しい行です。行の途中と行末の空のフィールド（`1\t\t3`、`5\t`）は、TSV でも 1 行目のエラーになります。

- 期待する結果と根拠: `tsv` の 3 つも、`csv` と同じ行番号の `CsvParseError` になるはずです。`docs/language/05-control-and-expressions.md` の「TensorCodec / TensorIO」は「列の数が違う行、空のフィールド、値でないフィールドは `CsvParseError (行番号, 理由)`（行番号は 1 始まり）」と定めています。同じ段落の「フィールドの前後の空白は無視し」は、フィールドを分けた後の話で、`tsv ()` のタブは区切り文字です。

- 原因（行番号は HEAD `53d32133` のもの）: `std/TensorCodec.tz` の `decode_text` は、空行を見分けるために、行頭の空白の並びを `cursor` で飛ばします（2001〜2004 行）。その `cursor` を、最初のフィールドの始まりにも使います（2009 行）。`is_blank`（1945 行）はタブを空白に含むので、`tsv ()` では行頭の区切り文字まで飛ばされ、その後でフィールドを数えます。

- 同じ原因のほかの形: 次の 3 つも、形 `[1, 1]` の `[5]` として受理します。
  - `tsv ()` の `" \t5\n"`（区切りのタブの前に空白がある）
  - 区切り文字が空白 1 つ（`delimiter: u8" "`）の `" 5\n"`
  - 区切り文字が空白 2 つ（`delimiter: u8"  "`）の `"  5\n"`

- 見つけ方: 1 行の読み取りを Lean 4 で書き、`1`・タブ・空白・カンマ・`#`・CR の 6 文字を 6 個まで並べた 55,987 行を、区切り文字ごとに、仕様から書いた分割と比べました。カンマと、`delimiter` が空の形に違いはありませんでした。タブでは、行頭の空白の並びにタブがある 2,062 行で違いました（空白とタブだけの行は「対象外」で扱います）。反例だけを取り出したモデルは [GB93-appendix-model.md](GB93-appendix-model.md) にあります。

## 進め方

1. `decode_text` で、飛ばした後の `cursor` は「空行か」の判定（2005 行の `cursor < stop`）だけに使います。空行でなければ、`options.delimiter.length > 0` のとき、フィールドのループ（2007 行）の前に `cursor` を `start` へ戻します。空のフィールドは `parse_field` が値にできないので、その行のエラーになります。`delimiter` が空のときは、空白の並びが区切りなので、今のまま飛ばした位置から読みます。フィールドの前後の空白は `parse_field`（1949 行）が除くので、`" 5 \t 6 "` は今と同じ値になります【推定】。
2. `tests/tensor_codec.rs` の `tables_of_text_of_numpy_decode` にある `csv errors and forms` に、再現プログラムの `tsv` の 3 つと、受け入れ条件の受理される形を足します。
3. 仕様は直した後の動作のとおりなので、`docs/language/` と `tsuzuri-docs` は変えません。

## 受け入れ条件

- [ ] `Main.tz` の `tsv 1`・`tsv 2`・`tsv 3` が、それぞれ `csv 1`・`csv 2`・`csv 3` と同じ行番号と理由のエラーになる（`-O0`・`-O3`・`--backend fast`）。
- [ ] 「同じ原因のほかの形」の 3 つが、どれも 1 行目の `CsvParseError` になる。
- [ ] 次の入力は、今と同じように受理される。`tsv ()` の `" 5 \t 6 \r\n"`、`csv ()` の `" 5, 6 \n"`、`delimiter` が空の `"  5 6 \n"` が、どれも形 `[1, 2]` の `[5, 6]` になる。
- [ ] `cargo nextest run --locked --test suite_numeric tensor_codec::` が通る。

## 対象外

- 空白とタブだけの行。`tsv ()` は `1\t2\n\t\n3\t4\n` の 2 行目を飛ばす。仕様の「空行を飛ばします」と「空のフィールド」のどちらにも読めるので、今の動作を変えない。
