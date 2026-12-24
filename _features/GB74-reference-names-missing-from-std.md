# GB74: 利用者向けリファレンスが、存在しない 7 つの標準ライブラリの名前（`Seq.init`・`Gen.map2`・`Once.do_` など）を使うように書いている

| 項目 | 内容 |
| --- | --- |
| ID | GB74 |
| 分類 | 不具合（文書。`tsuzuri-docs` の本文にある関数名の誤り） |
| 優先度 | P3（書いてある名前を使うと `E1002` になる。コンパイラと標準ライブラリは正しい） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | G35 |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（文書にある `モジュール.名前` をすべてコンパイラで調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文書の誤りを直すだけ） |
| 影響 | `tsuzuri-docs` の 4 ページ。`docs/language/` の仕様に、この 7 つの名前はない |
| 主な影響ファイル | `scripts/check-cli-docs.mjs`（`checkStd`、`runChecks`）, `tests/check_cli_docs.mjs` と、`tsuzuri-docs` リポジトリの 4 ページ（「現状」の表）と同名のスクリプト |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: ページに書いてある名前をそのまま使います。

```text
let a = BigInt.from_i64 5
let b = Seq.init 3 (\i -> i)
let c = Seq.of_array [1, 2]
let d = Gen.map2
let e = Gen.sized
let f = Int.max_i64
let g = Once.do_
0
```

- 実際の結果: `tsuzuri check Main.tz` は、7 行すべてで `E1002` を報告します（先頭の 1 件だけを示します）。

```text
./Main.tz:1:16: error[E1002]: module 'BigInt' has no function or union case 'from_i64'
```

- 期待する結果: ページが挙げる名前は、標準ライブラリにあるはずです。直す行は次のとおりです（行番号は `tsuzuri-docs` のコミット `3d6dd08` のもの）。

| ページ | 今の名前 | 直した後 |
| --- | --- | --- |
| `tsuzuri-docs/docs/types/casts.md` 150 行 | `BigInt.from_i64` | `BigInt.of_i64` |
| `tsuzuri-docs/docs/expressions/computation-expressions.md` 101 行 | `Seq.init`・`Seq.of_array` | `Seq.of_iter`・`Array.to_seq`（`Seq.unfold`・`Seq.map`・`Seq.filter` は正しい） |
| `tsuzuri-docs/docs/expressions/computation-expressions.md` 102 行 | `Gen.map2`・`Gen.sized` | `Gen.pair`・`Gen.one_of`（`Gen.map`・`Gen.bind` は正しい） |
| `tsuzuri-docs/docs/stdlib/sys/random.md` 231 行 | `Int.max_i64` | `i64` の最大値 `9223372036854775807` |
| `tsuzuri-docs/docs/concurrency/lazy.md` 20 行 | `Once.do_` | `Once.call` |

- 原因: 本文の誤りです。`tsuzuri-docs` の `scripts/check-docs.mjs` は、コードブロックだけをコンパイルします。`scripts/check-cli-docs.mjs` の `std` の検査（`checkStd`）は、標準ライブラリの公開関数がページにあることを確かめますが、逆に、ページにある名前が標準ライブラリにあることは確かめません。
- 見つけ方: モデルは使っていません。`docs/language/`、`tsuzuri-docs`、標準ライブラリの説明にある 2,334 個の名前をコンパイラで調べました。解決できない名前のうち、実在するものとして書かれていたのは、この 7 つだけです。残りは、古い名前の説明や F# の名前のように、理由があって書かれていました。付録はありません。

## 進め方

1. 上の表の 5 行を直します。
2. `scripts/check-cli-docs.mjs` の `std` の検査に、逆の向きを足します。`--reference-dir` のページの本文と表のバッククォートの中にある `モジュール.名前`を集めます。モジュールは `STD_PAGES` のキー、名前は小文字で始まるものです（`tsuzuri doc std` の一覧には、組み込みの `Int` がありません）。`Array.tz` のようなファイル名、`Int.checked_*` のような前方一致の書き方、`__` で始まる内部の名前は除きます。
   名前ごとに `def c0 :: unit -> unit = \() -> { let _x = モジュール.名前; () }` の 1 行を作って `tsuzuri check` に渡し、`E1002`・`E1040` になった名前を、ページと行とともに誤りとして報告します。
   - 1 つのプログラムに入れる名前は 40 個までにします。`tsuzuri check` が表示するエラーは 50 個までで、残りは数だけが表示されるからです。この分け方で約 2,300 個を調べると、11 秒でした。
   - 予約語の名前（`Arena.cyclic`）は `E0002` になり、同じプログラムのほかの名前が調べられません。その名前を除いて、もう一度調べます。
   - 型が決まらない `E1015`、ほかの型を必要とする `E1004`（`Cond.wait_with`）、非公開の `E1022` は、名前があるので誤りにしません。

   `tests/check_cli_docs.mjs` に、ない名前を報告する例と、報告しない例を足します。`tsuzuri-docs` の CI は、そのリポジトリの `scripts/check-cli-docs.mjs` を実行するので、同じ検査をそちらにも足します。
3. わざと書いた名前（命名規則の悪い例 `Dir.mkdir`、F# の名前 `Map.tryFind`、改名前の `ByteWriter.write_byte` や `IO.write_line` など、約 40 個）は、スクリプトの中の表に、名前と理由を 1 行ずつ書いて除きます。ページから消えた名前が表に残っていれば、それも誤りにします。

## 受け入れ条件

- [ ] `tsuzuri-docs` で `grep -rnE "BigInt\.from_i64|Seq\.init|Seq\.of_array|Gen\.map2|Gen\.sized|Int\.max_i64|Once\.do_" docs/` が 0 件になる。
- [ ] 次のプログラムが `5 [0, 1, 2] [1, 2] [0, 1, 2]` を表示する（直した後の名前。今も通る）。

```text
let big = BigInt.of_i64 5
let numbers = Seq.unfold (\i -> if i < 3 then Maybe.Some (i, i + 1) else Maybe.None) 0 |> Seq.to_array
let source = [1, 2]
let from_array = Array.to_seq (ref source) |> Seq.to_array
let from_iter = Seq.of_iter (Iter.range 0 3) |> Seq.to_array
let _pairs = Gen.pair (Gen.i64()) (Gen.bool())
let _sums = Gen.bind (\n -> Gen.map (\m -> n + m) (Gen.range 0 9)) (Gen.range 0 9)
let once = Once.create ()
Once.call (ref once) (\() -> ())
$"{big} {numbers} {from_array} {from_iter}"
```

- [ ] `node scripts/check-cli-docs.mjs --only std --bin target/debug/tsuzuri --reference-dir <tsuzuri-docs>` が、直す前のページでは 7 つの名前を報告して終了コード 1 で終わり、直した後は通る。

## 対象外

- 関数の型の表記の検査。引数のない関数の型の誤りは GB76 で直す。
