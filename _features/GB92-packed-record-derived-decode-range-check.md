# GB92: `@packed` のレコードの `deriving (Decode)` が、ビット幅に入らない数値を下位ビットだけに切り詰めて `Ok` を返す

| 項目 | 内容 |
| --- | --- |
| ID | GB92 |
| 分類 | 不具合（`deriving (Decode)` が作るコード。入力の範囲の検査がない。仕様に決まりがないので、決定が要る） |
| 優先度 | P2（外から来た入力の数値が、エラーなしで別の値になる。`@packed` のレコードに `deriving (Decode)` を付けたときだけ起きる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | A50・D08・D29 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（標準ライブラリの直列化のコードを読んで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 要承認: D1（ビット幅に入らない数値を `NumberRange` で拒否するか、切り詰めを仕様に書くか） |
| 影響 | `@packed` のレコードの `deriving (Decode)`。`Json.deserialize`・`Json.decode_utf8`・`Json.decode_bytes`・`Cbor.deserialize`。すべてのバックエンド |
| 主な影響ファイル | `src/derive.rs`（`Build::record`、`instances`）, `std/Json.tz`, `src/package_summary.rs`（`is_std_pinned`）, `tests/std_examples.rs`, `tests/generic_records.rs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）。各入力を `Json.deserialize`・`Json.decode_utf8`・`Cbor.deserialize` の順に読みます。

```text
@packed(i16u)
record Flags {
    level: i8u @bits(3),
    shift: i8 @bits(4),
    rest: 9,
} deriving (Encode, Decode)

def show :: own Result<Flags, Json.Error> -> string = \result ->
    match result with
    | Ok f -> $"level={f.level} shift={f.shift} rest={f.rest}"
    | Error error -> $"{error}"

def line :: ref utf8string -> string = \text ->
    let bytes = Json.parse text |> Result.get |> Cbor.encode |> Result.get
    let source = String.from_utf8 text
    $"{source}\n  {show (Json.deserialize text)}\n  {show (Json.decode_utf8 text)}\n  {show (Cbor.deserialize (ref bytes))}"

def main :: unit -> i32 = \() ->
    do! IO.puts (line u8"{\"level\":7,\"shift\":-8,\"rest\":511}")
    do! IO.puts (line u8"{\"level\":8,\"shift\":0,\"rest\":0}")
    do! IO.puts (line u8"{\"level\":0,\"shift\":8,\"rest\":0}")
    do! IO.puts (line u8"{\"level\":0,\"shift\":0,\"rest\":512}")
    do! IO.puts (line u8"{\"level\":256,\"shift\":0,\"rest\":0}")
    0
```

- 実際の結果: 3 つのデコーダは同じ値を返します。`-O0`・`-O3`・`--backend fast` でも同じでした。wasm32 では確かめていません。

| 入力 | 結果 | D1 の後 |
| --- | --- | --- |
| `level` が 7、`shift` が -8、`rest` が 511（すべて範囲内） | 入力と同じ値 | 入力と同じ値 |
| `"level":8`（3 ビット） | `Ok`、`level=0` | `number out of range` |
| `"shift":8`（符号付き 4 ビット） | `Ok`、`shift=-8` | `number out of range` |
| `"rest":512`（9 ビット） | `Ok`、`rest=0` | `number out of range` |
| `"level":256`（`i8u` の範囲外） | `number out of range` | `number out of range` |

- 仕様: `@packed` のレコードの `Decode` について書いた文はありません。関係する文は次の 2 つです。
  - `docs/language/05-control-and-expressions.md` の「Json」: 「整数型は小数・指数のある字句を `ExpectedType "integer"`、範囲外と 4096 バイト超の字句を `NumberRange` にします。」（`level` の型は `i8u` なので、8 は型の範囲内です。）
  - `docs/language/01-overview-and-declarations.md` の「整数基底ビットパックレコード（`@packed`）」: 「構築リテラルは記述順の評価順序を保ったまま各フィールド値を下位 `W` ビットでマスクしてシフト結合します。」
- 原因（行番号は HEAD `53d32133` のもの）: `src/derive.rs` の `Build::record` は、各フィールドを宣言の型（`i8u` など）で decode し、普通のレコード式で値を作ります（`decode` は 880 行、`decode_from` は 1023 行）。値をビット幅と比べる処理がないので、レコード式のマスクが上位ビットを消します。
- 見つけ方: コードを読んで見つけ、上のプログラムで確かめました。モデルはありません。

## 決定事項

- **D1**（既定案）: `deriving` が作る `Decode` が、ビット幅 `W` に入らない数値を `NumberRange`（`offset` は -1）で拒否します。範囲は、符号なしで 0〜2^W − 1、符号付きで −2^(W−1)〜2^(W−1) − 1 です。
  - 理由: 入力にない数値を `Ok` で返すと、呼び出し側は値が変わったことを検出できません。同じフィールドで 256 は拒否され、8 は 0 になる動作も、利用者には予測できません。
  - 影響: 今は `Ok` になる範囲外の入力が `Error` になります。範囲内の入力の結果は変わりません。
- **D2**（代案）: 動作を変えず、「`deriving` が作る `Decode` は、レコードの構築と同じく各フィールドの下位 `W` ビットだけを保つ」と仕様に書きます。コードの変更は要りませんが、範囲を調べたい利用者は、`@packed` のない型で読んでから自分で比べる必要があります。

## 進め方

D1 を選んだときの手順です。D2 を選んだときは、手順 4 の 2 か所に D2 の文を書き、今の動作をテストで固定します。

1. `std/Json.tz` に、`deriving` が作るコードだけが呼ぶ関数を 2 つ足します。
   - `def rec fit_field :: Ord<'a> => own 'a -> own 'a -> own Result<'a, Error> -> Result<'a, Error>`（引数は下限・上限・decode の結果）: `Ok` の値が範囲外なら `Error (failure NumberRange (- 1))` を返す。
   - `def rec decode_slot_within :: (Decode<'a>, Ord<'a>) => own i64 -> own 'a -> own 'a -> ref [ubyte] -> ref mut SliceReader -> ref mut Maybe<'a> -> ref mut DecodeObjectState -> unit`（`decode_slot` の引数のフィールド番号の後に、下限・上限を足したもの）: `decode_slot` を呼び、スロットの値が範囲外ならスロットを `None` に戻す。フィールド番号が `state.err_field` より小さければ、`err_field` をその番号に、`err` を `NumberRange` にする。これは `decode_slot` が型の範囲外の数値を記録する方法と同じなので、`finish_slot` は `MissingField` で上書きしない。
