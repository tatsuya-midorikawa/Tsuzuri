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
| 起票 | 2026-12-23（標準ライブラリの直列化のコードを読んで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテストは、関係するものだけを実行した。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。ビット幅に入らない数値を `NumberRange` で拒否する。型の範囲の検査をビット幅の範囲の検査に置き換えるので、復号は速くなる |
| 影響 | `@packed` のレコードの `deriving (Decode)`。`Json.deserialize`・`Json.decode_utf8`・`Json.decode_bytes`・`Cbor.deserialize`。すべてのバックエンド |
| 主な影響ファイル | `src/derive.rs`（`Build::record`、`instances`）, `std/Json.tz`, `src/package_summary.rs`（`is_std_pinned`）, `tests/std_examples.rs`, `tests/std_argument_order.rs`, `tests/fixtures/effects_sweep/Main.tz`, `tests/generic_records.rs`, `docs/language/01-overview-and-declarations.md` |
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

- 実際の結果: 3 つのデコーダは同じ値を返します。`-O0`・`-O3`・`--backend fast` でも同じでした。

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
  - 実装: 型の範囲の検査の後に検査を足すのではなく、その検査をビット幅の範囲の検査に置き換えます。比較の回数は増えません。読み取った桁数が 19 以下なら `i64u` の計算はあふれないので、桁ごとの検査も省けます。
- 案 2: 動作を変えず、「`deriving` が作る `Decode` は、レコードの構築と同じく各フィールドの下位 `W` ビットだけを保つ」と仕様に書きます。範囲を調べたい利用者は、`@packed` のない型で読んでから自分で比べる必要があるので、勧めません。
- 採らない案（実装）: 今の `decode_slot` と `decode_field` で読んだ後に、値をもう一度下限・上限と比べる関数を呼びます（このチケットの元の手順）。フィールドごとに比較が 2 回増えます【推定】。

## 進め方

行番号は HEAD `f9bf9498` のものです。

1. `std/Json.tz` に、`deriving` が作るコードだけが呼ぶ関数を 4 つ足します。範囲は `-negative`〜`positive` で、どちらも符号なしの大きさで渡します。
   - `decode_slot_in :: own i64 -> own i64u -> own i64u -> ref [ubyte] -> ref mut SliceReader -> ref mut Maybe<i64> -> ref mut DecodeObjectState -> unit`（`decode_slot`（2966 行）の引数のフィールド番号の後に、範囲を足したもの）。エラーの扱いは `decode_slot` と同じにします。範囲外なら、そのフィールド番号を `state.err_field` に、`NumberRange` を `err` に記録します。
   - `decode_field_in :: own i64u -> own i64u -> ref Value -> own string -> Result<i64, Error>`（`decode_field`（3235 行）に範囲を足したもの）。
   - `decode_slot_in_wide` と `decode_field_in_wide`: 幅が 64 ビット以上のフィールド用で、範囲は `i128u`、結果は `i128` です。
   - 数の読み取りは private 関数 `integer_within` にまとめます。桁を `i64u` に積み上げ、数字以外の文字があれば `ExpectedType "integer"`、20 桁以上か範囲外なら `NumberRange` にします。JSON の数は 0 で始まらないので、20 桁以上はいつも範囲外です。`i128` の版は、今の `parse_u128_digits` に範囲を渡します。
   - `decode_slot`・`decode_field` と、整数型の `Decode` のインスタンスは変えません。
2. `src/derive.rs` の `Build::record`（696 行）に、`instances`（4 行）が持つ `types.record_fields(*id, arguments)` を渡します。`@packed` のレコードの整数のフィールドで、ビット幅が 1 以上で型の幅より狭いものだけ、`Json.decode_slot`（946 行）を `Json.decode_slot_in` に、`Json.decode_field` を `Json.decode_field_in` に替えます。値は `i64` か `i128` で受け取り、レコード式の中で `as` を使ってフィールドの型に変えます。
   - 幅は `field.ty.kind` の `TypeExprKind::Length(W)` か `field.bits` から取り、型の幅と符号は渡した型から取ります。フィールドの型は別名でも書けるので、名前では判定しません。`bool` は対象外です。幅の誤りを `E1010` で報告するのは `src/check.rs` の `build_packed_records` なので、ここでは幅 0 と型より広い幅を無視します。
   - 範囲は、`i64u` か `i128u` の接尾辞を付けた整数リテラルにします。今の `Build::integer`（340 行）は `i64` のリテラルしか作れません。
   - レコード全体を作ってから比べると、後ろのフィールドの `MissingField` が先に返り、「宣言順で最初の Error を返します」という仕様に反します。フィールドごとに調べてください。
   - `deriving` が作るコードは 1 メソッド 4,096 節点までです（320 行）。増えるのはフィールド 1 個あたり 3 節点で、1 ビットのフィールド 128 個の `@packed(i128u)` は受理されました。
