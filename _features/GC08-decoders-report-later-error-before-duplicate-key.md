# GC08: 重複キーの後ろに別の誤りがある入力で、`Json.decode_utf8` と `Cbor.decode` が重複キーではなく後ろの誤りを返す

| 項目 | 内容 |
| --- | --- |
| ID | GC08 |
| 分類 | 不具合（標準ライブラリ。エラーの種類と位置の誤り） |
| 優先度 | P3（誤りが 2 つある入力だけで起きる。入力は拒否され、返るエラーも実在する誤りだが、いちばん前の誤りではない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | D08・D28・D29 |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索と、参照デコーダとの比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおりのエラーを返す修正で、受理する入力は変わらない） |
| 影響 | `Json.decode_bytes`・`Json.decode_utf8` と、object を読む `Decode.decode_from`（std のインスタンスと、`deriving (Decode)` が作るもの）。`Cbor.decode`・`Cbor.deserialize`。すべてのバックエンド（std のコードの誤り） |
| 主な影響ファイル | `std/Json.tz`（`next_object_key`・`decode_slot`・`skip_object_checked` ほか）, `std/Cbor.tz`（`members_at`）, `tests/json.mjs`, `tests/json.rs` |
| 再現 | 「現状」を参照 |

## 現状

`docs/language/05-control-and-expressions.md` の「Json」は、次のように書いています。

- 「`Error.offset` は入力を不正にした最初のバイトの位置です（`ErrorKind` の `Unsupported of string` は CBOR の復号の種類、`InvalidUtf8` は CBOR の復号とバイト列のプル型パーサの種類です）。一つの入力に複数の誤りがあれば、いちばん前のものを返します。」
- `Json.decode_utf8` などの「エラー種別・オフセット・重複キー検出（中略）は `Json.serialize`／`Json.deserialize`（および `SliceReader` の UTF-8 検証）と完全互換です。」

A と B は、どちらもこの文に反します。原因は別の関数にあります。行番号は HEAD `53d32133` のものです。下の出力は `-O0`・`-O3`・`--backend fast` で同じでした。wasm32 では確かめていません。

### A. `Json.decode_utf8`: 重複キーの後ろにコロンがない

- 再現プログラム（`Main.tz`）:

```text
def tree :: ref utf8string -> string = \text ->
    let result: Result<Map<string, i64>, Json.Error> = Json.deserialize text
    match result with
    | Ok _ -> "Ok"
    | Error error -> $"{error}"

def stream :: ref utf8string -> string = \text ->
    let result: Result<Map<string, i64>, Json.Error> = Json.decode_utf8 text
    match result with
    | Ok _ -> "Ok"
    | Error error -> $"{error}"

def main :: unit -> i32 = \() ->
    let cut = u8"{\"a\":1,\"a\""
    let no_colon = u8"{\"a\":1,\"a\" 2}"
    do! IO.puts $"deserialize: {tree cut}"
    do! IO.puts $"decode_utf8: {stream cut}"
    do! IO.puts $"deserialize: {tree no_colon}"
    do! IO.puts $"decode_utf8: {stream no_colon}"
    0
```

- 実際の結果（`tsuzuri run Main.tz`）:

```text
deserialize: json: duplicate key "a" at byte 7
decode_utf8: json: unexpected end of input at byte 10
deserialize: json: duplicate key "a" at byte 7
decode_utf8: json: syntax error at byte 11
```

- 期待する結果: `decode_utf8` の行も `duplicate key "a" at byte 7` になります。2 つ目の `a` は 7 バイト目に始まり、コロンがないことは 10・11 バイト目で分かるので、重複キーが前の誤りです。
- 原因: `std/Json.tz` の `next_token`（3590 行）は、`step` でキーを読んだ後、続けて `colon` を呼びます。コロンがなければ、コロンの誤りだけを返し、読んだキーを返しません。呼び出し側は `KeyToken` を受け取ってからキーを比較するので、比較まで進みません。
  `Json.parse` の `parse_object`（300 行）はコロンより前にキーを記録し（323 行）、`object_failure`（239 行）が前のほうの誤りを選びます。`next_token` 自身は、仕様で「重複キーは検査しません」と決まっているので、誤りではありません。
- 同じ原因のほかの形（`Item` は `record Item { id: i64 }`、`Shape` は `union Shape = Dot | Circle of i64`。どちらも `deriving (Decode)`）:

| 型 | 入力 | `deserialize` | `decode_utf8` |
| --- | --- | --- | --- |
| `Item` | `{"id":1,"id"}` | `id` の重複、8 | 構文エラー、12 |
| `Item`（未知のキー） | `{"id":1,"x":1,"x"}` | `x` の重複、14 | 構文エラー、17 |
| `Item`（読み飛ばす object） | `{"id":1,"x":{"k":1,"k"}}` | `k` の重複、19 | 構文エラー、22 |
| `Shape` | `{"Circle":1,"Circle"}` | `Circle` の重複、12 | 構文エラー、20 |
| `Shape` | `{"Circle":1,"b":1,"b"}` | `b` の重複、18 | 構文エラー、21 |
| `Shape`（ペイロードのない case） | `{"Dot":1,"Dot"}` | `Dot` の重複、9 | 構文エラー、14 |
| `Shape`（未知の case） | `{"No":1,"No"}` | `No` の重複、8 | 構文エラー、12 |
| `Json.Value` | `[{"k":1,"k"}]` | `k` の重複、8 | 構文エラー、11 |
| `Item`（対照。重複なし） | `{"id":1,"tag"}` | 構文エラー、13 | 構文エラー、13 |

### B. `Cbor.decode`: 重複キーの値か、その後ろのメンバーに誤りがある

- 再現プログラム（`Main.tz`）:

```text
def cbor :: ref [ubyte] -> string = \bytes ->
    match Cbor.decode bytes with
    | Ok _ -> "Ok"
    | Error error -> $"{error}"

def main :: unit -> i32 = \() ->
    // {"a": 1, "a": 2}
    let control: [ubyte] = [0xa2, 0x61, 0x61, 0x01, 0x61, 0x61, 0x02]
    // {"a": 1, "a": undefined}
    let value: [ubyte] = [0xa2, 0x61, 0x61, 0x01, 0x61, 0x61, 0xf7]
    // {"a": 1, "a": 2, "b": undefined}
    let later: [ubyte] = [0xa3, 0x61, 0x61, 0x01, 0x61, 0x61, 0x02, 0x61, 0x62, 0xf7]
    // {"a": 1, "a": 2, 3: 4}
    let key: [ubyte] = [0xa3, 0x61, 0x61, 0x01, 0x61, 0x61, 0x02, 0x03, 0x04]
    // {"a": 1, "a": （ここで終わる）
    let cut: [ubyte] = [0xa2, 0x61, 0x61, 0x01, 0x61, 0x61]
    do! IO.puts $"control: {cbor control}"
    do! IO.puts $"value:   {cbor value}"
    do! IO.puts $"later:   {cbor later}"
    do! IO.puts $"key:     {cbor key}"
    do! IO.puts $"cut:     {cbor cut}"
    0
```

- 実際の結果（`tsuzuri run Main.tz`）:

```text
control: json: duplicate key "a" at byte 4
value:   json: unsupported undefined at byte 6
later:   json: unsupported undefined at byte 9
key:     json: unsupported map key that is not a text string at byte 7
cut:     json: unexpected end of input at byte 6
```

- 期待する結果: 5 行とも `duplicate key "a" at byte 4` になります。重複キーの値の中の object に別の重複がある `{"a":1,"a":{"b":1,"b":2}}`（`[0xa2, 0x61, 0x61, 0x01, 0x61, 0x61, 0xa2, 0x61, 0x62, 0x01, 0x61, 0x62, 0x02]`）も、今は内側の `duplicate key "b" at byte 10` を返します。正しくは、これも `duplicate key "a" at byte 4` です。
- 原因: `std/Cbor.tz` の `members_at`（341 行）に、誤りが 2 つあります。
  1. 重複キーを探す `repeated`（247 行）を、ほかの誤り（`problem`）がないときだけ呼びます（361〜364 行）。
  2. キーは、値を読めた後で `members` に入ります（353〜357 行）。重複キー自身の値が誤りのとき（`value`・`cut` と、上の入れ子の形）は、`repeated` を呼んでも見つかりません。

- 見つけ方: A は、`std/Json.tz` の 2 つのパーサと仕様から書いた参照オートマトンを Lean 4 で書き、文字列を列挙して比べました。`{}[],:"0` の 8 文字で長さ 0〜8 の 19,173,961 個と、`{},:"0` の 6 文字で長さ 0〜10 の 72,559,411 個のうち、`Json.parse` のモデルは参照とすべて一致し、`decode_utf8` のモデルは 1 個と 58 個で違いました。違いはすべて A の形です。
  反例の核と、直した規則が `Json.parse` と一致することの証明は [GC08-appendix-model.md](GC08-appendix-model.md) にあります。B はモデルではなく、RFC 8949 から書いた参照デコーダと比べて見つけました。

## 進め方