2. `src/derive.rs` の `Build::record` の `Decode` で、1 以上で型の幅より狭いビット幅を書いたフィールドだけに検査を足します（`bool` は対象外です。幅の誤りを `E1010` で報告するのは `src/check.rs` の `build_packed_records` なので、ここでは幅 0 と型より広い幅を無視します）。幅は `field.ty.kind` の `TypeExprKind::Length(W)` か `field.bits` から取ります。型の幅と符号は、`instances` が持つ `types.record_fields(*id, arguments)` を `record` に渡して調べます（フィールドの型は別名でも書けるので、名前では判定しません）。下限と上限は、その型の接尾辞を付けた整数リテラルにします。今の `Build::integer`（340 行）は `i64` のリテラルしか作れません。
   - `decode`: `$field{i}` の値を `Json.fit_field 下限 上限 (Json.decode_field …)` にする。
   - `decode_from`: そのフィールドの `Json.decode_slot`（946 行）を `Json.decode_slot_within` に置き換える。
   - レコード全体を作ってから比べると、後ろのフィールドの `MissingField` が先に返り、「宣言順で最初の Error を返します」という仕様に反します。フィールドごとに調べてください。
   - `deriving` が作るコードは 1 メソッド 4,096 節点までです（320 行）。`decode_from` は今、17 個以上のフィールドで 1 個あたり 24 節点を使い、168 個まで受理されます（169 個は `E1017`）。上の置き換えで増えるのは 1 個あたり 2〜3 節点なので、1 ビットのフィールド 128 個の `@packed(i128u)` は約 3,400 節点に収まる見込みです【推定】。`finish_slot` の後に検査の呼び出しを別に足す案は、1 個あたり 9 節点以上増えて、128 個で上限を超えるので採りません。
3. 新しい 2 つの名前を、`src/package_summary.rs` の `is_std_pinned` と `tests/std_examples.rs` の `EXEMPT` に足します。前者は、コンパイラが呼び出しを合成する std の関数の一覧です。
4. `docs/language/01-overview-and-declarations.md` の「整数基底ビットパックレコード（`@packed`）」と「自動導出（`deriving`）」に D1 の規則を書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` のレコードのページと Json のページにも同じ規則を書きます。
5. 回帰テストを `tests/generic_records.rs` に足します。上の入力、両端の値（`level` 0・7、`shift` -8・7、`rest` 0・511）、両端の 1 つ外、範囲外のフィールドと後ろの無いフィールドの組を、3 つのデコーダで native と wasm32 の `-O0`・`-O3` で確かめます。

## 受け入れ条件

- [ ] D1 か D2 が承認され、選んだ規則が `docs/language/01-overview-and-declarations.md` にある。以下は D1 の条件である。
- [ ] `Main.tz` の結果が、3 つのデコーダのどれでも、表の「D1 の後」の列と一致する（`-O0`・`-O3`・`--backend fast`）。
- [ ] 両端の値は `Ok` で、`Json.encode_utf8` で書き戻すと入力と同じ値になる。
- [ ] `{"level":8}` は `number out of range`（今は `missing field "shift"`。宣言順で前の `level` のエラーを返す）、`{"level":8,"shift":0,"rest":0` は今と同じ `unexpected end of input at byte 29` になる。`{"level":8,"level":1}` は `level` の `duplicate key` になる。`deserialize` と `decode_utf8` は同じエラーを返す。
- [ ] 型の別名（`type Level = i8u` の `level: Level @bits(3)`）でも同じ結果になる。
- [ ] `i8u @bits(1)` のフィールドが 128 個ある `@packed(i128u)` のレコードの `deriving (Encode, Decode)` が、今と同じように受理される。
- [ ] `@packed` のないレコードの `Decode` では、`--emit llvm` の出力に `fit_field` と `decode_slot_within` が出ない。

## 対象外

- レコード式・レコード更新・フィールド代入のマスク（仕様どおり）。
- `raw as PackedRecord` の変換。
