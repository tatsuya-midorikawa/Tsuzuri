# GC09: 手書きの `decode` が位置のあるエラーを返すと、`Json.decode_utf8` が外側のテキストの誤りとして扱い、本当の誤りを報告しない

| 項目 | 内容 |
| --- | --- |
| ID | GC09 |
| 分類 | 不具合（標準ライブラリ。エラーの種類と位置の誤り） |
| 優先度 | P3（位置のあるエラーを返す手書きの `Decode` と、入力の 2 つ目の誤りが重なったときだけ起きる。入力は拒否される） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | D08・D29 |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（標準ライブラリの直列化のコードを読んで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様が約束する `Json.deserialize` との互換に合わせる修正） |
| 影響 | `Json.decode_bytes`・`Json.decode_utf8` と、レコード・タプル・マップ・共用体の `Decode.decode_from`。すべてのバックエンド（std のコードの誤り） |
| 主な影響ファイル | `std/Json.tz`（`decode_bytes`・`decode_slot`・`decode_tuple_slot`・`decode_entries_from`・`decode_union_case`）, `tests/json.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）。`Body` は、文字列の中の JSON を読む手書きの `Decode` で、中の誤りをそのまま返します。中の `{?` の誤りは、中のテキストの 1 バイト目です。

```text
record Order { id: i64 } deriving (Decode)

// 手書きの `Decode`。文字列の中の JSON を読み、その誤りをそのまま返す
record Body { order: Order }
instance Decode<Body> {
    fn rec decode value =
        match value with
        | Json.Text text ->
            let inner = Utf8String.of_str text
            Result.map (\order -> Body { order: order }) (Json.deserialize (ref inner))
        | _ -> Error (Json.Error { kind: Json.ExpectedType "string", offset: -1 })
}

record Message { count: i64, body: Body } deriving (Decode)
union Event = Stop | Sent of Body deriving (Decode)

def rec both :: Decode<'a> => ref utf8string -> own Maybe<'a> -> string = \text _witness ->
    let tree: Result<'a, Json.Error> = Json.deserialize text
    let stream: Result<'a, Json.Error> = Json.decode_utf8 text
    let left = match tree with | Ok _ -> "Ok" | Error error -> $"{error}"
    let right = match stream with | Ok _ -> "Ok" | Error error -> $"{error}"
    $"{left} | {right}"

def main :: unit -> i32 = \() ->
    let message: Maybe<Message> = None
    do! IO.puts (both u8"{\"count\":1,\"body\":\"{?\"}" message)
    let message: Maybe<Message> = None
    do! IO.puts (both u8"{\"body\":\"{?\",\"count\":}" message)
    let message: Maybe<Message> = None
    do! IO.puts (both u8"{\"body\":\"{?\",\"count\":\"one\"}" message)
    let pair: Maybe<(Body * i64)> = None
    do! IO.puts (both u8"[\"{?\",1,]" pair)
    let items: Maybe<[Body]> = None
    do! IO.puts (both u8"[\"{?\",1" items)
    let map: Maybe<Map<string, Body>> = None
    do! IO.puts (both u8"{\"k\":\"{?\",\"k\":2}" map)
    let event: Maybe<Event> = None
    do! IO.puts (both u8"{\"Sent\":\"{?\"} x" event)
    0
```

- 実際の結果: `-O0`・`-O3`・`--backend fast` で同じでした。wasm32 では確かめていません。

| 読む型 | 入力 | `Json.deserialize` | `Json.decode_utf8` |
| --- | --- | --- | --- |
| `Message`（対照。外側は正しい） | `{"count":1,"body":"{?"}` | 構文エラー、1 | 構文エラー、1 |
| `Message` | `{"body":"{?","count":}` | 構文エラー、21 | 構文エラー、1 |
| `Message` | `{"body":"{?","count":"one"}` | `expected integer` | 構文エラー、1 |
| `(Body * i64)` | `["{?",1,]` | 構文エラー、8 | 構文エラー、1 |
| `[Body]` | `["{?",1` | 入力の終わり、7 | 構文エラー、1 |
| `Map<string, Body>` | `{"k":"{?","k":2}` | `k` の重複、10 | 構文エラー、1 |
| `Event` | `{"Sent":"{?"} x` | 構文エラー、14 | 構文エラー、1 |

  `Body` だけを読む `"{?" x`（構文エラー、5 と 1）、`Maybe<Body>` のフィールド、手書きの `decode` を持つ型がマップのキーのときも同じように違います。

- 期待する結果と根拠: 2 つの列は同じになるはずです。`docs/language/05-control-and-expressions.md` の「Json」は、次のように書いています。
  - `decode_utf8` などの「エラー種別・オフセット（中略）宣言順フィールドエラー優先度（中略）は `Json.serialize`／`Json.deserialize`（および `SliceReader` の UTF-8 検証）と完全互換です。」
  - 「従来の `encode`／`decode` のみを手書き実装した `instance Encode<T>`／`instance Decode<T>` は、（中略）既存コードを変更せず 100% 後方互換で動作します。」

  - 同じ節の「encode・decode・数値変換の `offset` は -1 です。」は、std の `decode` のエラーについての文です。std の `decode` は、確かにすべて -1 を返します。手書きの `decode` が 0 以上の位置を返すことを禁じる文はなく、`Json.deserialize` はそのエラーをそのまま返します。

- 原因（行番号は HEAD `53d32133` のもの）: `std/Json.tz` の次の 5 か所は、`Decode.decode_from` のエラーの `error.offset >= 0` を「外側のテキストに誤りがある」という印に使い、残りを調べずにそのエラーを返します。`offset` は手書きの `decode` も設定できる公開フィールドなので、この印にはなりません。

| 行 | 関数 |
| --- | --- |
| 1334 | `decode_tuple_slot` |
| 1442 | `decode_entries_from`（object のマップの値） |
| 2751 | `decode_bytes` |
| 2975 | `decode_slot` |
| 3147 | `decode_union_case` |

  手書きの `decode` だけの型は、`__decode_from_default`（1275 行）が `parse_value_from` で値を読んでから `decode` を呼びます。`decode` のエラーが返った時点で、その値の構文は正しいと分かっています。

- 見つけ方: コードを読んで見つけ、上のプログラムで確かめました。モデルはありません。

## 進め方

1. 5 か所の判定を、「エラーの `offset` によらず、テキスト自身を調べ直す」規則に変えます。
   - `decode_slot`・`decode_tuple_slot`・`decode_entries_from`・`decode_union_case`: `offset >= 0` の分岐を消します。今の `offset < 0` の処理（読む前の位置に戻し、`skip_value_checked` で値を検査し、誤りがあればそれを、なければ `decode` のエラーを使う）を、すべてのエラーで実行します。
   - `decode_bytes`: `reader.state == 7` なら後ろのトークンだけを調べる近道を、`error.offset < 0` のときに限ります。それ以外は `validate_json_bytes` で入力全体を調べ、誤りがあればそれを、なければ `error` を返します。
     `offset >= 0` で近道を使うと、未知のキーが 17 個以上ある object の重複キー（object を閉じた後で見つかる）より、後ろの余分なトークンが優先されます。
2. 外側のテキストに誤りがあって `decode_from` が失敗したときは、`skip_value_checked` が同じ値から同じ誤りを見つけるので、結果は変わらない見込みです【推定】。両方とも `next_token` で読み、いちばん前の誤りを返します。手順 3 の比較で確かめます。
   調べ直すのは失敗した入力だけです。入れ子の各段で値を読み直すので、失敗したときの時間は最大で入力の長さ × 128 段に比例します。これは、今の `offset` が -1 のエラーと同じです。
3. 回帰テスト: `tests/json.rs` の `direct_streaming_json_full_parity` に、上の `Body`・`Message`・`Event` を足し、表の 7 つの入力を `decode_error_parity` で比べます（`runs_everywhere` が native と wasm32 の `-O0`・`-O3` で実行します）。`"{?" x` を `Body` で読む入力と、`Body` の誤りの後ろに未知のキーが 17 個以上あって重複し、さらに余分なトークンがある入力（今は `deserialize` が重複キー、`decode_utf8` が構文エラー、1）も足します。
4. 仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

別の案として、`__decode_from_default` が `decode` のエラーに印を付ける方法もあります。手書きの `decode_from` が中のテキストの位置を返す場合を防げないので、採りません。

## 受け入れ条件

- [ ] `Main.tz` の 7 行すべてで、`|` の左右が同じになる。左の値は今と変わらない（`-O0`・`-O3`・`--backend fast`）。
- [ ] `std/Json.tz` で、`offset >= 0` を使う場所が `Display<Json.Error>` の表示（568 行）だけになる。
- [ ] 未知のキーが 17 個以上で重複があり、後ろに余分なトークンがある入力で、`decode_utf8` が重複キーを返す（ほかに誤りがない入力では今と同じ。`Body` の誤りが前にある入力では、今の構文エラー、1 から変わる）。
- [ ] `node tests/json.mjs target/debug/tsuzuri` と `cargo nextest run --locked --test suite_stdlib json::` が通る。

## 対象外

- `Body` のエラーの位置が中のテキストの位置になること（対照の行）。手書きのインスタンスが決めた値で、`deserialize` も同じ値を返す。
- 重複キーの後ろのコロンの誤り。GC08 で直す。同じ関数を変えるので、1 つずつマージする。
