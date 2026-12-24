# GC10: `Json.put_raw` が入れ子の上限 128 段を検査せず、`Json.parse` が読めない JSON を書いて `Ok` を返す

| 項目 | 内容 |
| --- | --- |
| ID | GC10 |
| 分類 | 不具合（標準ライブラリ。上限の検査がない） |
| 優先度 | P3（入れ子が 128 段を超える値を書いたときだけ起きる。メモリ安全性の問題はない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | D08 |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（標準ライブラリの直列化のコードを読んで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様に書かれた `TooDeep` の検査を足す修正） |
| 影響 | `Json.put_raw`。すべてのバックエンド（std のコードの誤り） |
| 主な影響ファイル | `std/Json.tz`（`put_raw`）, `tests/json.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）。配列を 127 段か 128 段開き、その中に値を書いてからすべて閉じます。

```text
def finished :: own Result<Json.Writer, Json.Error> -> own i64 -> string = \start opened ->
    let mut state = start
    for _i in 0 ..< opened do state = Result.bind Json.close_array state
    match Result.bind Json.finish state with
    | Error error -> $"{error}"
    | Ok text ->
        match Json.parse (ref text) with
        | Ok _ -> $"{text.length} bytes, parse: Ok"
        | Error error -> $"{text.length} bytes, parse: {error}"

def opened :: own i64 -> Result<Json.Writer, Json.Error> = \count ->
    let mut state: Result<Json.Writer, Json.Error> = Ok (Json.writer ())
    for _i in 0 ..< count do state = Result.bind Json.open_array state
    state

def main :: unit -> i32 = \() ->
    let empty = Json.Items []
    do! IO.puts ("127 + put_raw []:  " + finished (Result.bind (Json.put_raw (ref empty)) (opened 127)) 127)
    do! IO.puts ("128 + put_raw true: " + finished (Result.bind (Json.put_raw (ref (Json.Bool true))) (opened 128)) 128)
    do! IO.puts ("128 + open_array:  " + finished (Result.bind Json.open_array (opened 128)) 129)
    do! IO.puts ("128 + put_raw []:  " + finished (Result.bind (Json.put_raw (ref empty)) (opened 128)) 128)
    0
```

- 実際の結果: `-O0`・`-O3`・`--backend fast` で同じでした。wasm32 では確かめていません。

```text
$ tsuzuri run Main.tz
127 + put_raw []:  256 bytes, parse: Ok
128 + put_raw true: 260 bytes, parse: Ok
128 + open_array:  json: nesting deeper than 128 at byte 128
128 + put_raw []:  258 bytes, parse: json: nesting deeper than 128 at byte 128
```

- 期待する結果と根拠: 129 段目を作る 4 行目も、3 行目と同じ `nesting deeper than 128 at byte 128` になるはずです。`docs/language/05-control-and-expressions.md` の「Json」は、「`Json.writer` と `open_object`／`write_key`／`write_text`／`finish` などは、`,`・`:` を補いながら入れ子と順序を検査する逐次シリアライザ（ライタ）で、誤りは出力のバイト数を位置とする `Syntax`／`UnexpectedEnd`／`TooDeep` です。」と書き、`put_raw` を例外にしていません。
- 原因（行番号は HEAD `53d32133` のもの）: 段数の検査 `Vec.len (ref writer.containers) >= 128` は、`open_array` と `open_object` が呼ぶ `open_writer`（`std/Json.tz` の 3954 行）だけにあります。`put_raw`（3931 行）は `value_slot` と `emit_value` だけを呼び、`emit_value`（473 行）は段数を数えません。
- 見つけ方: `put_raw` と `open_writer` を読み比べて見つけ、上のプログラムで確かめました。モデルはありません。

## 進め方

1. `std/Json.tz` に、値の入れ子が `room` 段を超えるかを返す `private def rec deeper_than :: own i64 -> ref Value -> bool` を足します。
   - `Items` と `Object` は、`room <= 0` なら `true` です。そうでなければ、要素のどれかで `deeper_than (room - 1)` が `true` のときに `true` です。ほかの値は `false` です。
   - `room` が 0 になると止まるので、深い値でも再帰は 129 段までです。
2. `put_raw` は、`value_slot` の前に `deeper_than (128 - Vec.len (ref writer.containers)) value` を調べ、`true` なら `Result.Error (failure TooDeep (Vec.len (ref writer.bytes)))` を返します。位置と検査の順は `open_writer` と同じです。
3. `put_raw` の doc コメントに「開いている配列・object と合わせて 128 段を超える値は `TooDeep`」と書きます。仕様は変えません。`tsuzuri-docs` の Json のページの「129 段目の開始は `TooDeep` として検出されます」に、`put_raw` も含むことを足します。
4. `tests/json.rs` に、受け入れ条件の値を `runs_everywhere`（native と wasm32 の `-O0`・`-O3`）で確かめるテストを足します。

`put_raw` は値をもう 1 回走査します。文字列と数値の中身は読まないので、増える時間は配列・object の要素の数に比例します。`emit_value` で段数を数える案は、上限のない `to_utf8` と共有しているので採りません。

## 受け入れ条件

- [ ] `Main.tz` の 4 行目が `json: nesting deeper than 128 at byte 128` になり、1〜3 行目は変わらない（`-O0`・`-O3`・`--backend fast`）。
- [ ] 何も開いていないライタに、128 段の配列を `put_raw` で書くと `Ok` で、`Json.parse` が読める。129 段では位置 0 の `TooDeep` になる。
- [ ] `{"payload":` の後に `put_raw` で書く値が 127 段なら `Ok`、128 段なら位置 11 の `TooDeep` になる。
- [ ] `node tests/json.mjs target/debug/tsuzuri` と `cargo nextest run --locked --test suite_stdlib json::` が通る。

## 対象外

- `Json.to_utf8`・`Json.serialize`・`Json.encode_utf8`・`Cbor.serialize` の段数。仕様は、これらに上限を約束していない。