3. 新しい 4 つの名前を、`src/package_summary.rs` の `is_std_pinned` と、`tests/std_examples.rs` の `EXEMPT` に足します。`decode_field_in` と `decode_field_in_wide` は、`tests/std_argument_order.rs` の `Json` の `except` にも、`decode_field` と同じ理由で足します。`tests/fixtures/effects_sweep/Main.tz` に、63 ビット以下と 64 ビット以上の幅のフィールドを持つ `@packed(i128u)` のレコードを足し、`Json.decode_utf8` と `Json.deserialize` で読みます。
4. `docs/language/01-overview-and-declarations.md` の「整数基底ビットパックレコード（`@packed`）」と「自動導出（`deriving`）」に D1 の規則を書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` のレコードのページと Json のページにも同じ規則を書きます。
5. 回帰テストを `tests/generic_records.rs` に足します。上の入力、両端の値（`level` 0・7、`shift` -8・7、`rest` 0・511）、両端の 1 つ外、範囲外のフィールドと後ろの無いフィールドの組を、3 つのデコーダで native と wasm32 の `-O0`・`-O3` で確かめます。

1〜3 を当てたコンパイラでは、`Main.tz` の結果が、`-O0`・`-O3`・`--backend fast` と wasm32 の `-O0`・`-O3` で表の「D1 の後」と一致しました。型と幅の組 112 個の、両端とその 1 つ外など 3,634 個の入力も、`-O0` と `-O3` で期待どおりでした。`suite_stdlib` の全 380 件と、`suite_types` の `effects_alloc_conservative::`・`generic_records::` は成功しました。

レコード 1,000,000 個の復号の命令数です（`-O3`、macOS arm64、`/usr/bin/time -l`。左が今、右が修正後）。

| 入力 | 命令数 | 比 |
| --- | --- | --- |
| 3・4・9 ビットの `Flags`、`Json.decode_utf8` | 22.6 億 → 21.7 億 | 0.96 |
| 20・20・24 ビットの `@packed(i64u)`、`Json.decode_utf8` | 25.6 億 → 23.0 億 | 0.90 |
| 40・40・48 ビットの `@packed(i128u)`、`Json.decode_utf8` | 26.5 億 → 23.0 億 | 0.87 |
| `Flags`、読み終えた `Value` から `Json.decode` | 8.6 億 → 5.0〜5.3 億（2 回のビルドの値） | 0.58〜0.62 |
| 同じ形の、`@packed` のないレコード、`Json.decode_utf8` | 22.5 億 → 21.3 億 | 0.95 |

この測定のプログラムのコードの大きさは、78,760 バイトから 63,720 バイトに減りました。最大メモリ量は変わりません。範囲を引数に渡して今の `decode_signed_u64_from` を使う形は、`Flags` で 1.09 倍、`Value` からの復号で 1.18 倍になったので採りません。

## 受け入れ条件

- [ ] D1 の規則が `docs/language/01-overview-and-declarations.md` にある。
- [ ] `Main.tz` の結果が、3 つのデコーダのどれでも、表の「D1 の後」の列と一致する（`-O0`・`-O3`・`--backend fast` と wasm32）。
- [ ] 両端の値は `Ok` で、`Json.encode_utf8` で書き戻すと入力と同じ値になる。
- [ ] `{"level":8}` は `number out of range`（今は `missing field "shift"`。宣言順で前の `level` のエラーを返す）、`{"level":8,"shift":0,"rest":0` は今と同じ `unexpected end of input at byte 29` になる。`{"level":8,"level":1}` は `level` の `duplicate key` になる。`deserialize` と `decode_utf8` は同じエラーを返す。
- [ ] 型の別名（`type Level = i8u` の `level: Level @bits(3)`）でも同じ結果になる。
- [ ] `i8u @bits(1)` のフィールドが 128 個ある `@packed(i128u)` のレコードの `deriving (Encode, Decode)` が、今と同じように受理される。
- [ ] `@packed` のないレコードの `Decode` では、`--emit llvm` の出力に、名前が `decode_slot_in` か `decode_field_in` で始まる関数が出ない。
- [ ] 今より遅くならない: `{"level":7,"shift":-8,"rest":511}` の 1,000,000 回の `Json.decode_utf8` と、同じ入力の `Value` からの `Json.decode` で、命令数（`-O3`、`/usr/bin/time -l` の `instructions retired`）が修正前を超えない。

## 対象外

- レコード式・レコード更新・フィールド代入のマスク（仕様どおり）。
- `raw as PackedRecord` の変換。