1. A: object のメンバーを読む場所で、`next_token` の代わりに `step`（3515 行。キーを読み、コロンの手前で止まる）を使い、キーを比較した後で `colon`（3503 行）を呼びます。`colon` の誤りは、値の構文エラーと同じ変数（`problem` か `fatal`）に入れます。`next_token` は公開関数で、動作は仕様どおりなので変えません。

   | 関数（`std/Json.tz`） | 変更 |
   | --- | --- |
   | `skip_object_checked`（1132 行）、`decode_entries_from`（1388 行）、`finish_extra_union_members`（3078 行）のループ | `step` で読み、重複を調べてキーを記録した後で `colon` を呼ぶ |
   | `parse_object_from`（1237 行） | `step` で読み、`members` にキーを入れた後で `colon` を呼ぶ |
   | `next_object_key`（2866 行） | `step` で読む。コロンはまだ読まない |
   | `decode_slot`（2966 行）、`skip_unknown_field`（2986 行） | 重複を調べてキーを記録した後で `colon` を呼ぶ。`decode_slot` の `before` は `colon` の後の位置にする |
   | `decode_union_case`（3134 行）、`decode_union_tag`（3160 行）、`unknown_union_case`（3173 行） | 2 つ目のキーを `step` で読む。コロンは `finish_extra_union_members` が、1 つ目のキーと比較した後で読む |

   キーが 17 個以上のときは、最後に `first_duplicate_lexemes` が前のほうの誤りを選びます。キーの記録を `colon` より前にすれば、この処理は変えずに済みます。`src/derive.rs` が作るコードは、`next_object_key` の後に必ず `decode_slot` か `skip_unknown_field` を呼ぶので、変えません。
2. B: `members_at` で、値の誤りのアームでも `(key, Json.Null)` とその位置を `members` と `offsets` に入れます。ループの後は、`problem` があってもなくても `repeated` を先に呼び、見つかれば `DuplicateKey` を、なければ `problem` を返します。記録したキーの位置は、ループを止めた誤りの位置より必ず前なので、位置は比べなくて済みます。
3. 回帰テストを足します。
   - `tests/json.mjs` の `rejected` の表: `{"a":1,"a"`（`DuplicateKey`、7。4 つ目の引数は `status(UnexpectedEnd, 10)`）と `{"a":1,"a" 2}`（`DuplicateKey`、7。同じく `status(Syntax, 11)`）。
   - `tests/json.rs` の `direct_streaming_json_full_parity`: A の表の `Item`・`Shape` と同じ形、`Map<string, i64>`、未知のキーが 17 個ある object の後の重複キーを `decode_error_parity` で比べる。
   - `tests/json.rs`: B の 5 つのバイト列と入れ子の形の `Cbor.decode` の結果。`runs_everywhere` で native と wasm32 の `-O0`・`-O3` を確かめる。
4. 正しい入力では、A は `step` と `colon` を同じ回数だけ呼び、B は分岐が増えません。速度は変わらない見込みです【推定】。仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [ ] A の `Main.tz` の 4 行がすべて `json: duplicate key "a" at byte 7` で終わる（`-O0`・`-O3`・`--backend fast`）。
- [ ] A の表のすべての行で、`decode_utf8` の結果が `deserialize` と一致する。対照の行は 13 バイト目の構文エラーのまま変わらない。
- [ ] B の `Main.tz` の 5 行がすべて `json: duplicate key "a" at byte 4` で終わる。「B」に書いた入れ子の形も `duplicate key "a" at byte 4` になる。重複のない `[0xa1, 0x61, 0x61, 0xf7]` は `unsupported undefined at byte 3` のまま変わらない。
- [ ] `node tests/json.mjs target/debug/tsuzuri` と `cargo nextest run --locked --test suite_stdlib json::` が通る（`byte_reader_allocates_nothing_and_checks_as_parse_does` と `direct_streaming_json_zero_alloc_and_rollback` が、ヒープ確保 0 回を確かめる）。

## 対象外

- `Json.next_token`・`Json.skip_value` が重複キーを検査しないこと（仕様どおり）。
- マップと配列の宣言した要素数が、残りのバイト数で足りないとわかる CBOR。`value_at`（`std/Cbor.tz` の 320〜321 行）が中を読む前に `UnexpectedEnd` を返すので、`[0xa5, 0x61, 0x61, 0x01, 0x61, 0x61, 0x02]` は直した後も重複キーではなく `unexpected end of input at byte 7` になる。`tsuzuri-docs` の CBOR のページが、メモリ確保の前に `UnexpectedEnd` を返すと書いている動作である。
- 手書きの `decode` が返した位置を `decode_utf8` が外側の位置と扱う誤り。GC09 で直す。同じ関数を変えるので、1 つずつマージする。
